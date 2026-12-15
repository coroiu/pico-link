# Main stack sizing and overflow guard (pico-link-fl24)

Ada, 2026-12-15. Status: Proposed. Inputs: beads fl24, f1rf.8, f1rf.1, f1rf.3;
design `2026-12-15-ldac-96khz.md`; pico-sdk 2.1.1 sources (read, cited below).

## 1. Facts this design stands on

Measured or read, not assumed:

- **The real core0 stack is 8 KiB on every board.** `memmap_default.ld`
  (rp2350) puts `.stack_dummy` in SCRATCH_Y and sets `__StackTop = 0x20082000`,
  `__StackLimit = __HeapLimit = 0x20080000` (RAM end). `PICO_STACK_SIZE=0xC000`
  (firmware/CMakeLists.txt:916) only moves the nominal `__StackBottom` to
  0x20076000, inside `.bss` / the newlib heap. The section is NOLOAD, the
  only ASSERT is `__StackLimit >= __HeapLimit`, so nothing catches it. SP
  starts at 0x20082000 and runs down through SCRATCH_Y, SCRATCH_X (both empty:
  we launch core1 with `s_core1_stack` in .bss) and then into RAM.
- **What sits under 0x20080000 is the newlib malloc heap** (`__end__` ..
  `__HeapLimit`), top end first, then .bss. `_sbrk`
  (pico_clib_interface/newlib_interface.c:50) is `__weak` and caps at
  `&__StackLimit` = RAM end. malloc'd blocks grow up from `__end__`, so a
  stack overflow first lands in **free** heap, then in libldac's handle, then .bss.
