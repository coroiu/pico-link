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
has no noise, but it is a count, not a time.

Calibration against the one device figure that exists: `isko.26` measured the
ground fill at ~39 cycles/px (15 ms per 240x240, Pimoroni, before streaming). The
baseline disassembly gives 22 instructions per pixel in `fill_run` plus ~137 per
16 px cell of set-up and call overhead in `fill_row565`: 30.6 instr/px. So
**~1.27 cycles per instruction** on this code (flash at 50 MHz then; 75 MHz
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
| Ground fill: per 16 px cell in `fill_row565` + `fill_run` entry/exit | ~137 (8.6/px): 4 bounds checks, both cell edges interpolated from the nodes every cell |
| Ground fill total | ~30.6 |
| Glyph, zero-coverage pixel (`draw_glyph`) | ~24 (bounds-checked nibble fetch, alpha multiply and divide) |
| Glyph, blended pixel, in place | ~145: the 24, clip test (`Rectangle::contains` call per damage rect), index and bounds check, ~80 for the inlined `blend565` (6 constant divides) |

Device, from `field-speed.md` section 5 (Pimoroni, before streaming, flash at
50 MHz): full frame ~32 ms own time; ground fill 15, glyphs 9, plan 3, rail 2.4,
status bar 1.4.

## 2. Hypotheses, ranked by predicted gain

Ranking before any experiment, by the device time each path owns and the share
the disassembly says is avoidable: H1 ground kernel (15 ms path, 7 of 22
instructions avoidable), H2 ground cell set-up (same path, ~100 of 137 per cell
avoidable), H6 glyph blit (9 ms path, most of the per-pixel overhead is clip and
fetch), H5 blend arithmetic (inside H6's path and every translucent fill), then
the lift row, compile flags, and the 666 path.

### H1. Ground fill kernel: register spills and reloads (seed H1, H5)

- **Statement.** `fill_run` reloads two mask constants and two step values from
  the stack every pixel and spends four instructions finding the dither
  threshold. Packing by shifts alone (no masks: a sum never reaches bit 24, see
  `no_field_value_needs_clamping`) and walking a threshold table by pointer
  frees the registers.
- **Prediction.** 22 -> 15 instr/px in the loop; ground fill 30.6 -> ~23.6
  instr/px (-23%); device ground fill 15 -> ~11.5 ms est.
- **Experiment.** `pack13` as `((r+t5)>>19 << 6 | (g+t6)>>18) << 5 | (b+t5)>>19`;
  `THRESHOLDS_RUN`, a const table of the 8 dither rows repeated to 24 entries so
  a run of up to 16 pixels reads its thresholds in order; `fill_run` zips the run
  with the thresholds. One `black_box(())` still stops LLVM unrolling by four
  (unrolled: 97 instructions per 4 px, with 20 stack accesses).
- **Measurement.** Thumb: loop 22 -> **15** instr/px, no stack access in the
  loop; per cell 137 -> 132. Total 30.6 -> **23.3 instr/px (-24%)**.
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
- **Prediction.** Per cell 132 -> ~70 instructions; ground fill 23.3 -> ~19.4
  instr/px.
- **Experiment.** `for_cells` takes the two node rows as slices once, carries
  the right edge to the next cell, and loops over the cells by index. (An
  iterator-chain version measured 115 per cell: its state spills.)
- **Measurement.** Thumb: per cell 132 -> **~102** (85 in the caller's loop plus
  17 entering and leaving `fill_run`); ground fill 23.3 -> **21.4 instr/px**.
  Host against H1: `kernel/clear/inplace` 75.9 -> 69.6 us (**-8.4%**), full
  frames -3.4..-6.0%, `lift216x160` -4.8% (the lift and 666 loops share
  `for_cells`).
- **Verdict.** Proven, smaller than predicted (the cell loop still spills around
  the call). Kept. Pixel identical.

H1 + H2 together: ground fill 30.6 -> 21.4 instr/px (**-30%**); device ground fill
15 -> ~10.5 ms est.
