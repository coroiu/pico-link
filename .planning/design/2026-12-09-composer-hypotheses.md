# Composer optimisation: hypothesis ledger

Bead `pico-link-ey4q`, 2026-12-09. Method: one change per experiment, baseline
and variant measured the same way, pixel-identical unless stated, keep only
measured repeatable gains. Status of every hypothesis is in the verdict table
(section 6); the sections give the experiment and the numbers. Device
measurements are section 5, the recommendation section 7.

## 0. Instruments

### 0.1 Host timing: `compose_bench`

`core/examples/compose_bench.rs`, driven by `tools/compose-bench/run.sh OUT N`
and compared with `tools/compose-bench/ab.py BASE... VARIANT...`.

- Cases: full repaints of real scenes (`frame565/*` in-place 240x240 as on the
  Pimoroni; `frame666/*` keyed render plus `compose_rows666` of every row,
  320x240 as on `pico_link_hw`), and the paint kernels alone over the house
  field (`kernel/*`, in-place and keyed).
- Each case: 3 discarded batches, then 15 batches of about 30 ms; the figure is
  the median batch. A run is repeated 3 times; `ab.py` takes the median of the
  run medians.
- **Noise floor (control: the same build, 3 runs against 3 runs):** every case
  of 9 us or more is within +-1.4%. The two cases near 1 us (`clear/keys`) move
  by up to 7.5% and are not used. **A host delta under 3% is treated as no
  gain.**

### 0.2 Device-relevant evidence without the device: thumbv8m instruction counts

`cargo build -p ui-ffi --release --target thumbv8m.main-none-eabihf`, then
`arm-none-eabi-objdump -d -C` of `libui_ffi.a` (the archive the firmware links),
counting the instructions executed per pixel on the hot path. It is exact and
has no noise, but it is a count, not a time. Counts are of the instructions
between two addresses of the loop, so a rarely taken side path inside the range
is counted too.

Calibration against the one device figure that exists: `isko.26` measured the
ground fill at ~39 cycles/px (15 ms per 240x240, Pimoroni, before streaming). The
baseline disassembly gives 22 instructions per pixel in `fill_run` plus 125 per
16 px cell of set-up and call overhead in `fill_row565`: 29.8 instr/px. So
**~1.31 cycles per instruction** on this code (flash at 50 MHz then; 75 MHz
since). Device estimates below use it and are marked "est.".

### 0.3 Not available

An instruction-accurate Cortex-M33 emulator (unicorn in a scratch venv) would
have given whole-frame dynamic counts of the shipped archive. Installing it was
denied by the permission system; not worked around.

## 1. Baseline (main 84e216a)

Host, median of 3 runs:

| Case | us |
|---|---|
| `frame565/a_menu/240x240` | 120.6 |
| `frame565/a_home/240x240` | 205.3 |
| `frame565/a_home_nolink/240x240` | 116.2 |
| `frame565/a_confirm/240x240` | 234.7 |
| `frame565/a_devices/240x240` | 146.8 |
| `frame565/a_settings/240x240` | 143.9 |
| `frame666/a_menu/320x240` | 250.6 |
| `frame666/a_home/320x240` | 398.3 |
| `frame666/a_confirm/320x240` | 526.3 |
| `kernel/clear/inplace` (240x240 ground) | 68.6 |
| `kernel/lift216x160/inplace` (clear + lift) | 162.4 |
| `kernel/clear216x160/inplace` | 42.3 |
| `kernel/ink90_96x30/inplace` | 18.6 |
| `kernel/stroke216x160/inplace` | 12.6 |
| `kernel/text_row60/inplace` (29 glyphs, 60% ink) | 12.7 |
| `kernel/text_row100/inplace` | 12.6 |
| `kernel/text_hero100/inplace` | 20.1 |
| `kernel/text_meta60/inplace` | 9.3 |

Thumb, instructions per pixel on the hot path:

