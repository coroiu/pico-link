# SCO/eSCO voice over HCI on the CYW43439

`FIX.md` stops the controller crashing when a SCO/eSCO link is set up. This document covers the
second problem you hit right after: **no voice data flows over HCI**. With only the pool fix, a real
HFP link comes up (eSCO connection complete, headset connected) but

* every SCO packet the host sends makes the controller answer **Hardware_Error** (BTstack then
  reboots the stack), and
* the controller never delivers received voice to the host: zero SCO packets arrive.

`cyw43439_bt_sco_hci_apply()` fixes both with six more patchram hooks. After it, the host sends and
receives ordinary HCI SCO packets (60 bytes, handle of the eSCO link), exactly as a standard
controller would, for **CVSD (voice setting 0x60) and transparent mSBC (0x63)**.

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
4. **Wideband (mSBC, transparent).** With transparent air coding the controller does no codec work at
   all (the on-chip codec engine at `[0x208170+0x68]` stays 0; measured in both modes): the link controller
   DMAs each raw 60-byte eSCO payload into the RX ring and the ROM then recycles the node, because only
   CVSD links register the audio-stream consumer (`[rx descriptor + 0x10]`) that forwards frames to the 133 Hz
   audio task. The `rxreg` hook registers that same ROM consumer (and initialises its empty frame queue) for 60-byte
   RX units. From there the unchanged `prod` hook forwards one 60 B frame per 7.5 ms instead of two 60 B halves
   of a 120 B PCM frame (it sizes itself from the ring unit: 120 -> 2 packets, 60 -> 1), and the TX fill gate
   scales with the playback ring's unit (2 intervals = 240 B for CVSD, 120 B for mSBC). The TX path needs
   nothing: the ring is byte-transparent, the host just writes the 60 B mSBC frames.
5. **Mic back-pressure.** `prod` also skips posting if the host-bound ring has < 1 KiB free, so a slow
   host cannot wedge the controller's event task.

| hook  | patchram slot | ROM site | stub (patch RAM) |
|-------|---------------|----------|------------------|
| tx    | 52 | `0x5FAAC` | `0xD7400` |
| gate  | 61 | `0x37B04` | `0xD7600` |
| rxreg | 58 | `0x38704` | `0xD7C00` |
| prod  | 55 | `0x5B1FC` | `0xD7800` |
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

It checks all six hook-site signatures before writing anything (wrong firmware -> `ERR_SIGNATURE`,
nothing written), refuses to take a slot something else already uses (`ERR_SLOT_BUSY`), installs the
producer last, and reads everything back (`ERR_VERIFY`). Re-apply after every controller reset: the
patch lives in controller RAM. Applying again while the hooks are live is a no-op that returns OK (it is
verified on hardware to leave running counters and state untouched); `ERR_SLOT_BUSY` is returned only if a
slot is enabled with *different* contents, and in that case nothing at all has been written.

### Diagnostics, reset detection

```c
cyw43439_sco_hci_stats_t st;
cyw43439_bt_sco_hci_read_stats_cyw43(&cyw43_state.cyw43_ll, &st);   // from the cyw43 context, <= 1 Hz while audio runs
// st.active          false after a controller reset (patchram is volatile) -> re-apply + restart audio
// st.tx_overflow     host packets dropped because the controller playback ring was full
// st.tx_underrun     7.5 ms intervals with less than one frame buffered (an audible gap)
// st.mic_skipped     mic frames not forwarded (host-bound ring nearly full)
// st.mic_alloc_fail  mic frames lost (controller out of message buffers)
cyw43439_bt_sco_hci_clear_stats_cyw43(&cyw43_state.cyw43_ll);
cyw43439_bt_sco_hci_is_active_cyw43(&cyw43_state.cyw43_ll);        // cheap liveness only
```

