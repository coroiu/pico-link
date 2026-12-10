# Render census: what the ~13 ms "front phase" is (pico-link-rkjz)

Tess, 2026-12-10. Measurement only: no core render logic changed. Branch `bd-pico-link-rkjz`
(from `bd-pico-link-y8tf` 3efe9575). Board: sacrificial `pico_link_hw`, no panel, no antenna.
Build knobs: `PL_DEBUG_REMOTE + PL_CORE1_COMPOSE + PL_CHASE + PL_CHASE_TS + PL_RENDER_CENSUS`.
Captures: `tools/compose-bench/device/captures/rkjz-census-2.log` (+ `-analysis.txt`); script
`tools/compose-bench/device/census.py`, analysis `analyze_census.py`. 2 device rounds used (of 3).

## Verdict

The front phase is **not** layout, `rebuild_root`, or navigator frame setup (that is 0.8 ms of it).
It is pixel painting by core 0 through slow generic per-pixel paths, in this order:

| Segment (menu, ms from render start) | ms | What runs |
|---|---|---|
| 0.00 - 0.85 | 0.85 | App state, layout/measure, paint plans, damage (up to the sink `open`) |
| 0.85 - 2.10 | 1.25 | `chase_begin` SPI preamble (~0.1) + `Canvas::clear` of the damage bands (`FrameBuffer565` fill, 84-87% of samples) |
| 2.10 - 5.10 | 3.00 | rail (`draw_rail`): `Shape::coverage`, `GroundRef::sample565`, glyph blend, `stroke_rrect` |
| 5.10 - 6.18 | 1.08 | status strip (`draw_status_bar`): glyph blend + `GroundRef::sample565` -> **T24 = 6.0 ms** |
| 6.18 - 13.75 | 7.57 | first slot (selected pill): `paint_pixel` 49%, `fill_rrect` 18%, `GroundRef::sample565` 11% -> **T1 = 13.4 ms** |

The release at 24 waits for clear + rail + strip (5.3 ms of paint); the first slot is 7.6 ms
for 40 rows because it is the **selected row**, painted by `Canvas::fill_rrect` with
`Paint::Lift(Lift::Selected)` (`core/src/render/theme.rs:128`). Later slots (34 rows) cost ~1.2 ms.
That also explains the 10.7-11.5 ms focus-move render on main (hypothesis from the same data, not
measured on main): setup 0.8 + the pill 7.6 + its text ~1.2 + rest.

Root cause (read, `core/src/render/paint.rs:343-354`): `fill_rrect` has a fast run-based path
(`lift_in_place`) only when `comp.field_in_place()` (`Resolve::InPlace`, no art, field ground).
The 666 panel path is `Resolve::Keys`, which falls to `for_pixels` + `Filled::at` + `paint_pixel`
for EVERY pixel of the pill, including the fully covered interior, about 1 us per pixel.

## Measured (ms, medians)

Timing pass (SysTick sampler off, `RBENCH 15`, `ch:`/`rl:` lines), chase build:

| Scene | open | T24 | T1 (2nd release) | render | core-1 blocked | dma_wait | compose_max | core-1 done |
|---|---|---|---|---|---|---|---|---|
| menu | 0.82 | 5.89 | 13.22 | 15.86 | 9.72 | 8.42 | 2.04 | 43.88 |
| Settings | 0.81 | 5.91 | 13.37 | 23.99 | 9.85 | 7.16 | 2.01 | 43.46 |
| Headphones | 0.66 | 6.03 | 15.44 | 15.56 | 12.07 | 8.38 | 1.91 | 46.73 |
| Home | 0.90 | 6.91 | none (one release, 240) | 18.67 | 15.05 | 7.99 | 0.98 | 45.54 |

T1 = time of the first release after the one at 24 (menu 64, Settings 59, Headphones 72).
Home releases only at 24 and 240. `blocked/dma_wait/compose_max` are core 1's `blocked_us`,
`dma_wait_us`, `compose_max` per frame (all 30 strips); core 1 is idle-blocked for ~10-15 ms,
i.e. it is waiting for core 0 in the front phase, which is the point. Release-time series are in
the log (`rl:` lines), e.g. Settings 24@6.0 59@13.6 88@16.1 117@18.4 146@20.3 175@22.2 204@24.4 240@24.5.
The sampler costs ~5% (menu T24 6.18 vs 5.89 off); the phase table below is from the sampled run.

Phase table, sampled run (ms per frame, from samples, 10.007 kHz, 10-11 frames per scene):

| Scene | pre-24 | 24..T1 | after T1 | render |
|---|---|---|---|---|
| menu | 6.15 | 7.63 | 2.68 | 16.50 |
| Settings | 6.13 | 7.62 | 9.99 | 24.80 |
| Headphones | 6.32 | 9.70 | 0.11 | 16.21 |
| Home | 7.20 | 12.10 | 0 (no 2nd release) | 19.32 |

Top functions in the front phase (menu, t < T1, 13.8 ms/frame sampled; Settings/Headphones within
+-4 points of these; Home differs, below):

