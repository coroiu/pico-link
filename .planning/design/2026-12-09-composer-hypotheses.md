# Composer optimisation: hypothesis ledger

Bead `pico-link-ey4q`, 2026-12-09. Method: one change per experiment, baseline
and variant measured the same way, pixel-identical unless stated, keep only
measured repeatable gains. Status of every hypothesis is in the verdict table at
the end; the sections give the experiment and the numbers.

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
  Kept as a device candidate (commit fcf427b); the device decides. Pixel
  identical.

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
  the call). Kept. Pixel identical.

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
- **Verdict.** Proven. Kept (fcd437f). Pixel identical.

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
- **Verdict.** Proven. Kept (068741c). Pixel identical.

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
  Kept as a device candidate (14ea965). Pixel identical.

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

## 4. Phase 2: what the device has to decide

1. H1 (host says slower, count says 32% fewer instructions in the loop).
2. The cumulative full-frame time against the 25 ms threshold.
3. H9 on the 666 path (`pico_link_hw`'s own path).
4. Not yet tried, device-only: H8 compile flags (`codegen-units = 1`, LTO,
   `-C target-cpu=cortex-m33`: an A/B of two builds); H10 code placement (the
   SRAM A/B of `isko.26` already said no); H11 composing band N+1 while DMA
   sends band N; H12 the encoder factor (needs a radio; this board has no
   antenna).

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

## 5. Verdict table (interim: phase 1 only)

| # | Hypothesis | Evidence | Verdict | State |
|---|---|---|---|---|
| H1 | Ground kernel reloads and masks | thumb 22 -> 15 instr/px; host +10.9% | Proven on count, host contradicts | Kept, device decides |
| H2 | Ground cell set-up, bounds checks | thumb 144 -> 116 per cell; host -8.4% | Proven | Kept |
| H6 | Glyph row blit | thumb opaque ~145 -> ~23; host frames -4.5..-11% | Proven | Kept |
| H5 | `blend565` unsigned | thumb blended ~121 -> ~90; host frames -2.3..-6.3% | Proven | Kept |
| H3 | Lift run kernel | thumb 54 -> 49; host +2.6% | Refuted | Reverted |
| H6b | Glyph byte-pair skip | host frames +0.4..+2.2% | Refuted | Reverted |
| H9 | 666 bare-field run kernel | thumb 42 -> 33; host -1.6..-3.8% | Proven on count, marginal on host | Kept, device decides |
| seed H4 | Skip the key test on solid rows | none on 565 (in place has no keys); folded into H9 for 666 | - | - |
| seed H7 | Damage narrowing | not tried | Needs design | `pico-link-pafr` |
| seed H8 | Compile flags | not tried | Device A/B | Phase 2 |
| seed H9 | DSP extension | analysis only | Not feasible pixel-identically | Closed |
| seed H10 | Code placement | `isko.26` A/B: no gain | Already refuted | Closed |
| seed H11 | Compose/blit pipeline | not tried | Architecture | `pico-link-pafr` |
| seed H12 | Encoder factor | not tried | Out of scope here | - |

Seven tried of the twelve the stopping rule allows; no run of three without
gain; the 25 ms threshold is not yet measurable. Phase 1 stops here for the
board.