**Ordering contract.** Never touch the backplane (apply, probe, poll, stats, diag) before the first `HCI_STATE_WORKING`: a read between
`cyw43_arch_init()` and the first BT power-on hard-faults the RP2350 (measured; the cyw43 bus is not up yet), so the "not ready"
results cannot protect that window - gate on your own HCI-up flag. After first power-on, `core_ready` stayed true across
`HCI_POWER_OFF/ON`: the BT core is not reset by an HCI power cycle on CYW43 and the patch survives it, so `poll`'s recovery covers a real
controller crash (and a chip power toggle), not HCI power cycling. Apply only after the BT firmware is loaded and running (BTstack `HCI_STATE_WORKING`) and before the
first SCO/eSCO link; call from the cyw43 async context (`CYW43_THREAD_ENTER/EXIT`, or a callback already on it) - the
`*_cyw43` wrappers take no lock themselves; re-apply after any BT-core reset or firmware reload; re-applying while live
returns OK. An unknown firmware build returns `ERR_SIGNATURE` and writes nothing. Use `cyw43439_sco_fix_result_str(r)` for
log text and the read-only `cyw43439_bt_sco_probe_cyw43()` to tell *unsupported firmware* / *not applied* / *applied* /
*partial* / *slot busy* apart (`cyw43439_sco_state_str()`). `CYW43439_BTPATCH_VERSION` / `cyw43439_btpatch_version()` give
the library version.

**One-call recovery.**

```c
cyw43439_bt_sco_set_reset_callback(on_reset, NULL);              // optional
// ~1 Hz, in the cyw43 context, while a SCO link is up:
if (cyw43439_bt_sco_poll_cyw43(&cyw43_state.cyw43_ll, CYW43439_SCO_POOL_DEFAULT) == CYW43439_SCO_POLL_RESET_RECOVERED)
    /* patch re-applied, stats cleared; the controller lost the HCI link state, so drop and redo SCO */;
```

`poll` acts only after a successful apply in this boot; it returns `RECOVER_FAILED` (see `cyw43439_bt_sco_last_error()`) and
retries on the next call if the re-apply failed. It cannot restore anything *else* a reset wiped (e.g. Infineon's own RAM patch
if the whole firmware was lost; if the core came back unpatched by the vendor too, `probe` reports `UNSUPPORTED_FIRMWARE`).
`poll` debounces: when the hooks look gone it re-reads once before declaring a reset, so a transient bad read (e.g. during SCO teardown) is
counted in `glitches_filtered` instead of triggering a re-apply. For the last real recovery `read_diag` also gives `last_reset_hooks_seen`,
`last_reset_tx_active_before` (nonzero = playback was running) and `last_reset_polls_ok_before`, so a consumer can log what the loss looked like.
`cyw43439_bt_sco_hci_read_diag_cyw43()` returns `hooks_mask` (which of the six hooks + bit 7 pool fix are installed),
`resets_recovered`, and the flight-recorder words (0 unless the experimental stubs are in use, see below). After a reset the
mask is 0: the whole core restarts, hooks do not fail one at a time, so the library cannot tell you *which hook* was running.

A silent controller reset (see the open issue below) shows up as `active == false` (or, equivalently, the
patchram enable bitmap at `0x310204` reading 0). The vendor stack does not report it to the host, so poll
`active` about once a second while a SCO link is up, and recover with: `hci reset` / re-init, then
`cyw43439_bt_sco_apply_all_cyw43()`, then re-establish the audio connection.

Host (BTstack) settings that go with it, as used by the harness in `firmware/btstack_config.h`:
`ENABLE_SCO_OVER_HCI`, `HCI_HOST_SCO_PACKET_LEN 120`, `HCI_HOST_SCO_PACKET_NUM 3`,
`MAX_NR_CONTROLLER_SCO_PACKETS 3`, `hci_set_sco_voice_setting(0x60)` (CVSD) / `0x63` (mSBC, which BTstack sets itself when it negotiates mSBC). The controller reports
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

