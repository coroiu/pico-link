# SCO/eSCO voice over HCI on the CYW43439

`FIX.md` stops the controller crashing when a SCO/eSCO link is set up. This document covers the
second problem you hit right after: **no voice data flows over HCI**. With only the pool fix, a real
HFP link comes up (eSCO connection complete, headset connected) but

* every SCO packet the host sends makes the controller answer **Hardware_Error** (BTstack then
  reboots the stack), and
* the controller never delivers received voice to the host: zero SCO packets arrive.

`cyw43439_bt_sco_hci_apply()` fixes both with five more patchram hooks. After it, the host sends and
receives ordinary HCI SCO packets (60 bytes, CVSD, handle of the eSCO link), exactly as a standard
controller would.

## What was wrong

1. **Host -> controller.** The controller's host-transport parser (ROM `0x5FA10`) only knows packet
   types it expects from a UART/H4 host; for HCI packet type 3 (SCO data) it raises Hardware_Error(0).
   The ROM *does* own a working SCO ingress (`0x390AA`, used when SCO data arrives by another route):
   it checks the connection's handle table, reserves room in the TX ring (dropping the oldest samples
   if full) and pushes the samples to the CVSD encoder. The `tx` hook routes type-3 packets there.
2. **Controller -> host.** Decoded voice never leaves the controller: the ROM routes it to the PCM
   pins. The `prod` hook runs once per 7.5 ms voice frame (133 Hz; 120 B of decoded 8 kHz/16-bit PCM)
   and posts it into the controller's own host-event queue as two 60-byte packets of a new internal
   message type (0x7086). `route` and `map` teach the host-event task and the packet mapper about that
   type so it is emitted as HCI packet type 3.
3. **Flow control.** BTstack uses explicit SCO flow control (Number_Of_Completed_Packets). The ROM
   completes about one packet per interval and tracks one packet length, which does not match a 2 x 60 B
   per 7.5 ms stream, so the host either starves or floods. The `gate` hook drops the ROM's own
   completions for SCO handles and `prod` issues the credits itself: up to 2 per frame interval,
   **only while the playback ring holds <= 240 bytes**. Without the fill gate the host's initial credit
   burst filled the 720-byte ring, every later push overflowed it and the ROM silently dropped the
   oldest samples (a click roughly every 100 ms). With it the fill stays in the 120-300 byte range.
4. **Mic back-pressure.** `prod` also skips posting if the host-bound ring has < 1 KiB free, so a slow
   host cannot wedge the controller's event task.

| hook  | patchram slot | ROM site | stub (patch RAM) |
|-------|---------------|----------|------------------|
| tx    | 52 | `0x5FAAC` | `0xD7400` |
| gate  | 61 | `0x37B04` | `0xD7600` |
| prod  | 55 | `0x5B1FC` | `0xD7C80` |
| route | 56 | `0x44130` | `0xD7E00` |
| map   | 57 | `0x5FD5C` | `0xD7E40` |
| (pool fix) | 51 | `0x16BBA` | `0xD7F00` |

Scratch (counters, linearisation buffer) lives in patch RAM `0xD6000-0xD6C7F`. **Controller RAM around
`0x2121xx-0x2127xx` is not free**; using it for scratch corrupts the ROM heap. Stubs must not overlap
(an overlap crashes the core); `tools/patch/gen_sco_hci.py` asserts this.

## Using it

```c
#include "cyw43439_bt_sco_fix.h"
// after BT init (HCI_STATE_WORKING), from the cyw43 context, before any SCO use:
cyw43439_bt_sco_apply_all_cyw43(&cyw43_state.cyw43_ll, CYW43439_SCO_POOL_DEFAULT); // pool fix + SCO-over-HCI
```

It checks all five hook-site signatures before writing anything (wrong firmware -> `ERR_SIGNATURE`,
nothing written), refuses to take a slot something else already uses (`ERR_SLOT_BUSY`), installs the
producer last, and reads everything back (`ERR_VERIFY`). Re-apply after every controller reset: the
patch lives in controller RAM.

