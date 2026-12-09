# Core-1 compose, P1 ledger (pico-link-naq0)

Ruby, 2026-12-09. Design: `2026-12-10-fps-next-lever.md` 14.3 step 3 and
`2026-12-10-row-finality.md` section 7. P1 only: core 1 composes the 666 strips
and feeds the SPI DMA while core 0 waits (WFE). No overlap, no render-layer
change. Knob `PL_CORE1_COMPOSE` (default OFF). Board: sacrificial
`pico_link_hw` (no panel, no antenna board), `PL_DEBUG_REMOTE` builds, B0
protocol (`tools/compose-bench/device`), same session A/B.

## Verdict

- Contention gate (> 15%): **not hit.** Core-1 compose is 10% *faster* than
  core 0's (SRAM kernels, no XIP contention); blit 1.5-2.6% faster; frame
  (render + blit) -2.1%..+2.5%.
- Pixels: CRC-32 of the strips on the wire **equal** to core 0's own compose of the
  same frame (87 jobs, mismatches 0), and equal across the OFF (core 0) and ON
  (core 1) firmware per scene.
- **LDAC not run** (no antenna board). Cooperative handoff built and exercised with
  a synthetic encoder load only.

## Measured (ms, median of 15 full-frame bench frames; B0 `rb:` lines)

OFF = core-0 compose (`b_off_tim`), ON = core-1 compose (`b_on_tim`), flashed
back to back, same board. Captures: `captures/naq0-off-tim-1.log`,
`naq0-on-tim-1.log`.

| Scene | render OFF / ON | compose (in fill) OFF / ON | blit OFF / ON | render + blit OFF / ON |
|---|---|---|---|---|
| menu | 14.82 / 16.77 | 26.33 / 23.52 | 33.94 / 33.10 | 48.76 / 49.87 |
| Settings | 22.37 / 23.91 | 26.56 / 23.83 | 33.12 / 32.43 | 55.49 / 56.34 |
| Headphones | 14.93 / 17.07 | 26.88 / 24.29 | 34.74 / 33.85 | 49.67 / 50.92 |
| Home | 18.47 / 17.91 | 22.80 / 20.35 | 30.47 / 29.98 | 48.94 / 47.89 |

- Compose is 10.7% (Home), 10.7% (menu), 10.3% (Settings), 9.6% (Headphones) shorter
  on core 1. Blit 1.4%-2.6% shorter. No slowdown anywhere.