* **mSBC (transparent, voice setting 0x63), WH-1000XM3**, using BTstack's own mSBC encoder/decoder in
  `firmware/main.c` (`AUDIO msbc`, `MSTAT`): 20 s run with a tone sent to the headset while the mic stream was decoded: 3105
  frames decoded, **0 bad (PLC) frames, 0 zero frames**, exactly 133.3 frames/s, 2674 TX packets accepted
  (`tx_err=0`, 0 overflows, 1 underrun), no controller reset. The on-chip mSBC engine stays off. Playback of the mSBC
  tone was not judged by ear. Five consecutive 20 s runs from a fresh bring-up each: 0 resets, 0 TX overflows, 0 mic skips,
  PLC frames 0/0/1/0/0 (the single one is an air-level loss; the headset then left range, so no further runs).

## Not verified / known limits

* **One SCO link, channel 0.** The fill gate reads channel 0's TX ring; a second simultaneous SCO link
  is untested.
* **Peers.** Only the WH-1000XM3 was exercised end to end (CVSD and transparent mSBC, single link). No second
  headset has been tested, nor mSBC-to-CVSD fallback negotiation. A WF-1000XM4 pipelines its HFP AT commands,
  which BTstack's AG state machine does not handle (it repeats `OK` after `AT+BAC`); that is a BTstack
  issue, independent of this patch, and the SLC never completed in the test.
* **Mic cleanliness by ear** was not assessed.
* **Firmware build.** Absolute addresses for pico-sdk 2.1.1 (ChipID `0x1545A9AF`); other builds get
  `ERR_SIGNATURE` and are left untouched. See *Porting to another firmware build* below.
* **Heap.** The SCO pool (`FIX.md`) is carved from the controller heap on the first SCO use (about 6.5 KB for the
  default size, ~26 KB stay free afterwards). If the heap were drained first the carve fails and the *original* ROM
  panic/controller reset happens - i.e. it fails loudly, the patch never turns that into silent no-audio. The SCO-over-HCI
  hooks allocate nothing at install time and only a 80-byte message per forwarded frame at run time (an exhausted
  heap shows up as `mic_alloc_fail` > 0, never as a crash).
* **Intermittent controller reset (open).** Across 15 consecutive 20 s playback+mic runs with the patch applied
  from this library, 14 ran to completion at a steady ~256 packets/s. In 1 run the controller reset itself
  about half a second after playback started (patchram enable bitmap read back as zero, SCO handle table
  invalid, packet counters frozen) and BTstack was never told. The cause was not isolated: it may be the
  peer/link, the harness, or the patch. If your application needs to survive it, watch for the symptom (no
  `HCI_EVENT_SCO_CAN_SEND_NOW` / no inbound SCO for >1 s while the link is "up") and re-run
  `cyw43439_bt_sco_apply_all_cyw43()` plus a reconnect. Earlier harness runs also showed the controller
  stopping after the USB console driving a run was closed; that was not reproduced in the runs above.
  What is known: (1) the symptom is a silent whole-core restart (patchram wiped, handle table back to its idle value,
  counters frozen); the vendor firmware gives the host no event. (2) It did not recur in 8 later runs (3 CVSD, 5 mSBC) with
  the shipped hooks. (3) One *reproducible* trigger was found and fixed during development and is not in any release: handing
  the ROM a frame consumer whose queue was never initialised makes the core reset at once, with the same signature. So a
  hook-side memory/state fault is the leading suspect, but a link-quality or peer cause is not excluded.
  (4) Which hook was executing is not recorded; the experimental flight-recorder stubs below were written to answer that
  and are unvalidated.
* **`tx_underrun` at SCO start is expected.** The controller starts consuming the playback ring on the first 7.5 ms interval
  after the link is up, before the host's first SCO packet has arrived, so each SCO start typically adds about 1 (more for a
  slow first `SCO_CAN_SEND_NOW` round trip; 0 to ~40 per 20 s run was seen early on). It never grows in steady state. The patch
  does not tune it: it is host-side. To reduce it, queue the first packets as soon as the SCO connection completes instead of
  waiting for the first can-send event, and keep the host pump ahead (the ring unit is 60 B; ~2 packets of lead is enough). Judge
  audio health by whether the counter *keeps rising* during a call, not by its absolute value.

## Why this is not a `.hcd` rampatch

