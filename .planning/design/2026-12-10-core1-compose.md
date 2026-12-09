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
  build, with core 1 parked in WFE during render. Not explained. Candidates, none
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

## Byte-identity of the OFF build

- C side: a base tree with only my firmware/ changes, knob OFF, is **byte-identical**
  to main (`objcopy -O binary` cmp; text 1,092,508).
- Whole tree, knob OFF: **not identical**: text 1,090,500 vs 1,092,508 (-2,008),
  data 0, bss 399,788 equal. Cause: new Rust functions repartition codegen units
  and shift inlining; behaviour is unchanged (compose oracle, goldens and the full
  suite pass). I could not make it identical without gating all new Rust off, which
  would leave the host tests unable to cover it.
- Cross-builds (fresh dirs, release): `pico_link_hw` OFF, `pico_link_hw` ON,
  Pimoroni OFF: all link; ldac / psram / dsp not-in-flash checks OK; ON adds the c1c
  check (+3.3 KB text, +48 B bss).

## Tests

`cargo test --workspace`: **1439 passed, 0 failed** (base main 1438; +1:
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