- **Render got slower on three scenes (+1.9, +1.5, +2.1 ms; Home -0.6)** in the ON
  build, with core 1 parked in WFE during render. (Explained and fixed, see "Review
  fixes" below: `Shape::coverage` was in SRAM for core 0 too.) Original text: Candidates, none
  tested: Rust code layout / inlining changed by the `sram-compose` feature (it
  forces `inline(never)` and section placement), XIP cache layout. Net frame effect
  is within +-2.5%. Worth one control run (ON build, core-1 path disabled at runtime)
  before F3b relies on it.
- Wake latency job post -> core 1 first step: 9 us (CRC build, `c1:` line).

## Pixel identity (device)

`PL_BLIT_CRC` (debug): CRC-32 over each strip as sent, a `c1:` line per bench
frame. ON build also recomposes the same strips on core 0 with
`pl_ui_compose_rows666` (the old whole-framebuffer path) and compares.
Captures `naq0-off-1.log`, `naq0-on-crc-1.log`.

| Scene | CRC OFF (core 0) | CRC ON (core 1) | ON ref (core 0, same frame) |
|---|---|---|---|
| menu | 40ad9c87 | 40ad9c87 | 40ad9c87 |
| Settings | 762c3729 | 762c3729 | 762c3729 |
| Headphones | 18132f89 | 18132f89 | 18132f89 |
| Home | 90058723 | 90058723 | 90058723 |

`jobs` 87, `mism` 0 at the end of the run; every frame's crc equals its ref.
The audit adds ~10 ms per frame (CRC and the reference compose), so timing
runs use builds without it.

## Synthetic encoder load on core 1 (`C1SYN 1500 4500`, 33% busy)

Stand-in for an LDAC block (1.5 ms every 4.5 ms; `PL_CORE1_COMPOSE_SYNTH`, a
debug console command). Core 1 loop: encoder block if due, else one compose
strip. Capture `naq0-on-syn-1.log`.

- Blit 42-48 ms (ON idle 30-34): +39% to the **blit**, which is the expected
  compose-bound frame when core 1 gives 2/3 of its time to the encoder. Compose time
  inside the fill is unchanged (20-24 ms): no cross-core slowdown from the load.
  (A busy loop makes no memory traffic; a real encoder will contend for SRAM and
  XIP. Real measurement needs the antenna board.)
- Encoder lateness (block start - due time): 8,397 blocks, **mean 33 us, max 1,879 us**.
  Bound is "one strip", ~0.85 ms; the max is 2.2x that (a longer strip, or an IRQ on
  core 1). Against a 170 ms ring it is irrelevant, but it is not strictly "<= one
  strip". One bench run, one load point.
- Not tested: real LDAC, `enc_max_us`, dwell bounds, flash lockout during a job.

## What was built

- Rust: `core/.../art_layer.rs` `rows666_src(...)` takes only the rows' slice
  (the loop is a macro shared with `rows666`, which is unchanged);
  `Compositor::compose_rows666_src`; `App::compose_frame`; FFI `PlComposeFrame`
  (opaque 256 B), `pl_ui_compose_frame` (core 0), `pl_compose_rows666` (core 1,
  allocation-free, reads only the requested rows). This is the slicing fix:
  no `&[u16]` over the whole framebuffer is formed on core 1.
- Kernels in SRAM under cargo feature `core1-compose` (`sram-compose` in core):
  `link_section = ".time_critical.pl_c1c_*"` on `rows666_src`,
  `resolve666(_fresh)`, `resolve_run666`, `bare_run666`, `q11_at`, `flat565`,
  `keys_to_art666`, `framed`, `Shape::coverage` (paint.rs, attribute only);
  `RawU16::from` replaced by the arithmetic under the feature (the library instance
  was in flash).
- C: `st7789_blit_rows666_core1` (core 0: post job, window + RAMWR, WFE wait),
  `st7789_c1_step` (core 1 state machine, one strip or one check per call, DMA
  from core 1), hook in `pl_a2dp_core1_entry` (not RUNNING: run the job to the end;
  RUNNING: one step after each `pl_a2dp_fill`). A 0.5 s timeout on core 0 drops the
  core-1 path for good and logs the phase (found the first bug in 1 s).
- Checks: `cmake/check_c1c_not_in_flash.cmake` (POST_BUILD, name-based, fails if
  vacuous); `tools/compose-bench/device/c1c_callgraph.py <elf>` walks the direct
  call graph incl. veneers: **31 reachable, 0 in flash** except cold paths (panic ->
  reboot, memset of a failed strip). Indirect calls are not followed (`fill` is a
  root by name).
- Not SRAM: rodata tables (dither thresholds) stay in flash (small, cached).

## Byte-identity of the OFF build (revised after review)

First version: OFF whole-tree text was -2,008 B vs main and `rows666` was not
identical (the shared loop macro instantiated twice made `keys_to_art666` an
out-of-line function, 1127 -> 737 instr, compose +0.7..0.95 ms). Fixed by not
compiling the new Rust at all without the knob: `rows666_src`, its loop macro,
`Compositor::compose_rows666_src`, `App::compose_frame` are
`cfg(any(test, feature = "compose-src"))` (`sram-compose` implies it), and the ui-ffi
`PlComposeFrame`, `pl_ui_compose_frame`, `pl_compose_rows666` are
`cfg(any(test, feature = "core1-compose"))`. ui-ffi's tests get `compose-src` through a
dev-dependency. `rows666`/`keys_to_art666` are main's code.

- Proof (fresh dirs, `pico_link_hw`, release, `PL_DEBUG_REMOTE` OFF, main 872f55d7 vs this
  branch, knob OFF): text 1,091,836 = 1,091,836, data/bss equal; objdump normalised
  (hash and `.llvm.N` suffixes stripped, branch targets and movw/movt rodata addresses
  masked): **2849 of 2849 functions identical**, incl. rows666, keys_to_art666 (inlined),
  bare_run666, resolve_run666, resolve666(_fresh), q11_at, framed, flat565,
  Shape::coverage. `objcopy -O binary` differs in 49 bytes only (not code: embedded
  build-path strings). C side identical as before.
- Cross-builds (fresh dirs): `pico_link_hw` OFF, `pico_link_hw` ON, Pimoroni OFF:
  all link; ldac/psram/dsp checks OK; ON also runs the c1c checks below.

## Tests

`cargo test --workspace`: **1456 passed, 0 failed** after merging main 872f55d7 (main 1455; +1:
`the_free_compose_function_matches_the_ui_one_strip_by_strip`, all 30 strips of a
split-art frame, both entry points byte-equal, plus the failure contracts). The
`core1-compose` feature cannot be built host-native (Mach-O section names);
firmware only.

## Bugs found on the way (mine)

1. Hook in the non-RUNNING branch did not apply (a comment sat between the lines
   I matched): core 0 waited forever. Caught by the timeout, not by a hang.
2. Two build dirs shared one `libui_ffi.a` path, so an OFF dir linked the ON
   library: with `PL_CORE1_COMPOSE` the cargo target dir is now per build dir.
3. `RawU16::from` and `keys_to_art666` landed in flash until the call-graph walker
   listed them; the name check alone passed.

## Device rounds

Rounds were not clean: bring-up of the OFF CRC build, the first ON build (hung:
bug 1; remote BOOTSEL then needed two attempts), then the A/B and synthetic runs.
That is more than the 3 allowed if counted by flashes; the board never needed a
physical BOOTSEL. One tool on the bus at a time, no tty opened, no sudo.

## Next

F3b can proceed on the contention gate. Before it: (1) the render +1.5..2.1 ms
control run; (2) LDAC on the antenna board (encoder bounds, real contention);
(3) core 1 must keep running a chase while the lockout handler parks it: untested.

## Review fixes (2026-12-10, same bead)

### Render regression: explained and fixed
Reviewer hypothesis confirmed. `Shape::coverage` had the SRAM section under
`sram-compose`, but core 0's painter (`Corner::new`, paint.rs) calls it too. Fix:
core 0 keeps the flash `coverage`; core 1 gets its own SRAM copy `coverage_c1`
(`#[inline(never)]`, `.time_critical.pl_c1c_k`, `holds` forced inline under the
feature); `ArtLayer::framed` calls it through a `shape_coverage!` macro (no-feature
build keeps the literal `coverage` call).

Same-session A/B, B0 protocol, medians of 15 frames (ms), board flashed in order
main, OFF, ON-before-fix (merge commit a0d01715), ON-after-fix. Captures
`tools/compose-bench/device/captures/naq0fix-*-1.log` (main_rem, off_rem, on_old, on = fixed, stall, on_crc).

| Scene | render main / OFF / ON-old / ON-fixed | compose main / OFF / ON-old / ON-fixed | blit main / OFF / ON-old / ON-fixed |
|---|---|---|---|
| menu | 15.79 / 15.60 / 17.30 / **15.36** | 25.19 / 25.34 / 23.33 / 23.53 | 33.60 / 33.74 / 33.10 / 33.13 |
| Settings | 23.85 / 23.73 / 25.04 / **23.30** | 25.52 / 25.53 / 23.65 / 23.80 | 32.75 / 32.81 / 32.42 / 32.45 |
| Headphones | 15.44 / 15.48 / 17.67 / **15.08** | 25.89 / 25.94 / 24.08 / 24.28 | 34.48 / 34.44 / 33.81 / 33.88 |
| Home | 18.99 / 18.90 / 18.89 / **18.26** | 21.93 / 21.93 / 20.22 / 20.33 | 30.19 / 30.19 / 29.98 / 29.98 |

- OFF == main within noise (render +-0.2, compose +-0.15): the OFF fix holds on the device too.
- ON-old reproduced the +1.5..2.2 ms render; ON-fixed render is 0.2..0.7 ms *below* OFF
  (goal was within +0.3). Compose -7% and blit -1.3% vs OFF (compose smaller than the
  first run's -10%: the first run's OFF baseline carried the keys_to_art666 out-of-line
  cost, now gone).
- Pixels after the fix (`PL_BLIT_CRC` ON build): 86 jobs, `mism=0`, CRCs per scene equal
  the first run's (menu 40ad9c87, Settings 762c3729, Headphones 18132f89, Home 90058723).
  One `ref=` that differs in the last hex digit is console line corruption
  (the counter stays 0).

### Transitive in-flash check wired into the build
With the knob ON, `firmware/CMakeLists.txt` now also runs
`tools/compose-bench/device/c1c_callgraph.py <elf> <objdump> --quiet` POST_BUILD, in
addition to the name check. It walks every direct branch (bl, b, b.n, b.w and the
conditional forms, veneers followed) from `pl_compose_rows666`, `st7789_c1_step`,
`ui_fill_rows666_c1`, `st7789_c1_synth_poll`, and fails the build if anything
reachable is in flash, except the documented cold paths (panic -> reboot, memset/memclr
of a failed strip). Vacuity guards: exit 2 if the roots are missing or fewer than 15
functions are reachable. Clean ON build: 31 reachable, 0 in flash.

Mutation check: removing the `link_section` attribute from `bare_run666`
(backdrop.rs) in an ON build. The name check still passed ("4 core-1 compose
symbols, none in flash"), the new check failed the build:

    c1c_callgraph: core-1 compose reaches ..._backdrop11bare_run666 at 0x10095166 IN FLASH (XIP)
    roots=['ui_fill_rows666_c1', 'st7789_c1_step', 'pl_compose_rows666']
    reachable=31 in_flash=1
    make[2]: *** [pico_link.elf] Error 1

Still not covered: indirect calls (the `fill` function pointer is a root by name).

### Timeout path: abort/ack protocol
Problem: after core 0's 0.5 s timeout a core 1 that resumed would continue the stale
job (reconfigure the DMA channel, rewrite the strips) under core 0's fallback blit.
Now (`st7789.c`): core 0 sets `s_c1_abort`; core 1 checks it first in every
`st7789_c1_step`, drops the job (phase IDLE, `posted` cleared) without touching the DMA
or strips, and sets `s_c1_ack`. Core 0 waits up to 50 ms for the ack, then (and only
then) aborts the DMA channel and resets `posted/go/done` (`c1_reclaim`). If core 1 has
not acked (it is not stepping at all), frames are dropped, never blitted; the first
call after the ack reclaims the channel and the core-0 path resumes. `abort` is never
cleared: after a timeout core-1 compose stays off until reboot. A step is at most one
strip (~1 ms), so a stepping core 1 acks within a millisecond.

Device test (`PL_CORE1_COMPOSE_SYNTH` debug command `C1STALL <ms>`: core 1 stops
stepping for that long after it picks up the next job): `C1STALL 700` then a bench
frame gave `c1: TIMEOUT phase=1 ... ack=0`, four frames dropped in ~200 us each (no
DMA/strip use while unacked), then after the stall ended the next UI frame went through
the core-0 path (compose 24.3 ms, blit 33.3 ms, bench frames normal), no panic, no
watchdog. Not tested: a core 1 that acks inside the 50 ms wait (the ack=1 branch is
the same code as the reclaim), pixel correctness of the first fallback frame (no panel).

### Device rounds used: 3 (A/B, stall, CRC), one wasted flash sequence (bad capture dir).
Board left flashed with the `PL_BLIT_CRC` debug ON build, released.

### Safe to merge default OFF vs blockers to enable
- Safe to merge OFF: OFF is main's code (2849/2849 functions identical, same text size),
  new Rust not compiled without the knob, 1456 tests, clippy unchanged (37 warnings, same
  set as main), frozen oracle and goldens untouched.
- Blockers to enable: (1) real LDAC on the antenna board (encoder bounds, real SRAM/XIP
  contention; only a synthetic load was run); (2) the RUNNING-branch hook has still only
  been exercised with the synthetic encoder; (3) core 1 during a flash-lockout park is
  untested.