| % | ms | function |
|---|---|---|
| 28.0 | 3.85 | `render::paint::paint_pixel` (paint.rs:234) |
| 12.7 | 1.75 | `GroundRef::sample565` (backdrop.rs) |
| 10.4 | 1.43 | `Canvas::fill_rrect` (paint.rs:343) |
| 9.6 | 1.33 | `Canvas as BlendTarget>::glyph` (text) |
| 7.9 | 1.09 | `FrameBuffer565` fill (the clear) |
| 5.4 | 0.75 | `Shape::coverage` (paint.rs) |
| 3.6 | 0.50 | `Compositor::sample565` |
| 1.6 | 0.23 | `alarm_pool_irq_handler` (IRQ stealing, SDK timer) |

Home (no pill; the hero, `render/hero.rs`, is the whole render; front = 0..2*T24): `GroundRef::sample565`
29% (4.2 ms), glyph blend 22% (3.2 ms), `Compositor::sample565` 9%, clear 8%, `Shape::coverage` 5%,
`Atlas::glyph` 5%. Home is glyph/ground-sample bound (per-pixel dithered field sampling under text), not
fill bound.

Other cost seen: `sample_and_debounce_callback` 0.7-1.2 ms per frame (5-9% of samples, a timer IRQ
that interrupts the render) plus `dcd_event_handler`, `alarm_pool_irq_handler`; that is real
core-0 time stolen from every render, unrelated to the UI code.

## Which fix is cheapest

1. **Run-based fill for `fill_rrect` under `Resolve::Keys`** (`paint.rs:343`, mirror `lift_in_place`):
   fully covered interior of each row as a run (`Lift::Selected` under Keys is
   `if slot == KEY_FIELD { lift.key() }`, else `sample565`+`lift.over`; `Surface` full coverage is a
   constant fill), corner pixels per pixel as now. Pixel-identical by construction and covered by the
   goldens and the random-walk byte-identity test. Estimate (not measured): the pill goes from 7.6 ms to
   ~1.5-2 ms, T1 from 13.4 to ~8 ms for menu/Settings/Headphones, and a focus-move render from
   ~10.7 to ~5. This is the lever. It is a render-internals change, not a cache.
2. NOT a cache of layout: setup is 0.85 ms total (layout + plans + damage); `rebuild_root` skipping
   saves at most ~0.8 ms of 13.4.
3. Rail = 3.0 ms painted whole (224 rows, `Shape::coverage` + ground sampling) before release(24) because
   it overlaps title rows 16..24 (`chrome.rs:124-137`). Painting only the rail's top slot before the
   release, or the strip first, would pull T24 from 6.0 to ~3.3 ms; it does not move T1 unless the rail is
   also released per slot. Second lever.
4. Clear 1.25 ms (three cycles per pixel, already near store speed; a DMA fill is possible, small).
5. Home: separate problem, text-over-field per-pixel ground sampling (`GroundRef::sample565` +
   glyph blend, 51% of render); a per-row ground cache for glyph runs is the shape of the fix (F4b/`ie2b`).

## Method and caveats

- (A) `PL_CHASE_TS` (st7789.c): `st7789_chase_release` records (y, us since render start) in a static
  array (48 max); core 1 counts `blocked_us` (time `c1_avail` was false), `dma_wait_us` (time in
  `C1_WAIT_DMA` while busy), `compose_max`, first compose and done times; logged as `ch:`/`rl:`
  lines in `main.c`. Release builds (knobs OFF) are unaffected (below).
- (B) `PL_RENDER_CENSUS` (census.c, new): SysTick on core 0 at 10.007 kHz (detuned so it does not phase
  lock with 1 kHz timers), ISR in RAM, naked, reads the stacked PC + LR + up to 3 flash-looking words of
  a 96-word stack scan, 1,500 samples in RAM, dumped by `CENSUS DUMP` (paced). Only frames with RBENCH
  or RBLOG are sampled. The sampler costs ~0.3 ms (~5%) per render.
- The stack-scan callers are unreliable (stale words; 85% of samples had no `draw_*`/widget frame within
  the first 4 candidates), so the per-segment attribution uses TIME boundaries from the data
  (open timestamp; clear ends at the 95th percentile of samples with `Canvas::clear` on the stack;
  strip starts at the 5th percentile of `draw_status_bar` samples). Boundaries were stable within 0.3 ms
  across all four scenes. Self-time per function is exact (PC), the segment names are inferred.
- Home's strip/hero split is the least certain (T24 is 7.2 there, strip start 5.2).
- The first census round lost 9-20% of dump lines to the log ring; round 2 paces the dump and dumps
  twice, so 0-368 lines missing; `analyze_census.py` reports the missing count per scene.
- Not measured: a real panel, LDAC, the 666 wire bytes. The fill estimate in "Which fix" is a
  projection from 7.6 ms at ~1 us/pixel, not a measurement.

## Gates

- `cargo test --workspace --no-fail-fast`: 1460 passed, 0 failed (same as y8tf; no Rust changed).
- OFF release build (knobs default, `pico_link_hw`, fresh dirs): this branch text 1,094,700 / data 0 /
  bss 399,788 == `bd-pico-link-y8tf` (the base), and `pico_link.bin` is byte-identical (`cmp`).
  Against current main (1,091,836 / 0 / 399,788) it is +2,864 text, which is F4a's core change in the
  base branch, not this bead (bss equal). Census/TS ON build: text 1,119,160, bss 447,960.
