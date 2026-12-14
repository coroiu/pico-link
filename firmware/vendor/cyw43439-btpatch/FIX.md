# CYW43439 HFP/SCO fix (pico-sdk #1461)

**Status:** root cause found and the crash fixed + validated on hardware. The fix is
confirmed (by disassembly) to cover both legacy SCO and eSCO, which is the link real HFP
uses. Voice data then flows over HCI with the second patch set in `SCO-OVER-HCI.md`.
License: Apache-2.0.

## The problem

On the Infineon CYW43439 (RM2 module; e.g. Pimoroni Pico Plus 2 W) the Bluetooth
firmware shipped with pico-sdk crashes whenever a Synchronous Connection (SCO or
eSCO — the link HFP uses for voice) is set up. The controller resets itself tens
of milliseconds into link setup and never tells the host, so from BTstack's point
of view the connection simply hangs and `HCI_SYNCHRONOUS_CONNECTION_COMPLETE`
never arrives. This is [pico-sdk #1461](https://github.com/raspberrypi/pico-sdk/issues/1461);
Infineon has not published a fix. It affects every SCO type and codec (CVSD/mSBC,
legacy HV3 and eSCO), so it is not a negotiation or air-format problem.

## Root cause

It is **not** an external hardware reset. It is a deliberate firmware panic caused
by a **missing SCO audio-buffer pool**:

1. SCO link-start (`0x65AF2`) calls `0x398F8` to allocate the connection's two
   audio buffers (≈`0x540` + `0x3F0` bytes) from a dedicated SCO buffer pool.
2. The pool allocator (`0x5AEE6`) checks the pool block pointer at `[0x2082B4]`.
   It is **0** — the pool was never created.
3. The allocator therefore executes the firmware assert `0x5ED6`, which re-arms
   the controller watchdog (`0x329000`, reload 2) and spins in a one-instruction
   loop. The watchdog then resets the BT core.
4. The pool is missing because the boot-time pool initialiser `0x5AC1C` returns
   immediately when its payload-size word `[0x202598]` is 0 — and that word is never
   set. It is *meant* to be: the ROM's config-record engine maps config id `0x0A`
   (type 3) to `[0x202598]` and applies it at boot from the config images the host
   downloads with the firmware (`BRCMcfgS`/`BRCMcfgD`). Infineon's `BRCMcfgD` image
   supplies several other type-3 items but **omits** id `0x0A`, so the size stays 0.
   The bug is a **config omission in the vendor image**, not dead code. `0x5AC1C`
   does nothing but build the pool (it seeds no routing/codec/PCM state), so forcing
   the size word and running it skips no other initialisation.

This explains every symptom we observed: the CPU looks busy until ~0.7 ms before
the reset (it is the assert's spin loop); disabling the `0x329000` watchdog from
the host does nothing (the panic re-arms it); no ARM fault/NMI handler ever fires
(it is a deliberate spin, not a fault); and the whole of BT-core RAM, the patch
unit and peripherals read back zeroed afterwards (a full watchdog-driven reset +
ROM re-init).

## The fix

Create the pool. We install a small redirect at the allocator via the firmware's
own **patchram** (ROM→RAM hook) unit. On the first SCO allocation the redirect
sets the pool payload size and runs the otherwise-skipped pool initialiser; from
then on the allocation succeeds, the assert never runs, and SCO link-up proceeds.
The two buffers are freed back to the pool on disconnect (verified: the pool
returns to full size after each call), so the fix is stable across repeated calls.

The redirect is our own position-independent Thumb-2 stub living in the unused tail
of patch RAM (`0xD7F00`), reached by patchram slot 51. Install sequence (all in
BT-core memory, reached over the SDIO backplane at `0x19000000 + addr`):

| step | address | write | meaning |
|------|---------|-------|---------|
| 1 | `0xD7F00`.. | 56-byte stub | the redirect (sets `[0x202598]`, calls `0x5AC1C`, replays the hooked instrs, returns to `0x5AEEC`) |
| 2 | `0xD00CC` | `0xB80AF07D` | patchram slot-51 value = `b.w 0xD7F00` |
| 3 | `0x3100CC` | `0x00016BBA` | patchram slot-51 target = `0x5AEE8 >> 2` |
| 4 | `0x310208` | set bit 19 | enable slot 51 |

Before writing anything the code checks the dword at the hook site `0x5AEE8`
equals `0x48154601` (the instructions it overwrites); on mismatch it writes
nothing and returns `ERR_SIGNATURE`, so it cannot corrupt a different firmware
build.

Default pool size is `0x1800`. There is **no ROM constant** for the intended size
(it was to come from the omitted config item), so `0x1800` is a reasoned estimate
from demand, not the vendor's original value: one SCO/eSCO link needs `0x930` (a
`0x3F0` tx + `0x540` rx buffer, the same for SCO and eSCO), and `0x1800` leaves room
for the extra per-pair buffers a second concurrent link would take. `0x1000` and
`0x2000` are also selectable.

**The patch lives in BT-core RAM** and is lost on a BT-core reset or a firmware
re-download. Apply it once after the BT firmware (and Infineon's patch, if any)
are loaded and before any SCO use; re-apply after any reset/reload.

### Scope, coverage and caveats

- **Covers eSCO as well as legacy SCO.** All controller SCO link-start paths reach
  the same allocator and the same pool with the same buffer sizes, so the fix
  applies equally to the eSCO links real HFP negotiates (confirmed by disassembly).
- **On-chip wideband (mSBC) transcoder.** If a link uses transparent air coding
  *and* the controller's on-chip codec engine is enabled (`[0x208170+0x68]` != 0),
  SCO link-start allocates ~10 KB/channel from a *non-asserting* allocator that
  fails silently — which, with a small pool, would be "link up, no audio". That
  engine is disabled by default (the flag is 0 and nothing in the loaded config
  sets it); with SCO-over-HCI the codec runs host-side, so it stays off. If you
  enable it, size the pool accordingly.
- **Arena headroom.** The pool is carved (~`0x19B0` bytes) from the BT-core heap on
  first SCO use. There is ~33 KB free at idle, ample for HFP, but if something
  drains the heap before the first SCO call the carve fails and the original panic
  returns. (`[0x200564]` cursor vs `[0x200568]` limit shows the headroom.)
- **Single link.** `0x1800` is sized for one HFP link (plus a little). More
  simultaneous SCO links need a larger pool.

### Alternative fix (only if you control the firmware download)

Because the real defect is the missing config item, a host that builds/patches the
downloaded config image can fix it at the source instead of patching RAM: append the
item `0a 03 04 <size-le32>` to `BRCMcfgD` and correct its length field. This needs
download-time control and possibly a config-image checksum update (unverified), and
it edits a proprietary blob — so this library ships the RAM patchram approach, which
writes only our own bytes and touches no vendor image.

## How it was validated

Because the failing code only runs after a real peer accepts the SCO link, we
built a **peer-free reproduction**: poking the controller's bring-up-state byte
(`0x209E64`) makes HCI `Write_Loopback_Mode` build a genuine ROM SCO connection
and run the exact failing path, resetting the core 3/3. We then bisected that
reset down to the single call (`0x398F8`), to the assert, and to the missing pool.
With the fix installed the same reproduction survives 3/3, the SCO
`Connection_Complete` is delivered, the pool is created at the configured size,
and it recovers fully after teardown. See `findings/007-sco-stall.md` for the full
reverse-engineering trail.

**Validated:** the crash is gone and the SCO link completes, for legacy SCO, with the
fix driven by this library on real hardware; by disassembly, eSCO uses the same
allocator/pool/sizes, so the fix covers it too. The two residual risks called out above
were measured on the target and are benign in the default config: the mSBC transcoder
flag `[0x208170+0x68]` reads 0 (engine off), and after the pool is carved there is still
~26.6 KB of heap free.

## Usage

Portable core (bring your own backplane word accessors):

```c
#include "cyw43439_bt_sco_fix.h"

cyw43439_sco_fix_result_t r = cyw43439_bt_sco_fix_apply(
    my_bt_read32, my_bt_write32, my_ctx, CYW43439_SCO_POOL_DEFAULT);
```

pico-sdk / cyw43 (link `cyw43439_bt_sco_fix_cyw43.c`), from the cyw43 async
context, after BT init and before SCO use:

```c
#include "cyw43439_bt_sco_fix.h"

cyw43439_bt_sco_fix_apply_cyw43(&cyw43_state.cyw43_ll, CYW43439_SCO_POOL_DEFAULT);
```

## Firmware targeted

The CYW43439 BT firmware in pico-sdk 2.1.1 (BT-core ChipID `0x1545A9AF`). Other
firmware builds would use different addresses; the signature check makes applying
to a mismatched build a safe no-op rather than a corruption.