- Heap region today: custom board `__end__` 0x20079368 -> 27 800 B; Pimoroni
  0x2006EC24 -> 70 620 B. libldac's malloc takes ~23.8 KB (f1rf.1).
  So free malloc space is **~3.5 KB on the custom board, ~46 KB on Pimoroni.**
  (f1rf.1's "~6 KB free" was computed against the fictitious 48 KiB stack.)
- Custom board, no radio, no streaming: peak 6 976 B of 8 192 (85 %),
  fresh-boot 6 104 B, `ext_used` 0. Static worst chains: main 656 ->
  restore_apply -> apply_import -> driftsort 4 124 (6.6 KB);
  `pl_ui_render_ex` 5 000 (`Backdrop::with_thumbnail` 3 052).
  Not counted: IRQ frames, BTstack callbacks, core0 A2DP send path.
- **Pimoroni has no valid stack measurement.** The 7 428 B figure painted over
  live statics. Pimoroni also runs cyw43 init + BTstack on core0, and the
  CMake comment claims cyw43 needs 48 KB. The board has always run on 8 KiB,
  but with 46 KB of free heap below it, so an overflow there would have been
  silent and harmless. Unknown until measured.
- SDK guard plumbing exists: `PICO_USE_STACK_GUARDS=1` makes
  newlib_interface.c:183 call `runtime_init_per_core_install_stack_guard(&__StackBottom)`,
  which on Armv8-M writes **MSPLIM**. `multicore_launch_core1_with_stack`
  does the same for core1 at its stack base (multicore.c:93). crt0.S zeroes
  MSPLIM before `runtime_init`. With today's nominal `__StackBottom` that
  guard would sit 48 KiB down, inside .bss: useless until the symbol is honest.
- `isr_hardfault` (panic_recorder.c:345) is naked and branches to
  `pl_hardfault_record` on the faulting stack. On a stack-limit fault that C
  function's own push would violate MSPLIM again: HardFault inside HardFault
  = lockup. It must be fixed before the guard goes on.

## 2. Decision

**Recommended: both, in this order. Cut the two big frames (no SRAM), make the
stack honest at 12 KiB with MSPLIM on both cores, and make overflow a recorded
reboot.** No copied linker script.

### 2a. Frame cuts (core/, no SRAM cost)

- `core/src/app/import.rs:323` and `core/src/app/backup.rs:246`: `sort_by`
  -> `sort_unstable_by`. The 4 KB frame is the stable-sort (driftsort) on-stack
  scratch. The key (`mru_seq`, then `addr`) is a total order because `addr` is
  unique, so the output is identical. Host test asserts same order.
- `core/src/render/backdrop.rs:711` `with_thumbnail`: the ~3 KB local
  thumbnail buffer goes to the heap (`Vec<u16>`/`Box<[u16]>` from the UI
  arena; the arena has >50 KB nonfb room). If it is built per frame, keep the
  allocation in the Backdrop and reuse it.
- Expected effect: worst static chain ~6.6 KB -> ~3.5 KB. Re-run the objdump
  call-graph tool from f1rf.8 and record the new top five.

Cheap and right: a 4 KB frame on an 8 KB stack is a defect on its own.
Cutting frames alone is **not enough**: it leaves the hazard silent, and
Pimoroni, BTstack callbacks and streaming are unmeasured.

### 2b. Honest 12 KiB stack (firmware/, no linker script)

- `PICO_STACK_SIZE=0x3000` (12 KiB) on all boards. `__StackBottom` becomes
  0x2007F000: 8 KiB scratch + the top 4 KiB of RAM. Replace the false
  48 KB comment at CMakeLists.txt:906-916 with the measured facts.
- Firmware-owned `_sbrk` (overrides the SDK's weak one): same body, limit
  `&__StackBottom` instead of `&__StackLimit`. malloc then fails loudly
  (NULL, and libldac reports its handle failure) instead of colliding with the stack.
- `PICO_USE_STACK_GUARDS=1`: SDK sets MSPLIM = `__StackBottom` (core0) and
  `s_core1_stack` base (core1). Covers thread and handler mode: IRQ frames are
  on MSP.
- `cmake/check_stack_bss_overlap.cmake` (f1rf.8) -> **FATAL** and extend:
  `__end__ + 24 KiB (libldac) + 2 KiB <= __StackBottom`.
- Why not a custom linker script: a copied 300-line `memmap_default.ld` must be
  diffed on every SDK bump, for no gain over a weak-symbol override plus an
  honest `PICO_STACK_SIZE`. Revisit only if the SDK stops exposing `_sbrk` as weak.
- Placement: the top 8 KiB stays in SCRATCH_X/Y (separate banks, no
  contention with core1/DMA); only frames deeper than 8 KiB land in striped
  SRAM, which spreads accesses over 8 banks. Expect no measurable render
  change; verify with the existing render/compose bench (sec 5).
- Why 12 and not 16: after 2a the expected peak is ~4-5 KB, so 12 KiB is >2x.
  16 KiB costs a further 4 KiB from the UI arena on the custom board. **Rule:**
  if the measured peak after 2a, with streaming, exceeds 6 KiB on either
  board, set 16 KiB instead.

### 2c. Overflow fault path (panic recorder)

- `isr_hardfault` naked prologue, before any push: read CFSR; if
  UFSR.STKOF (CFSR bit 20) is set, write MSPLIM = 0 and move SP to a 256 B
  static emergency stack, then call the recorder. Otherwise unchanged.
  (UsageFault is not enabled, so STKOF escalates to HardFault.)
- Recorder: new kind "stack overflow", with core number (SIO CPUID), CFSR,
  and the faulting SP. Mark the stacked PC as unreliable for STKOF: the
  architecture does not guarantee the frame was written. Watchdog arming stays first.
- Result: an overflow becomes "panic record + reboot" instead of silent
  corruption of libldac state or .bss. With headphones on, a reboot is
  louder than the corruption, but it is diagnosable, and corruption was not.

## 3. SRAM budget

RAM = 0x20000000..0x20080000 (512 KiB), scratch X/Y = 8 KiB.
UI arena = fb + `PL_UI_HEAP_NONFB_BYTES` (board.h:206, 81 408 today, uniform).

| Item | Custom (320x240) today | Custom, stack 12K + 96k ring | Pimoroni today | Pimoroni, stack 12K + 96k ring |
|---|---|---|---|---|
| UI arena (fb + nonfb) | 235 008 (153 600 + 81 408) | 198 656 (153 600 + 45 056) | 196 608 (115 200 + 81 408) | 160 256 (115 200 + 45 056) |
| Arena nonfb peak (measured) | 26 060 | 26 060 -> margin 18 996 | 20 552 | 20 552 -> margin 24 504 |
| PCM ring | 32 768 | 65 536 (+32 768) | 32 768 | 65 536 |
| `__end__` | 0x20079368 | 0x20078568 | 0x2006EC24 | 0x2006DE24 |
| Stack in RAM (below 0x20080000) | 0 (8K, all scratch) | 4 096 | 0 | 4 096 |
| Malloc region `__end__`..`__StackBottom` | 27 800 | 27 288 | 70 620 | 70 108 |
| libldac malloc | ~24 400 | ~24 400 | ~24 400 | ~24 400 |
| Free malloc | ~3 400 | ~2 900 | ~46 200 | ~45 700 |
| Real stack / headroom vs 6 976 peak | 8 192 / 1 216 | 12 288 / 5 312 (more after 2a) | 8 192 / unmeasured | 12 288 / unmeasured |

Per-option SRAM cost:

| Option | Custom | Pimoroni |
|---|---|---|
| 2a frame cuts only | 0 static; +~3 KB transient in arena | same |
| 2b honest 12 KiB stack | 4 096 from RAM tail: free heap is only ~3.4 KB, so take it from the arena | 4 096 from the 46 KB free heap; no arena cut |
| 2b at 16 KiB | 8 192 from the arena | from free heap |
| 96k ring (f1rf F3) | +32 768 from the arena | from free heap if the arena is not cut (~9 KB left after ring + stack) |

Recommendation for the ring PR (f1rf.4, not this bead): one uniform constant,
`PL_UI_HEAP_NONFB_BYTES` 81 408 -> 45 056 (-36 352), which pays for ring + stack on
the custom board and leaves Pimoroni's arena margin at 24.5 KB. Custom board
nonfb margin is 19.0 KB over the measured peak. That is above the f1rf.8 rule
(>= 16 KB) **only if** the Buffered-frame-on and Cover peaks are no higher than
the 26 060 already seen. Both were unconfirmed (console dropped replies).
If either exceeds ~29 KB, the ring does not fit and something else must give
(s_strip666 11.5 K, s_bt_ring 10.6 K). Escalate, don't trim the margin.

Note the custom board's malloc margin (~2.9 KB) is thin. The FATAL check and
the `_sbrk` cap turn running out into a build error or a loud NULL, not a collision.

## 4. Beads (owner Ruby unless stated)

| # | Bead | Size | Depends | Content |
|---|---|---|---|---|
| fl24.1 | Pimoroni + streaming stack measurement | S, hardware, Tess | merge the v3 probe (e9c9fa13) as a debug-only instrument first | Pimoroni: boot (cyw43 init), LDAC 990 stream 10 min, backup restore, Settings tour. Custom: same with LDAC streaming. Report used_peak, ext_used, sbrk(0). **ext_used > 0 on Pimoroni is a finding**: it would fault-loop under 2b. |
| fl24.2 | Frame cuts (2a) | S, core | none | sort_unstable_by at import.rs:323 + backup.rs:246 with order-equality tests; with_thumbnail buffer to the heap; re-run call-graph tool, put the top five in the bead. Host tests only. |
| fl24.3 | Honest stack + guards (2b) | S-M, firmware | fl24.1, fl24.2 | PICO_STACK_SIZE 0x3000 (or 0x4000 per the rule in 2b), `_sbrk` override, PICO_USE_STACK_GUARDS=1, FATAL check, CMake comment fixed. **Do not merge without fl24.4.** |
| fl24.4 | STKOF-safe HardFault path (2c) | S, firmware | none (lands with or before fl24.3) | naked prologue: MSPLIM=0 + emergency SP; recorder kind "stack overflow" + core id; debug-remote `STKTEST 0|1` that recurses on core0/core1 until it faults. |
| fl24.5 | Hardware proof | S, Tess | fl24.3, fl24.4 | both boards: boot, enumerate, pair/stream LDAC 10 min, backup restore, render/compose bench vs main (+-0.3 ms); `STKTEST 0` and `STKTEST 1` each give one reboot + panic record "stack overflow core N", then a clean boot. |

Ordering vs f1rf:
- **f1rf.3 is not blocked.** It rate-parameterises constants with host tests
  and does not change ring capacity.
- **f1rf.4 (F3, the ring grows to 64 KiB) depends on fl24.3**, and owns the
  `PL_UI_HEAP_NONFB_BYTES` cut in sec 3, plus the Buffered-frame / Cover heap
  re-measurement on the custom board. Add the dep: `bd dep add pico-link-f1rf.4 pico-link-fl24.3`.
- fl24.3 and fl24.4 ship as one merge. A guard without a safe fault path
  turns an overflow into a lockup, which is worse than today.

## 5. Must be verified on hardware

1. Pimoroni ext_used/used_peak during cyw43 init and LDAC streaming (fl24.1).
   This is the one fact that can change the size.
2. Both boards boot and enumerate with MSPLIM on (a guard set too high
   boot-loops: test with knob-hold / BOOTSEL available).
3. STKTEST on each core produces a recorded reboot, not a lockup.
4. Render/compose timing unchanged (stack partly in striped SRAM).
5. libldac handle allocates under the new `_sbrk` cap on the custom board
   (LDAC 990 connects).

## 6. Debt named

- Quick path rejected: "set PICO_STACK_SIZE lower to match reality and move
  on". That fixes the symbol, not the silence.
- Quick path rejected: switching MSP to a static .bss array inside `main()`.
  It works, but it hides the real stack from every SDK symbol and from the guard.
- Accepted small debt: the firmware `_sbrk` duplicates ~15 SDK lines. It is
  contained, weak-symbol sanctioned, and easy to undo.
