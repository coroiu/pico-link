# Hi-res (96 kHz) memory plan: where the +32 KiB PCM ring comes from (pico-link-f1rf.4)

Ada, 2026-12-15. Status: Proposed. Inputs: beads f1rf, f1rf.1, f1rf.3, f1rf.4,
f1rf.8, fl24; designs `2026-12-15-ldac-96khz.md` (sec 2), `2026-12-15-main-stack-sizing.md`.
All numbers below are from ELFs built at origin/main 551a3922 in a scratch dir
(`nm`, `size`, and the build's own `check_stack_bss_overlap` line), not from memory.

## 1. Measured budget (origin/main 551a3922)

Stack is the honest 16 KiB (`__StackBottom` 0x2007E000) on every board.
"Free" = malloc region (`__end__`..`__StackBottom`) minus the 26 624 B libldac
reserve the build check enforces (libldac really takes ~23.8 KB, so ~2.8 KB more
is real slack on top).

| Board | Build | `__end__` | malloc region | Free over reserve | `s_ui_heap` (fb + nonfb) |
|---|---|---|---|---|---|
| pico_link_hw (custom, 320x240) | release | 0x20071254 | 52 652 | **26 028** | 219 136 (153 600 + 65 536) |
| pico_link_hw | PL_DEBUG_REMOTE=ON | | 34 876 | **8 252** | same |
| Pimoroni Plus 2 W (240x240) | release | 0x20066B98 | 95 336 | 68 712 | 180 736 (115 200 + 65 536) |
| Pimoroni | PL_DEBUG_REMOTE=ON | | 77 548 | 50 924 | same |
| Pico 2 W (headless) | release | 0x20060964 | 120 476 | 93 852 | 180 736 (fb unused, see sec 7) |

The +32 768 B ring therefore fits today on Pimoroni and Pico 2 W in every build,
and on the custom board in **neither** build (short by 6 740 B release, 24 516 B debug).

What PL_DEBUG_REMOTE costs (custom, release vs debug diff, 17 776 B):
`hfp_loopback.c` s_dec_ctx 4 836 + s_enc_ctx 1 704 + s_ring_storage 4 096
(10 636), `hfp_batt.c` s_tap 3 840, `main.c` s_xf_rec 1 792, small rest.
The first two are HFP test harnesses (SCO loopback, battery tap) that ride the
generic debug flag on the voice board only.

Largest other statics on custom (none is a good 32 KiB source):
s_strip666 15 360 (art strips, in use), s_bt_ring 10 624, s_ctx (a2dp) 8 904,
usb_np_itf ring 8 224, log ring 8 192, aptX + aptX HD state 9 428, voice 8 140.

UI arena: measured nonfb peak 26 060 B (custom, Settings/Debug tour with a
Buffered-frame toggle) and 22 536 B (custom, XFADE on, backup restore, EQ
import), 20 552 B (Pimoroni). An arena OOM is a Rust alloc-error panic = a
recorded reboot, so the arena margin is load-bearing.

## 2. Decision

**One mechanism on every board: the PCM ring storage is a static 64 KiB, and its
logical capacity is chosen once at boot from the USB mode: 32 KiB at 48 kHz,
64 KiB at 96 kHz (170 ms either way). Pay for it with one uniform cut,
`PL_UI_HEAP_NONFB_BYTES` 65 536 -> 45 056, plus moving the two HFP test
harnesses off PL_DEBUG_REMOTE onto their own opt-in option.**

### 2a. Ring: static 64 KiB storage, boot-time capacity

- `pcm_ring.c`: `s_ring[PL_PCM_RING_STORAGE]` with `PL_PCM_RING_STORAGE = 64 KiB`.
  `PL_PCM_RING_MASK` becomes a file-static `s_mask` (capacity - 1); every
  `PL_PCM_RING_CAPACITY` use in pcm_ring.c (free bytes, wrap chunks, priming cap)
  reads `s_capacity`. One extra RAM load in push/read; nothing else changes.
- `pl_pcm_set_rate_hz(hz)` (already "boot only, before any stream", f1rf.3) also
  sets capacity = `PL_PCM_RING_MS_CAPACITY` worth of bytes rounded to the power
  of two: 32 KiB at 48k, 64 KiB at 96k. Expose `pl_pcm_capacity_bytes()`.
- Called once at main.c:595, right where `pl_persist_usb_class_boot()` resolves
  the class (trial or committed), before `pl_usb_uac_mode_init` and before
  `pl_ui_create` (main.c:872). Class 3 -> 96 000, else 48 000.
- 48 kHz stays bit-identical: same 32 KiB wrap, same constants. Reuse f1rf.3's
  differential-hash host harness to prove it.

Why the ring stays 170 ms at 96k rather than 85 ms in 32 KiB: the drain stops
whenever the A2DP TX queue is full (`a2dp.c` `stop_queue_full`), i.e. on every
radio stall, while USB keeps filling. Today's ring absorbs ~125 ms above the
trim trip (30 + 15 ms); a 32 KiB ring at 96k absorbs ~40 ms. On the custom
board, whose 3 Mbaud HCI UART is already the tightest link, that is a real
behaviour change in exactly the path that is hardest to test. Keep the proven
headroom in milliseconds.

### 2b. Priming cap vs the 30 ms floor (the f1rf.3 note)

With capacity 64 KiB at 96k the 1/4 cap is 16 384 B, above the 30 ms floor
(11 520 B) and above one LDAC-96k packet + 1 ms (~2-3.5 KB). Nothing to
re-rule. The cap keeps its r44 purpose (unbounded measured jitter must not
deadlock PRIMING) and reads the runtime capacity.

Add the invariant so it cannot regress silently, per supported rate, as a
`_Static_assert` plus a host test:
`TARGET_FILL_MS * bytes_per_ms(rate) <= capacity(rate) / 4`
(5 760 <= 8 192 at 48k; 11 520 <= 16 384 at 96k).

### 2c. Paying for it: one uniform arena cut + harness move

- `board.h`: `PL_UI_HEAP_NONFB_BYTES` 65 536 -> **45 056** on all boards (the
  number the stack-sizing design already proposed for exactly this purpose).
- `CMakeLists.txt`: `src/hfp_loopback.c` behind a new
  `option(PL_HFP_LOOPBACK ... OFF)` that requires PL_DEBUG_REMOTE; the
  `hfp_batt.c` s_tap block behind `PL_HFP_BATT_TAP` the same way. Debug builds
  then cost ~3.3 KB, not 17.8 KB. Anyone who needs SCO loopback turns it on
  explicitly (and the stack check will tell them if it fits).
- Projected (static, before f1rf.4/.5 additions):

| Board | Build | Free over reserve now | After ring + cut + harness move |
|---|---|---|---|
| custom | release | 26 028 | 26 028 + 20 480 - 32 768 = **13 740** |
| custom | debug | 8 252 | 8 252 + 14 476 + 20 480 - 32 768 = **10 440** |
| Pimoroni | release / debug | 68 712 / 50 924 | 56 424 / 38 636 (debug w/o harness move; Pimoroni has no voice harness) |
| Pico 2 W | release | 93 852 | 81 564 |

  f1rf.4's own statics (TinyUSB EP OUT sw buf 784 -> 1 552 B) and f1rf.5's
  decimator (state + one block, ~1-2 KB) come out of this; ~7-10 KB stays on the
  custom board, plus libldac's real ~2.8 KB under the reserve.
- UI arena margin over the worst measured nonfb peak: custom 45 056 - 26 060 =
  **19.0 KB**, Pimoroni 24.5 KB. Both meet the f1rf.8 rule (>= 16 KB).

### 2d. Rejected alternatives

- **Boot-time carve from the UI arena only in Hi-res** (one pool [ring | arena],
  split at boot). Custom Hi-res arena nonfb would be 32 768 = 6.7 KB over the
  measured peak: an OOM reboot waiting to happen, and only in the rarely tested
  mode. A mode-dependent heap also means what you measure in Standard is not
  what runs in Hi-res. Its one upside (Standard UI gets +32 KiB) buys nothing:
  the UI peaks at 26 KB.
- **Static `.bss` only on boards with room** (Pimoroni/Pico 2 W 64 KiB, custom
  stays 32 KiB at 85 ms). Two ring behaviours, and the short one on the product
  board with the tightest radio link. Quick and wrong.
- **32 KiB ring at 96k with a ms-based cap** (0 B). Fixes the floor arithmetic,
  halves the stall headroom (sec 2a). Keep as the fallback only if sec 5's
  hardware peak forces it, and then as a decision for Andreas, not a default.
- **Ring in PSRAM**: rejected in the 96k design (QMI shared with flash; flash
  lockout would stall the USB ISR).
- **Union the codec states** (aptX/aptX HD/SBC statics with libldac's malloc,
  one codec live at a time): saves ~11 KB, a sustainable later lever, not
  needed now and touches every codec's init/teardown. Note it as the next
  lever if the budget tightens.

## 3. UI features in Hi-res

None is disabled. The arena is the same size in both modes, and the big
art/transition working sets (Buffered frame, Cover pre-composed covers, art
staging) live in PSRAM, not the arena. The memory risk of the arena cut applies
equally to Standard and Hi-res, so it is proven once, in Standard, by the same
`heap:` peak. CPU (core1 ~40 % encode duty at 96k, Buffered frame raising core0
busy) is f1rf.5/f1rf.7's concern, not memory's.

## 4. Failure modes

- **Does not fit:** a build-time FATAL (`check_stack_bss_overlap.cmake`: .bss vs
  `__StackBottom`, and malloc region >= libldac reserve). Never a runtime event:
  ring storage is static and the boot-time capacity choice cannot fail.
- **libldac handle malloc fails** (slack exhausted by some future static):
  `codec_ldac.c:497-499` already returns failure and LDAC is not used; with the
  build check that should be unreachable.
- **UI arena OOM:** same in both modes (panic record + reboot). Guard is the
  >= 16 KB margin rule and the hardware measurement in sec 5.
- **Hi-res crash loop:** while trial, the 53wk trial machine counts every boot
  attempt and reverts after `PL_UC_MAX_ATTEMPTS`. After commit, a deterministic
  crash would loop. Recommended (small, in f1rf.4): if the panic record from the
  previous boot is present and the committed class is 3, and the previous boot
  died within 30 s of start, revert committed to the previous class
  (`last_result = REVERTED`) and show the existing revert notice. Fall back to
  Standard 48k, never hang, never loop. Open question 2.

## 5. Must be measured on hardware (f1rf.7, custom board first)

In Hi-res, with LDAC 96k streaming: `heap:` nonfb peak through Home art swaps,
Cover transition, Buffered frame On, aurora, Settings tour, backup restore, EQ
import. **Rule:** nonfb peak + 16 KB <= 45 056 (i.e. peak <= 28.9 KB); if
exceeded, stop and escalate (next levers: codec-state union, s_strip666), do not
trim the margin. Also `sbrk(0)` after the libldac handle exists, and
`pl_pcm_capacity_bytes()` = 65 536 in the boot log.

## 6. Tasks (all ride f1rf.4, owner Ruby; one bead)

1. pcm_ring: static 64 KiB storage, runtime capacity/mask, set by
   `pl_pcm_set_rate_hz`; per-rate static asserts; host tests: 48k hash
   identical, 96k capacity 64 KiB, priming target 11 520 at 96k.
2. main.c:595: set the ring rate from the resolved class before USB and UI init.
3. board.h `PL_UI_HEAP_NONFB_BYTES` 45 056 (update the comment with this
   table); CMake `PL_HFP_LOOPBACK` / `PL_HFP_BATT_TAP` opt-ins.
4. Committed-Hi-res crash revert (sec 4), host test on the pure logic in
   `usb_class_logic.h`.
5. Build all three boards, release and debug-remote; paste the `stack check`
   lines into the bead.

Dependencies: fl24.3 (merged). f1rf.5 (decimator) adds its statics after this
and must re-paste the stack-check lines.

## 7. Noted, out of scope

The headless Pico 2 W still reserves the 115 200 B framebuffer inside its arena.
Free memory nobody needs today; size it from `PL_BOARD_HAS_DISPLAY` if that board
ever runs short.