| Path | instr/px |
|---|---|
| Ground fill: `fill_run` loop | 22 (2 constant reloads, 2 stack reloads, 4 for the threshold lookup) |
| Ground fill: per 16 px cell in `fill_row565` + `fill_run` entry/exit | 125 (7.8/px): 4 bounds checks, both cell edges interpolated from the nodes every cell |
| Ground fill total | 29.8 |
| Lift row, pixel on bare field (`lift_row565`) | 54 |
| 666 compose, bare-field pixel (`resolve666`, after `expand666` already wrote it once) | 42 |
| Glyph, zero-coverage pixel (`draw_glyph`) | ~24 (bounds-checked nibble fetch, alpha multiply and divide) |
| Glyph, blended pixel, in place | ~145: the 24, clip test (`Rectangle::contains` call per damage rect), index and bounds check, ~80 for the inlined `blend565` (6 constant divides) |

Device, from `field-speed.md` section 5 (Pimoroni, before streaming, flash at
50 MHz): full frame ~32 ms own time; ground fill 15, glyphs 9, plan 3, rail 2.4,
status bar 1.4.

## 2. Hypotheses, ranked by predicted gain

Ranking before any experiment, by the device time each path owns and the share
the disassembly says is avoidable: H1 ground kernel (15 ms path, 7 of 22
instructions avoidable), H2 ground cell set-up (same path, most of 125 per cell
avoidable), H6 glyph blit (9 ms path, most of the per-pixel overhead is clip and
fetch), H5 blend arithmetic (inside H6's path and every translucent fill), then
the lift row, compile flags, and the 666 path.

### H1. Ground fill kernel: register spills and reloads (seed H1, H5)

- **Statement.** `fill_run` reloads two mask constants and two step values from
  the stack every pixel and spends four instructions finding the dither
  threshold. Packing by shifts alone (no masks: a sum never reaches bit 24, see
  `no_field_value_needs_clamping`) and walking a threshold table by pointer
  frees the registers.
- **Prediction.** 22 -> 15 instr/px in the loop; ground fill 29.8 -> ~22.8
  instr/px (-23%); device ground fill 15 -> ~11.5 ms est.
- **Experiment.** `pack13` as `((r+t5)>>19 << 6 | (g+t6)>>18) << 5 | (b+t5)>>19`;
  `THRESHOLDS_RUN`, a const table of the 8 dither rows repeated to 24 entries so
  a run of up to 16 pixels reads its thresholds in order; `fill_run` zips the run
  with the thresholds. One `black_box(())` still stops LLVM unrolling by four
  (unrolled: 97 instructions per 4 px, with 20 stack accesses).
- **Measurement.** Thumb: loop 22 -> **15** instr/px, no stack access in the
  loop; per cell 125 -> 144 (the split of runs longer than 16 px is counted in
  it). Total 29.8 -> **24.0 instr/px (-19%)**.
  Host: `kernel/clear/inplace` 68.5 -> 75.9 us (**+10.9%**, worse), full frames
  +5..8%. A per-row stack copy of the thresholds instead of the const table
  measured the same on the host (76.9 us).
- **Verdict.** Proven on the instruction count, contradicted by host timing.
  Kept as a device candidate (commit fcf427b). **Device (section 5): proven,
  -4.2 to -4.8 ms per 320x240 frame (-13 to -15%), the largest single gain.**
  The host was wrong in sign. Pixel identical.

### H2. Ground fill cell set-up: bounds checks and repeated edges (seed H2)

- **Statement.** `ArtField::for_cells` interpolates both edges of every cell
  from the nodes behind four bounds checks; the right edge of one cell is the
  left edge of the next.
- **Prediction.** Per cell 144 -> ~70 instructions; ground fill 24.0 -> ~19.4
  instr/px.
- **Experiment.** `for_cells` takes the two node rows as slices once, carries
  the right edge to the next cell, and loops over the cells by index. (An
  iterator-chain version was no better than the indexed one: its state spills.)
- **Measurement.** Thumb: per cell 144 -> **116** (99 in the caller's loop plus
  17 entering and leaving `fill_run`); ground fill 24.0 -> **22.25 instr/px**.
  Host against H1: `kernel/clear/inplace` 75.9 -> 69.6 us (**-8.4%**), full
  frames -3.4..-6.0%, `lift216x160` -4.8% (the lift and 666 loops share
  `for_cells`).
- **Verdict.** Proven, smaller than predicted (the cell loop still spills around
  the call). Kept. **Device: proven, -0.5 to -0.9 ms in place.** On the 666
  path it cost +0.7 ms of compose until H9 replaced the loop it fed; at the tip
  it is worth 0.6-0.8 ms there too (section 5.4). Pixel identical.

H1 + H2 together: ground fill 29.8 -> 22.25 instr/px (**-25%**); device ground
fill 15 -> ~11.2 ms est.

### H6. Glyph blit: clip once, skip by row, store opaque pixels (seed H6)

- **Statement.** `draw_glyph` pays a `Damage::contains` (a `Rectangle::contains`
  call per damage rect), an index and a bounds check for every inked pixel, and
  a full blend for pixels whose result is the ink itself.
- **Prediction.** Text kernels -40% on the host; opaque pixel ~145 -> under 30
  instructions, blended pixel -20%.
- **Experiment.** `BlendTarget::glyph` (default: the old per-pixel loop);
  `Canvas` overrides it with `for_rows` over the clipped box, a 16-entry alpha
  table per glyph, and a store of the ink for alpha 255 (full alpha does not
  depend on the destination, in place or keyed).
- **Measurement.** Thumb per glyph pixel: uncovered 24 -> **18**, opaque ~145 ->
  **~23**, blended ~145 -> **~121**. Host against H2: `text_row60` 12.6 -> 7.4 us
  (-41%), `text_row100` -52%, `text_hero100` -75%, `text_meta60` -37%; full 565
  frames **-4.5..-11.1%**, 666 frames -0.6..-6.1%.
- **Verdict.** Proven. Kept (fcd437f). **Device: proven, -1.3 to -3.4 ms in
  place, -1.0 to -3.5 ms of the keyed render.** Pixel identical.

### H5. `blend565` arithmetic: unsigned, no signed divides (seed H5)

- **Statement.** The three `div_euclid(255)` on a signed difference cost a
  `smull` and four fix-up instructions each; with the destination term inside
  the division every operand is non-negative and the result is the same.
- **Prediction.** Inlined blend ~94 -> ~65 instructions; text kernels -15%.
- **Experiment.** `mix = (d * (255 - a) + s * a + 127) / 255` in `u32`. An
  exhaustive test (64 destination levels x 256 source levels x 256 alphas, all
  three channels) holds it to the old arithmetic.
- **Measurement.** Thumb: blended glyph pixel ~121 -> **~90**. Host against H6:
  text kernels **-14..-19%**, `ink90_96x30` -14.3%, full frames **-2.3..-6.3%**
  (565 and 666).
- **Verdict.** Proven. Kept (068741c). **Device: proven, -0.5 to -1.8 ms in
  place, -0.5 to -1.2 ms keyed.** Pixel identical.

### H3. Lift row as a run kernel (seed H1/H3, the lift path)

- **Statement.** `lift_row565` spends 54 instructions on a bare-field pixel with
  8 stack accesses; the H1 treatment (non-inlined kernel, walked thresholds)
  should bring it near 45.
- **Prediction.** 54 -> ~45 instr/px; `lift216x160` -10%.
- **Experiment.** `lift_run`, built like `fill_run`.
- **Measurement.** Thumb 54 -> 49 (still 9 stack accesses: three multiplies and
  two packs need more registers than there are). Host `lift216x160/inplace`
  160.8 -> 165.0 us (+2.6%), frames +0.2..+0.9%.
- **Verdict.** Refuted: no gain above the noise floor. Reverted. A lifted pixel
  costs a ground fill (22) plus the lift (54); the saving is in not computing
  the ground twice, which needs the painter to know the pixels are still bare
  (see section 4).

### H6b. Glyph blit: test two pixels at once (seed H6)

- **Statement.** More than half of a glyph box is uncovered; testing a packed
  byte for zero skips two pixels with one compare.
- **Prediction.** Text kernels -15% more; frames -2%.
- **Experiment.** When the glyph's columns are unclipped, walk the row by byte
  pairs.
- **Measurement.** Host against H5: `text_hero100` -20.9%, but `text_row60`
  +5.5%, `text_meta60` +6.6%, keyed text +8..9%; full frames +0.4..+2.2%.
- **Verdict.** Refuted: nothing on frames, worse on the common small text.
  Reverted.

### H9. 666 compose: bare field by a run kernel (seed H4, custom board)

- **Statement.** `resolve666` tests the whole key family before the common
  bare-field case and spills in its inlined loop: 42 instructions per ground
  pixel at blit time on `pico_link_hw`.
- **Prediction.** 42 -> ~30 instr/px; `frame666` -5%.
- **Experiment.** `resolve_run666`, a non-inlined kernel over `THRESHOLDS_RUN`
  that tests `KEY_FIELD` first.
- **Measurement.** Thumb 42 -> **33** instr per bare-field pixel (6 stack
  accesses remain). Host against H5: `frame666` a_menu -3.1%, a_home -1.6%,
  a_confirm -3.8%; 565 frames unchanged.
- **Verdict.** Proven on the count, at the edge of the noise floor on the host.
  Kept as a device candidate (14ea965). **Device: proven, -2.8 to -3.3 ms of
  blit-time compose per 320x240 frame (-8 to -9%); no effect in place.** Pixel
  identical.

## 3. Where the branch stands (host, cumulative against the baseline)

| Case | Baseline us | Now us | Delta |
|---|---|---|---|
| `frame565/a_menu/240x240` | 120.6 | 113.5 | -6% |
| `frame565/a_home/240x240` | 205.3 | 178.9 | -13% |
| `frame565/a_home_nolink/240x240` | 116.2 | 101.1 | -13% |
| `frame565/a_confirm/240x240` | 234.7 | 215.7 | -8% |
| `frame565/a_devices/240x240` | 146.8 | 133.1 | -9% |
| `frame565/a_settings/240x240` | 143.9 | 129.0 | -10% |
| `frame666/a_menu/320x240` | 250.6 | 222.4 | -11% |
| `frame666/a_home/320x240` | 398.3 | 347.8 | -13% |
| `frame666/a_confirm/320x240` | 526.3 | 466.8 | -11% |

Device estimate from the instruction counts (not measured): ground fill 15 ->
~11.2 ms; glyphs 9 -> ~5-6 ms (a 29-glyph line modelled as 1800 uncovered and
1000 inked pixels: 188k -> 122k instructions at 60% ink, 89k at 100%); full
frame ~32 -> ~25 ms before streaming. The 25 ms stopping threshold is therefore
within reach but **not shown**: it needs the device.

## 4. Left out of the kernel loop, and why

Not tried on the host and why:

- **H7 damage narrowing** changes which pixels a transition repaints: a
  navigator and widget design question (`pico-link-pafr`), not a kernel one.
- **Lift without recomputing the ground** (follows H3): `Canvas` would have to
  know a rect is still bare field when it is lifted, e.g. a clear-and-lift
  primitive for cards and the selected row. Saves ~22 of 76 instructions per
  lifted pixel (Home card: ~24k px). Design question for `pico-link-pafr`.
- **666 single pass** (follows H9): `rows666` expands every pixel and then
  overwrites the key pixels; one pass would save the expand on every ground
  pixel. A rewrite of `rows666`, not a one-line experiment.
- **H9 seed (DSP extension, two pixels per operation):** the accumulators are 24
  bits wide and there are three per pixel, so two pixels do not fit the 16-bit
  lanes of `UADD16`/`SEL` without changing the precision, which would change
  pixels. Stable Rust has no intrinsics for them either. Not pursued.

## 5. Phase 2: device measurements

### 5.1 Instrument

Board: sacrificial `pico_link_hw` (RP2350B, 150 MHz, flash at 75 MHz, 320x240,
no panel, no antenna, Bluetooth up and idle, no audio streaming). The SPI blit
runs as on a fitted board.

Measurement patch: scratch branch `bd-pico-link-ey4q-measure` (never merged;
84e216a plus the patch, scripts and filtered captures in
`tools/compose-bench/device/`). It adds:

- one `rb:` console line per rendered frame: `pl_ui_render_ex` time, damage
  rows, the summed `pl_ui_compose_rows666` time and 666 blit time of the frame,
  whole blit time, idle tier, screen title;
- `RBENCH n` on the debug console: the next n loop iterations call
  `App::mark_dirty` first, the same full repaint the host `compose_bench` times;
- `-DPL_MEASURE_FORCE_565=ON`: `PL_BOARD_LCD_ART666` forced to 0, so the same
  board times the in-place 565 path at 320x240.

A variant build is the scratch branch with `core/` checked out from the product
commit. Procedure per build: remote BOOTSEL, flash, 6 s, then five scenes
driven over the debug console with `RBENCH 15` on each: Home after boot, the
menu (`NAV Y`), Settings (menu, down, down, select), Headphones (Home, select),
Home again. 15 full repaints per scene, median and min..max.

Checks on the instrument:

- Every frame used reports 240 damage rows, tier Active, and (666 builds) 240
  composed rows. No zero readings.
- Real transitions (the `NAV` frames, not forced) repaint 240 rows and take the
  same time as the forced frames of that screen (tip, 666: menu 14.81 and 15.04
  against 14.94 ms; Settings 22.29 against 22.28 ms).
- **Noise floor: a repeated flash of the same build agrees within 0.10 ms** on
  27 of 28 scene medians, worst 0.16 ms (base, H6, H5 in 565 mode; base and tip
  in 666 mode, render and compose; the first scene excluded). Within a run the
  15 frames span 0.3-0.7 ms. A device delta under 0.2 ms is treated as no
  change.
- The first scene (Home a few seconds after boot) is bimodal by up to 2.4 ms
  between runs of the same build, and one frame about 3 s after boot takes
  ~80 ms in every build (probably the Mac's now-playing helper delivering a
  track; not investigated). That
  scene is left out of the tables; Home again, at the end, is stable.
- The console drops whole lines now and then (four of 21 captures lost one or
  two of a scene's 15 lines). Frames are grouped by sequence number, so a lost
  line shortens a sample and does not move a median.

### 5.2 In-place 565 path at 320x240 (forced, as the Pimoroni board composes)

`pl_ui_render_ex`, ms, median of 15 (second flash in brackets where repeated).
The blit is 18.02 ms in every build.

| Build (cumulative) | menu | Settings | Headphones | Home |
|---|---|---|---|---|
| base 84e216a | 31.01 (31.04) | 35.68 (35.69) | 31.53 (31.48) | 32.66 (32.67) |
| + H1 fcf427b | 26.41 | 31.18 | 26.75 | 28.48 |
| + H2 e62d8f3 | 25.67 | 30.65 | 25.90 | 27.83 |
| + H6 fcd437f | 24.39 (24.44) | 28.50 (28.49) | 24.52 (24.53) | 24.38 (24.42) |
| + H5 068741c | 23.75 (23.79) | 26.69 (26.67) | 23.99 (24.05) | 22.86 (22.87) |
| + H9 14ea965 (tip) | 23.85 | 26.68 | 24.14 | 23.02 |
| tip without H2 | 24.77 | 27.57 | 25.17 | 23.78 |
| tip, `codegen-units = 1` + fat LTO | 24.52 | 27.48 | 24.91 | 23.30 |

| Step | menu | Settings | Headphones | Home |
|---|---|---|---|---|
| H1 | -4.60 | -4.50 | -4.78 | -4.18 |
| H2 | -0.74 | -0.53 | -0.85 | -0.65 |
| H6 | -1.28 | -2.15 | -1.38 | -3.45 |
| H5 | -0.64 | -1.81 | -0.53 | -1.52 |
| H9 | +0.10 | -0.01 | +0.15 | +0.16 |
| **Tip against base** | **-7.2 (-23%)** | **-9.0 (-25%)** | **-7.4 (-23%)** | **-9.6 (-30%)** |

H1's 4.2-4.8 ms over 76,800 pixels is 8-9 cycles a pixel for 7 instructions
removed: the count predicted it and the host timing had the sign wrong.

### 5.3 The board's own path: keyed render, 666 compose at blit time

Median of 15, ms. `render` is `pl_ui_render_ex`; `compose` is the summed
`pl_ui_compose_rows666` of the frame's 240 rows; the blit ends 1.1-1.2 ms after
the compose in every build (the SPI DMA already overlaps it), so render +
compose + 1.1 is the frame.

| Build (cumulative) | menu r / c | Settings r / c | Headphones r / c | Home r / c |
|---|---|---|---|---|
| base 84e216a | 16.59 / 36.62 | 26.10 / 35.67 | 16.46 / 37.07 | 22.66 / 33.93 |
| base, second flash | 16.65 / 36.60 | 26.04 / 35.64 | 16.56 / 37.08 | 22.64 / 33.87 |
| + H1 | 16.79 / 36.82 | 26.56 / 35.86 | 16.64 / 37.31 | 22.95 / 34.00 |
| + H2 | 16.64 / 37.47 | 26.14 / 36.44 | 16.50 / 37.88 | 22.45 / 34.70 |
| + H6 | 15.62 / 37.80 | 23.86 / 36.78 | 15.43 / 38.24 | 19.00 / 35.05 |
| + H5 | 14.98 / 37.80 | 22.63 / 36.72 | 14.90 / 38.19 | 17.99 / 34.98 |
| + H9 (tip) | 14.97 / 34.59 | 22.27 / 33.89 | 14.77 / 35.16 | 17.69 / 31.65 |
| tip, second flash | 14.94 / 34.61 | 22.28 / 33.90 | 14.85 / 35.06 | 17.53 / 31.66 |
| tip without H2 | 15.06 / 35.17 | 22.29 / 34.55 | 14.86 / 35.91 | 17.64 / 32.33 |
| tip, `codegen-units = 1` + fat LTO | 16.18 / 36.09 | 23.60 / 35.39 | 16.21 / 36.71 | 18.52 / 33.13 |

Whole frame (render + blit), base to tip: menu 54.3 -> 50.7 ms (-7%), Settings
62.9 -> 57.3 (-9%), Headphones 54.7 -> 51.0 (-7%), Home 57.7 -> 50.4 (-13%).

- H9: compose -2.8 to -3.3 ms against the build before it.
- H1 alone: +0.1 to +0.5 ms of render and +0.1 to +0.2 ms of compose on this
  path, which does not run `fill_run`. Small, at or above the noise floor, and
  unexplained (code placement is a guess, not tested). Outweighed about 10 to 1
  by its in-place gain, and H9 uses its threshold table.
- 76,800 pixels composed in 31.7-35.2 ms is 62-69 cycles a pixel, more than the
  keyed render itself. The wire needs 24.6 ms for the same rows at 75 MHz, so
  the blit is compose-bound by 7-11 ms.

### 5.4 H2 across both paths

In the cumulative ladder H2 made the 666 compose 0.6-0.8 ms slower (its
`for_cells` then fed the old inlined `resolve666` loop). With H9 in, the
question is whether H2 still costs there: the tip without H2 is 0.6-0.8 ms
slower in compose and 0.8-1.0 ms slower in place. H2 is a gain on both paths at
the tip.

### 5.5 H8: compile flags (seed H8)

- **Statement.** `codegen-units = 1` and fat LTO let LLVM inline across the
  crates and place the hot loops better.
- **Prediction.** -3% on both paths.
- **Experiment.** The tip with both set in `[profile.release]`; A/B against the
  tip. (`opt-level = 3` for the core crate is already in.)
- **Measurement.** In place +0.3 to +0.8 ms; keyed render +0.8 to +1.4 ms;
  666 compose +1.5 ms. The image is 10% smaller.
- **Verdict.** Refuted: slower on every frame type. Not committed. The two
  flags were not separated.

### 5.6 The 25 ms threshold

In place at 320x240 the tip measures 23.0-24.1 ms on three scenes and 26.7 ms
on Settings. The threshold was set on the 240x240 Pimoroni frame (57,600
pixels against 76,800); that board was not available, so its figure is an
estimate: 17-20 ms by pixel count from these numbers. The custom board's own
frame is 50-57 ms and is not a kernel problem any more (section 7).

## 6. Verdict table

Device figures are per 320x240 full frame on `pico_link_hw`, noise floor 0.1 ms.

| # | Hypothesis | Host / count | Device | Verdict | State |
|---|---|---|---|---|---|
| H1 | Ground kernel reloads and masks | thumb 22 -> 15 instr/px; host +10.9% | in place -4.2 to -4.8 ms (-13 to -15%); 666 path +0.4 to +0.7 ms | **Proven** | Kept (fcf427b) |
| H2 | Ground cell set-up, bounds checks | thumb 144 -> 116 per cell; host -8.4% | in place -0.5 to -0.9 ms; at the tip also -0.6 to -0.8 ms of 666 compose | **Proven** | Kept (e62d8f3) |
| H6 | Glyph row blit | host frames -4.5..-11% | in place -1.3 to -3.4 ms; keyed render -1.0 to -3.5 ms | **Proven** | Kept (fcd437f) |
| H5 | `blend565` unsigned | host frames -2.3..-6.3% | in place -0.5 to -1.8 ms; keyed render -0.5 to -1.2 ms | **Proven** | Kept (068741c) |
| H9 | 666 bare-field run kernel | thumb 42 -> 33; host -1.6..-3.8% | 666 compose -2.8 to -3.3 ms (-8 to -9%); in place no change | **Proven** | Kept (14ea965) |
| H3 | Lift run kernel | thumb 54 -> 49; host +2.6% | not built | Refuted (host) | Reverted |
| H6b | Glyph byte-pair skip | host frames +0.4..+2.2% | not built | Refuted (host) | Reverted |
| H8 | `codegen-units = 1` + fat LTO | - | +0.3 to +1.5 ms on every path | **Refuted** | Not committed |
| seed H4 | Skip the key test on solid rows | folded into H9 | - | - | - |
| seed H7 | Damage narrowing | not tried | every transition repaints 240 rows | Needs design | `pico-link-pafr` |
| seed H9 | DSP extension | analysis only | - | Not feasible pixel-identically | Closed |
| seed H10 | Code placement | `isko.26` A/B: no gain | - | Already refuted | Closed |
| seed H11 | Compose/blit pipeline | not tried | blit already overlaps compose; compose-bound | Architecture | `pico-link-pafr` |
| seed H12 | Encoder factor | not tried | no antenna on this board | Out of scope | - |

Eight hypotheses tried of the twelve allowed; five proven on the device, three
refuted. H3 and H6b were refuted on host timing alone, and H1 shows host timing
can have the wrong sign for a per-pixel kernel: they are not proven useless on
the device, only not pursued.

## 7. Recommendation

**Merge `bd-pico-link-ey4q` as it stands** (H1, H2, H6, H5, H9, the host
harness and this ledger). Every commit is pixel-identical (`cargo test
--workspace`: 1385 passed, 0 failed) and each has a device gain above the noise
floor. Full repaint on the device, tip against 84e216a:

- in place (Pimoroni path, measured at 320x240): 31-36 ms -> 23-27 ms, -23 to
  -30%;
- custom board: render 16.5-26 -> 15-22 ms, blit-time compose 34-37 -> 32-35 ms,
  whole frame 54-63 -> 50-57 ms, -7 to -13%.

Not measured: the Pimoroni board itself (its 240x240 figure is scaled), and
anything under LDAC streaming (no antenna here).

**The kernel loop stops here.** What is left is not in the per-pixel
instruction counts of the paint kernels; for `pico-link-pafr`, in order of the
time each owns on the custom board:

1. **Single-pass `rows666`** (31.7-35.2 ms a frame, 62-69 cycles a pixel, the
   largest block on the board). Every pixel is expanded and the key pixels are
   then resolved over it; composing ground pixels directly would drop the
   expand for most of the frame. The target is the wire: below 24.6 ms the blit
   stops being compose-bound.
2. **Damage narrowing.** Every screen change measured here repaints and
   composes all 240 rows (50-57 ms); a transition that keeps the title bar or
   the ground pays for pixels that do not change.
3. **Compose/blit pipelining.** Inside the blit the DMA already overlaps the
   compose (blit = compose + 1.1 ms). What is serial is the render before it:
   15-22 ms in which the panel receives nothing. Rendering band N+1 while band
   N composes and sends is the remaining overlap.
4. **Clear-and-lift** (follows H3): a lifted pixel still computes the ground
   twice, ~22 of 76 instructions; Home's card is ~24k pixels.
5. **Lost console lines** are an instrument limit to keep in mind for any later
   device timing: group by sequence number, never by line count.