Other Broadcom/Infineon rampatches are `.hcd` files: HCI vendor commands (`Write_RAM` 0xFC4C, then `Launch_RAM` 0xFC4E) that the host
sends during controller bring-up. That route is not available here:

* **pico-sdk has no hook for it.** On the CYW43439 the SDK downloads the BT firmware over the SDIO backplane
  (`cybt_fw_download()`), not over HCI, and its BTstack chipset driver leaves `init`/`next_command` empty, so there is no
  init-script stage to plug a patch into.
* **The running firmware rejects the commands.** Tested on hardware after bring-up: `Write_RAM` and `Read_RAM` (0xFC4D) return
  status 0x12 (invalid parameters) for every address (patch RAM, SRAM, 0) and length tried, and `Launch_RAM` returns 0x0C
  (command disallowed). The opcodes are recognised but refused, which looks like the minidriver-only (download-mode)
  command set. That is an inference; it was not tested during the firmware download itself, which the SDK does not expose.

So this library patches over the backplane, after the BT core is running (hence the ordering contract above), and the patch is
re-applied after a controller reset.

## Porting to another firmware build

Nothing here is firmware-independent: each hook sits at an absolute ROM address and the stubs call ROM
functions by address. For a different BT blob, re-derive these (the same recipe worked for each):

| hook  | find it by |
|-------|-----------|
| `tx` `0x5FAAC` | the host transport's packet-type `switch` (ROM parser; `cmp r1,#7`/diag branch); PTI 3 falls into the "unknown type" Hardware_Error |
| native SCO ingress `0x390AA` + copy fn `0x662E1` | the function that indexes the per-channel TX descriptor table (`0x2063E4 + ch*0x28`) and pushes samples into the ring object |
| `prod` `0x5B1FC` | the audio task's frame dequeue loop (event bits 1-3, per-channel table at `0x203554`, frames carry PCM at `+0x10`) |
| `rxreg` `0x38704` | the link controller's RX-complete op (`0x38702`, called from the per-slot SCO handler with the RX descriptor in `r0`); CVSD builds consumer `desc+0x10`, transparent does not |
| `route`/`map` `0x44130`/`0x5FD3C` | the host-event task's message-type dispatch and the cybt packet mapper (`0x7041` event, `0x7084` ACL, `0x7043` diag are the only known types) |
| `gate` `0x37B04` | the Number_Of_Completed_Packets emitter |

Dump the BT ROM (`tools/bt-backplane`), disassemble with `arm-none-eabi-objdump -D -b binary -m arm -M force-thumb`, and
use `tools/patch/probe.py` to count calls of candidate functions while a CVSD and a transparent link are up (it
installs a counter stub per function; compare which fire). Then put the new addresses and original words
(signatures) into `tools/patch/gen_sco_hci.py` and regenerate.

## Experimental: flight recorder (not in the library)

`tools/patch/flight/*.flight.S` are copies of the `tx` and `prod` stubs with stage markers (patch RAM `0xD6C30` prod stage,
`0xD6C34` tx stage, `0xD6C3C` prod heartbeat) intended to show where a hook was when the controller reset itself. They are
**not** used by the library and have **not** been run over the air; use them to chase the open reset issue (swap them in for
`sco_tx.S`/`sco_rx_prod.S`, regenerate, then read the three words after a reset if patch RAM survives it - unknown; if the
core restart clears patch RAM they will read 0 and the recorder is useless for the reset case, in which case poll
`cyw43439_bt_sco_hci_read_diag_cyw43()` *while the link is up* and keep the last non-zero reading). Treat them as
experimental until someone has run them over the air.

## Regenerating the stubs

`tools/patch/*.S` are the sources; `tools/patch/gen_sco_hci.py` assembles them (needs
`arm-none-eabi-gcc`) and rewrites `src/cyw43439_bt_sco_hci_data.h`. `tools/patch/hook.py` installs a
single hook live over the harness console for experimentation; `tools/patch/trials.sh` runs repeated
bring-up + playback trials and prints the glitch counters.