Host (BTstack) settings that go with it, as used by the harness in `firmware/btstack_config.h`:
`ENABLE_SCO_OVER_HCI`, `HCI_HOST_SCO_PACKET_LEN 120`, `HCI_HOST_SCO_PACKET_NUM 3`,
`MAX_NR_CONTROLLER_SCO_PACKETS 3`, `hci_set_sco_voice_setting(0x60)` (CVSD). The controller reports
`sco_len=64, sco_num=10` (Read_Buffer_Size); send 60-byte packets, one per credit. Keep `hci_send_sco_packet_buffer`
paced by `HCI_EVENT_SCO_CAN_SEND_NOW` (about 267 packets/s for full-rate playback).

## Verified

* Hardware: Pimoroni Pico Plus 2 W (CYW43439/RM2), pico-sdk 2.1.1 BT firmware, peer = Sony WH-1000XM3,
  CVSD, real eSCO link (60 B packets, Tesco 12 slots).
* Mic path: 133 frames/s delivered as 266 packets/s with no skips; a recorded 6 s WAV of a 1 kHz tone
  played near the headset showed the tone (recordings not included). The recording was acoustic, so it proves
  the path carries the signal, not that it is click-free.
* Playback path: ~255 packets/s transmitted for 20 s runs, `tx_err=0`; controller-side counters
  (`tools/patch/glitch_test.py`, `trials.sh`) show **0 TX-ring overflows, 0 mic frames skipped, 0 allocation
  failures**, and at most ~6 underruns per run (a start-up transient). A 20 s test tone was listened to
  by the author and was **free of pops** (before the fill-gated credits it had a click about every 100 ms).

## Not verified / known limits

* **mSBC / wideband** is untested (the hooks move whatever the controller decodes; packet length and the
  gate thresholds assume CVSD, 60 B packets).
* **One SCO link, channel 0.** The fill gate reads channel 0's TX ring; a second simultaneous SCO link
  is untested.
* **Peers.** Only the WH-1000XM3 was exercised end to end. A WF-1000XM4 pipelines its HFP AT commands,
  which BTstack's AG state machine does not handle (it repeats `OK` after `AT+BAC`); that is a BTstack
  issue, independent of this patch, and the SLC never completed in the test.
* **Mic cleanliness by ear** was not assessed.
* **Firmware build.** Absolute addresses for pico-sdk 2.1.1 (ChipID `0x1545A9AF`); other builds get
  `ERR_SIGNATURE` and are left untouched.
* **Intermittent controller reset (open).** Across 15 consecutive 20 s playback+mic runs with the patch applied
  from this library, 14 ran to completion at a steady ~256 packets/s. In 1 run the controller reset itself
  about half a second after playback started (patchram enable bitmap read back as zero, SCO handle table
  invalid, packet counters frozen) and BTstack was never told. The cause was not isolated: it may be the
  peer/link, the harness, or the patch. If your application needs to survive it, watch for the symptom (no
  `HCI_EVENT_SCO_CAN_SEND_NOW` / no inbound SCO for >1 s while the link is "up") and re-run
  `cyw43439_bt_sco_apply_all_cyw43()` plus a reconnect. Earlier harness runs also showed the controller
  stopping after the USB console driving a run was closed; that was not reproduced in the runs above.
* Underruns: 0 to ~40 per 20 s run (a start-up transient while the playback ring first fills), 0 overflows.

## Regenerating the stubs

`tools/patch/*.S` are the sources; `tools/patch/gen_sco_hci.py` assembles them (needs
`arm-none-eabi-gcc`) and rewrites `src/cyw43439_bt_sco_hci_data.h`. `tools/patch/hook.py` installs a
single hook live over the harness console for experimentation; `tools/patch/trials.sh` runs repeated
bring-up + playback trials and prints the glitch counters.
