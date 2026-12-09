# Compose speed on the custom board: single-pass rows666 and damage narrowing

Ada, 2026-12-10. Beads `pico-link-mbmm` (single-pass compose) and
`pico-link-lnj3` (damage narrowing), designed together. Desk design: no code, no
build, no hardware round. Builds on `2026-12-09-composer-hypotheses.md` (ey4q
ledger), `2026-12-09-core-placement.md` (pafr), `2026-12-08-field-speed.md`,
`2026-12-08-field-impl.md` section 5.1, `2026-09-07-composite-damage-and-paint-plan.md`.

Every figure is tagged **measured** (with source), **counted** (thumb
disassembly in the ey4q ledger), **read** (from source, file:line) or **est.**
(my arithmetic). Do not design against an est. without running the step that
replaces it.

## 0. Answers in eight lines

1. Today every pixel of a composed row is written twice and tested once:
   `expand666` over the whole row, then `resolve_run666` over the whole row
   again. A bare-field pixel costs about 55 instructions and 6 byte stores.
2. Single pass removes the expand for ground pixels and the key test for cells
   that are all ground. Est. 62-69 -> 32-40 cycles/px, compose 31.7-35.2 ->
   17-21 ms per full frame. That is below the 24.6 ms wire time.
3. **The wire is then the floor.** A full frame cannot go below render + 25.7 ms
   (41-48 ms, 21-24.5 fps) however fast compose gets. mbmm is worth 7-10 ms per
   full frame idle; it is worth more under LDAC, where compose is slowed and the
   wire is not.
4. A lift pixel costs about twice a bare one at compose (inferred from scene
   deltas, not counted). Hoisting the lift terms is the smallest step and goes
   first.
5. **lnj3's premise is half wrong.** Narrowing already reaches the device: the
   ey4q captures hold 68-row focus moves and 24-row status-bar frames. The
   240-row frames are screen changes, wake and backdrop changes, which
   legitimately change the frame.
6. Narrowing screen changes is **not worth doing**: 10-25% of one frame per
   button press, for a cross-screen key diff, the exact class of bug this
   project has already paid for.
7. What the captures do show: a 68-row focus move still costs 10.7-11.5 ms of
   render, against 15 ms for all 240 rows. Narrow frames are not proportionally
   cheap, and nobody knows why. That is lnj3's real work.
8. The in-place 565 path on the same board already measures 41-45 ms full
   frame and 17.5 ms focus move. It is the measured fallback if mbmm
   under-delivers (decision D1).

## 1. mbmm: where the 62-69 cycles/px go

### 1.1 The call path (read)

- C: `st7789_blit_rows666` (`firmware/src/st7789.c:396`) composes 8-row strips
  (`ST7789_STRIP666_ROWS`, two static SRAM strips of 7,680 B) through
  `ui_fill_rows666` (`firmware/src/main.c:116`) while DMA sends the previous
  strip. 30 calls per full frame.
- FFI: `pl_ui_compose_rows666` (`ui-ffi/src/lib.rs:1235`) ->
  `App::compose_rows666` (`core/src/app/backdrop_state.rs:192`) ->
  `rows666` (`core/src/render/art_layer.rs:504`).
- With a field ground every navigator frame is composed over the whole panel:
  `composed_rows` returns `(0, height)` (`backdrop_state.rs:180`).

### 1.2 Passes over each pixel of a navigator row (art `None`)

| Pass | Where | What it does per pixel | Instr/px |
|---|---|---|---|
| 1 | `art_layer.rs:516-518`, `expand666` | load the 565 value, split, widen two channels, 3 byte stores. **Every pixel, including the ones pass 2 overwrites.** | ~15 est. (read) |
| 2 | `art_layer.rs:521` -> `backdrop.rs:359` `resolve666` -> `resolve_run666` (`backdrop.rs:235`) | load the pixel again, test `KEY_FIELD`; if so 3 adds, 3 shifts, 3 masks, 3 byte stores; step 3 accumulators | bare field **33 counted** (H9); UI pixel ~14 est.; lift see 1.3 |
| 2a | `ArtField::for_cells` (`art_field.rs:355`) plus entering and leaving the kernel | per 16 px cell | 116 per cell = **7.25/px counted** (H2) |
| 3 | `art_layer.rs:525-529` | lift scan inside the art rect: empty slice without art | ~0 |

- Bare-field pixel: 15 + 33 + 7.25 = **~55 instructions, 6 byte stores, 2 loads
  of the same halfword.**
- UI pixel (text, icons): 15 + 14 + 7.25 = ~36 est.
- Check against the device: Home (mostly bare ground) composes in 31.65 ms
  (measured, ledger 5.3) = 61.8 cycles/px over ~55 instructions = 1.12
  cycles/instruction. The ledger's ground-fill calibration is 1.31. Estimates
  below use the range 1.12-1.31.

### 1.3 Lift pixels (inferred, must be counted)

- Menu, Settings and Headphones compose 2.2-3.5 ms slower than Home (measured:
  34.6 / 33.9 / 35.1 against 31.65). Their difference from Home is one selected
  row of lift keys (~7-9k px) plus text. Text pixels are cheaper than ground
  (36 against 55), so the surplus is the lift: **about +60 cycles per lifted
  pixel, est.**
- The 68-row focus frame agrees: 11.9 ms measured against 9.0 ms for 68 bare
  rows.
- Cause to confirm by disassembly: `keyed` (`backdrop.rs:171`) calls
  `Lift::over11` (`:147`), which calls `Lift::terms` (`:136`) **per pixel**:
  a key-to-lift match chain, `(permille << 16) / 1000`, and three
  multiply-adds to build constants that are the same for every pixel of the run.
- Home with a link has a ~24k px lifted card. The device Home in the ledger had
  no link, so the worst real scene has **not been measured**.

### 1.4 Why the blit is compose-bound

Wire: 230,400 bytes at 75 MHz SPI = 24.6 ms (measured constant). Compose
31.7-35.2 ms. The DMA overlaps the compose, so blit = compose + 1.1 ms
(measured). Below 24.6 ms compose the blit becomes wire-bound and further
compose gains buy nothing for an idle full frame.

## 2. mbmm: the single-pass structure

### 2.1 Scope and seam

- All changes are inside `core/src/render/backdrop.rs` and
  `core/src/render/art_layer.rs`. `pl_ui_compose_rows666`, `PlRenderOut`,
  `st7789.c` and the strip size do not change. No seam moves.
- Single pass applies to the columns the ground owns: `0..a` and `b..width`
  (the whole row on navigator frames). **Columns inside the art rect keep
  today's expand-then-overwrite path.** That confines the change to navigator
  frames and the Split view's margins, and leaves Cover untouched.
- `ArtLayer::compose_rows666` without a ground (`art_layer.rs:449`) and
  `GroundRef::Flat` keep today's code.

### 2.2 Structure

Per row, per field cell (16 px, from `for_cells`, unchanged), each pixel is
written exactly once by one of two kernels:

1. **Bare-cell kernel.** Chosen when every pixel of the cell is `KEY_FIELD`
   (one compare pass over 16 halfwords, or 8 word compares against
   `0xF81F_F81F` where the cell is word-aligned). Body: threshold load, then
   per channel add, shift, mask, byte store; three accumulator adds. No load of
   the framebuffer, no branch in the body. Built like `fill_run`: not inlined,
   thresholds walked from `THRESHOLDS_RUN`.
2. **Mixed-cell kernel.** Per pixel: `KEY_FIELD` -> pack from the accumulators;
   not a key -> `expand666`; a lift key -> lifted pack with the lift's terms
   taken from a table built at compile time (4 entries). Accumulators step in
   every case.

Rejected shapes:

- **Run splitting by class** (ground run / UI run / lift run, a call each).
  Text alternates classes every 1-3 px; 17 instructions per kernel call
  (counted, H2) plus three multiplies to advance the accumulators would cost
  more than the test it removes.
- **A cached 666 ground image.** 230 KB. Does not fit SRAM; PSRAM is the
  uncached alias only and shares the QMI port with XIP, so each read would
  compete with code fetch.
- **Unroll by four with word stores** (12 bytes as 3 words). H1 measured that
  unrolling spills on thumbv8m (97 instructions per 4 px with 20 stack
  accesses). Kept only as a last optional step.
- **SIMD-style DSP extension.** Closed in the ledger (seed H9).

### 2.3 Expected cost

| Pixel class | Now, instr | After M2 (mixed only) | After M3 (bare cells) |
|---|---|---|---|
| Bare field | ~55 | ~40 (33 + 7.25) | ~27-29 (18 body + 1.5-3 classify + 7.25) |
| UI | ~36 | ~29 | ~31 (classify, then mixed) |
| Lift | ~55 + lift (~+50) | ~40 + 12 after M1 | same |

- Full frame, bare-dominated, est.: now 62-69 cycles/px -> M2 45-52 (23-27 ms)
  -> M3 **32-40 cycles/px (16.5-20.5 ms)**.
- Reasoning for M2: the expand pre-pass goes (15 instructions and 3 byte stores
  per pixel); H9's device gain was 2.8-3.3 ms for 9 instructions, so 15 should
  give roughly 5-8 ms. I state 8-10 ms as the prediction and 5 ms as the floor.
- Reasoning for M3: the 565 `fill_run` loop is 15 instructions counted with the
  same shape; 666 has one more shift-mask-store triple. No per-pixel branch
  matters on a core without dynamic branch prediction.
- Honest uncertainty: +-3 ms. H1 showed host timing can have the wrong sign,
  so only the device decides.

### 2.4 What must stay pixel-identical, and the proof

Identical means: for every framebuffer, backdrop, art layer, `y0` and `rows`,
the bytes written to `out` are the same as today's, including the two zero low
bits of each byte.

Invariants the new kernels must keep:

- Dither phase is absolute: `at % DITHER_SIDE` and `y % DITHER_SIDE`. A partial
  compose of rows 13..19 equals those rows of a full compose.
- The last cell takes whatever lies beyond it (`art_field.rs:379`).
- `KEY_FIELD` inside the art rect is art; a lift key inside it is the ground's.
- A non-key value that looks close to a key (`0xF8BF`, `0xF81E`) is UI.
- UI pixels widen by bit replication exactly as `expand666`.
- No saturation is needed and none may be added (`no_field_value_needs_clamping`).

Proof, the differential approach of the ey4q review:

1. **Oracle.** Today's `rows666` stays in the tree as a `#[cfg(test)]`
   reference for the duration of the work.
2. **Scene sweep.** Every scene in `core/tests/support/field_scenes.rs`
   `SCENES`, at 320x240 and 240x240: compose with oracle and candidate as (a)
   one full call, (b) 8-row strips as C calls it, (c) single rows, (d) odd
   bands such as `y0 = 13, rows = 6`. Byte equality.
3. **Adversarial sweep.** Fixed-seed random framebuffers mixing all five keys,
   near-key values and arbitrary UI values, in runs of length 1 to 40, with and
   without a framed art rect at columns that are not multiples of 16, on flat
   and field grounds. Byte equality.
4. **Goldens.** One FNV hash per scene and mode, committed. When the last step
   is kept, the oracle is deleted and the hashes remain.
5. `cargo test --workspace`, with the invocation and the count named.

A step that fails any of these is not measured on the device.

### 2.5 Cortex-M33 and RP2350 specifics

- **Code placement.** The kernels run from flash through the 16 KB XIP cache
  shared by both cores. `isko.26` put the paint kernels in SRAM: no gain before
  streaming, 0-9% under LDAC, not shipped. Do the same here: flash by default,
  one optional A/B under LDAC at the very end. The libldac-and-DSP-in-SRAM rule
  exists for core 1's real-time loop and does not transfer.
- **Data placement.** `THRESHOLDS_RUN` is `.rodata` in flash (192 B per dither
  row in use: stays cached). Field nodes, the framebuffer and the strips are
  SRAM. **Nothing on this path may move to PSRAM.**
- **SRAM bank contention.** The DMA reads one strip at one byte per 16 CPU
  cycles: negligible. Core 1's encoder also lives in SRAM under LDAC; how much
  it slows compose is **unmeasured** and cannot be measured on the sacrificial
  board (no antenna). pafr's 1.61x footprint was taken with libldac in flash and
  does not apply.
- **Registers.** thumbv8m spills as soon as a loop holds more than about nine
  live values. Each kernel is checked by disassembly: acceptance is zero stack
  accesses in the bare-cell loop, and the count is recorded.
- **Stores.** Three byte stores per pixel remain. They are the reason an
  unrolled word-store variant exists as an optional step.
- **Compile flags.** `codegen-units = 1` plus fat LTO measured slower on every
  path (H8). Do not revisit.

### 2.6 Micro-steps, each measurable alone on the sacrificial board

| Step | Change | Prediction | Keep if |
|---|---|---|---|
| M0 | Instrument and proof: section 5 protocol available on `main` behind `PL_DEBUG_REMOTE`; oracle, sweeps and goldens; thumb instruction counts for expand, bare, UI and lift pixels of today's code | reproduces ledger tip (31.65 / 34.6 / 33.9 / 35.1 ms) within 0.3 ms; replaces the est. figures in 1.2-1.3 | A/A noise <= 0.2 ms |
| M1 | Lift terms from a compile-time table (also hoisted out of `keyed`) | menu, Settings, Headphones -1.5 to -3 ms; Home 0 | >= -1.0 ms on the list scenes |
| M2 | Mixed-cell kernel: drop the expand pre-pass for ground-owned columns | -8 to -10 ms on every scene | >= -5 ms on all four |
| M3 | Bare-cell kernel | further -4 to -6 ms on Home, less on text-heavy scenes | >= -2 ms on Home |
| M4 | Optional: word stores, or SRAM placement under LDAC | unknown, low prior | only if M3 leaves compose above 20 ms |

**Stopping rule.** Stop when compose is at or below 20 ms on all four scenes,
or when a step gains less than 0.5 ms. At most four device rounds for M1-M3,
each within the 10-minute cap. A refuted step is reverted and recorded in the
ledger, not tuned.

**Not worth doing now:** single pass inside the art rect (Cover and Split
tiles). Those frames repaint whole only on a track change; the 1 Hz progress
band is narrow. Revisit only if a measured idle-view frame is a complaint.

## 3. lnj3: damage narrowing

### 3.1 What the device already does (measured, ey4q captures)

`tools/compose-bench/device/captures/666-H9-1.log` on branch
`bd-pico-link-ey4q-measure`, real frames (not forced):

| Frame | Rows | Render ms | Compose ms | Blit ms |
|---|---|---|---|---|
| Home -> menu (`NAV Y`) | 240 | 14.97 | 34.68 | 35.81 |
| Focus move in the menu (`NAV DOWN`), twice | **68** | 11.54, 10.66 | 11.91, 11.95 | 12.77, 12.80 |
| menu -> Settings | 240 | 22.39 | 33.87 | 34.99 |
| back to menu, back to Home | 240 | 14.89, 17.63 | 34.67, 31.87 | 35.79, 32.99 |
| Home -> Headphones | 240 | 14.83 | 35.18 | 36.30 |
| Status-bar change on Home | **24** | 3.06-3.23 | 3.35 | 4.40 |
| Nothing changed | 0 | 0.78 | - | - |

So the consumer does narrow for in-screen changes. The ledger's "every
transition repaints 240 rows" is true of the screen changes it listed, and only
of those.

### 3.2 Why each 240-row frame is 240 rows (read)

| Trigger | Where | Necessary? |
|---|---|---|
| Screen push, pop, pop-to, root replace | `core/src/render/navigator.rs:142`, `:152`, `:247`, `:270` set `force_full_damage` | Yes in substance: a different screen. The `paint_cache` is per screen (`screen.rs:75`), so there is nothing valid to diff against. |
| First frame, resize | `navigator.rs:408` | Yes |
| Home face toggle (status <-> menu) | `home.rs:761-763` change the plan identity; `paint_key.rs:270-273` then damages the whole widget area (216 rows); bar and rail changes make it 240 | Mostly: every content row changes |
| Widget count changed | `screen.rs:505` | Yes (rare) |
| Wake | `App::handle_wake_input` -> `mark_dirty` (`app/mod.rs:1305`, `:1415`), reached from `pl_ui_input` when `IdlePolicy::on_input` reports any non-Active tier (`core/src/run.rs:490`) | Yes from blank. **Not from a dimmed panel that still shows the frame** (to verify against the tier list). |
| Backdrop changed (track change with art, accent) | `app/backdrop_state.rs:148`; also `:101`, `app/mod.rs:1510` | Yes: every ground pixel changes |
| Leaving the idle view | `app/mod.rs:1468` | Yes |

Two amplifiers that are not triggers but widen damage:

- **Bands are full width.** `screen.rs:499-503` widens every changed region to
  320 px. The rail is a 34 px column, four slots of 60 rows. One changed rail
  label repaints and composes 60 x 320 px for a 34 x 60 slot; all four labels
  changing is 240 rows by itself.
- **The rail is redrawn on every band.** `screen.rs:539`: `needs(chrome.rail)`
  is true for any band because the rail spans all rows.

### 3.3 What could be narrowed, and whether it should be

| Candidate | Expected damage after | Saving | Verdict |
|---|---|---|---|
| Screen change: diff the new screen's plan against the old screen's frame | bar 24 rows if title/crumb change + content rows that differ; only rows bare on both frames and an unchanged bar are saved | 0-25% of one 50 ms frame, once per press | **Do not do.** Needs a cross-screen region diff; positional keys compared across screens is the "key folds something not drawn" bug in a new form. |
| Home face toggle | keeps the bar: 216 rows | 10% | **Do not do**, same reason |
| Wake from dim | 0 rows (or only what changed) | one 50 ms frame at the first touch after dimming | Do, if the tier check confirms it. Small. |
| List viewport scroll | list area, ~180-216 rows | none: the rows really change | Not narrowable. mbmm and render speed are the remedy. |
| Rail label change | 34 px column, or nothing extra | up to 60-240 rows on frames where only a label changed | **Unknown frequency.** Census first (N1). |
| Narrow-frame render cost | same rows, less time | 68 rows render in 10.7-11.5 ms; proportional would be ~4-5 ms | **The main item.** Cause unknown; measure per region before designing (N1, N2). |

Quick path against sustainable path, for the screen-change case: the quick
path is a navigator-level "frame plan" diff (about one bead, saves <= 12 ms on a
once-per-press frame, and makes every future widget's key correct across
screens it has never been compared with). The sustainable path is to leave
screen changes whole and make whole frames cheaper (mbmm). I recommend the
second without reservation.

### 3.4 Damage-key rules to follow

1. A key folds everything its region draws and nothing it does not. No clock,
   no value that is not on screen. An undrawn fold silently restores full
   repaints while every test passes.
2. Regions cover the widget's area; a face or layout discriminant goes in the
   plan identity (`PaintPlan::with_identity`).
3. Keys are compared only with the same screen's previous painted frame.
4. Cross-frame memory lives in `Screen::paint_cache` or `App`, never in a
   widget field, unless a two-frame test through `App` proves it survives.
5. Anti-aliased paint is not idempotent (`paint.rs:6-7`): whatever is repainted
   is cleared first, in the same frame, over exactly the same pixels.
6. Dither and field are pure functions of (x, y, value): a partial repaint must
   equal the full one bit for bit, on 565 and on composed 666 output.
7. Thresholds and acceptance numbers come from a measured resting state (60 s
   of Home while streaming), not from a guess.
8. A bucket with zero frames is "did not run", not a pass.

### 3.5 The test that proves the consumer narrows

Three levels; the first two are host tests, the third is the device.

1. **FFI-level rows table** (the boundary C actually consumes). Drive the real
   app through `pl_ui_input` and `pl_ui_render_ex` at 320x240 with
   `PL_PANEL_CAP_ART666`, on real screens, and assert the summed height of
   `PlRenderOut.rects` per scripted step: menu focus move <= 68, list focus
   move <= 2 x pitch, volume change <= bar height, a second render with no
   input = 0, wake from dim = 0 (after N3). Not `Screen`-level, not
   widget-level: those passed while Home never narrowed.
2. **Incremental equals forced.** After each scripted step, the framebuffer and
   the composed 666 rows must equal those of a second app brought to the same
   state and force-repainted. `core/src/app/invariants.rs` already does this
   shape (`:412`, `:451`, `:559`); extend its script to the steps in the table.
   This catches under-reported damage, which the rows table cannot.
3. **Device census.** The same script over the debug console, reading the
   `rb:` line's `rows` per frame. Assert the same bounds and that each bucket
   holds at least one frame.

## 4. Frame-time budget

Custom board, 320x240, 666 path. "Idle" is Bluetooth up, no stream (measured,
ledger 5.3). "LDAC" multiplies CPU time by 1.72: that is the Pimoroni's 42%
interrupt share at 75 MHz flash (measured, pafr). **The custom board's own
share has never been measured** (bead `pico-link-s4n8`) and is expected to be
lower, so the LDAC column is an upper bound, not a prediction. Wire time does
not scale.

| Frame | State | Render | Blit | Frame | fps |
|---|---|---|---|---|---|
| Full | now, idle (measured) | 15-22 | 32.8-36.3 | 50-57 | 17.5-20 |
| Full | after mbmm, idle (est.) | 15-22 | 25.7 (wire-bound) | 41-48 | 21-24.5 |
| Full | now, LDAC x1.72 (est.) | 26-38 | 56-62 | 82-99 | 10-12 |
| Full | after mbmm, LDAC x1.72 (est.) | 26-38 | 30-37 | 56-75 | 13-18 |
| Focus move, 68 rows | now, idle (measured) | 10.7-11.5 | 12.8 | 23.5-24.3 | 41-43 |
| Focus move | after mbmm, idle (est.) | 10.7-11.5 | 8.1 (wire-bound) | ~19 | ~52 |
| Focus move | after mbmm + proportional render (target, not est.) | 4-5 | 8.1 | ~13 | ~75 |
| Focus move | now, LDAC x1.72 (est.) | 18-20 | 21 | ~40 | ~25 |
| Focus move | after mbmm, LDAC x1.72 (est.) | 18-20 | 10-12 | ~30 | ~33 |
| Status bar, 24 rows | now, idle (measured) | 3.1 | 4.4 | 7.5 | not the limit |

For comparison, the in-place 565 path on the same board (measured, ledger 5.2
and the `565-H9-1` capture): full frame 23.0-26.7 + 18.0 = 41-45 ms; focus move
12.0-12.5 + 5.2 = 17.5 ms.

What bounds the result:

- **Full frames are wire-bound after mbmm.** 24.6 ms for 18-bit, 18.0 ms for
  16-bit. SPI already runs at 75 MHz. No compose work passes this.
- **Pipelining (`pico-link-naq0`)** would overlap render with the wire. Best
  case is max(24.6, render + compose) = 35-42 ms, a 5 ms gain, for a second
  153.6 KB framebuffer and an asynchronous blit. **Not worth doing**; park it.
- **Clear-and-lift (`pico-link-w8e5`)** is an in-place 565 cost. On the keyed
  path a lift is a key store. It does nothing for this board.

## 5. Device measurement protocol (all beads)

From ledger 5.1, unchanged where it worked:

- Board: sacrificial `pico_link_hw`, 150 MHz, flash 75 MHz, Bluetooth up and
  idle, no stream. One agent holds the board. One tool on the bus.
- Per build: remote BOOTSEL, flash, wait 6 s. Scenes: Home after boot
  (discarded: bimodal), menu, Settings, Headphones, Home again. `RBENCH 15` on
  each: 15 forced full repaints.
- **Group frames by sequence number `n`, never by line count:** the console
  drops whole lines. A scene with fewer than 13 of 15 frames is re-run.
- Use a frame only if it reports 240 damage rows, 240 composed rows and the
  Active tier. Any zero field voids the scene.
- Report median and min..max per scene, for render, compose and blit.
- Baseline is flashed twice in the same session as the variant. A delta under
  0.2 ms is no change.
- Narrowing work adds real (not forced) frames: ten alternating focus moves,
  one volume step, one wake, with `rows` read per frame.
- LDAC figures need the board with an antenna and are a separate bead (B5).

## 6. Bead breakdown

One bead per step, one dispatch per bead. Ruby builds, Tess measures on the
device, code-reviewer before merge.

### mbmm

| Bead | Work | Acceptance |
|---|---|---|
| B0 (M0) | Merge the `rb:` line and `RBENCH` behind `PL_DEBUG_REMOTE` (from scratch branch `bd-pico-link-ey4q-measure`), with a build flag for the forced 565 path. Oracle, scene and adversarial sweeps, goldens. `compose_bench` cases for a lift-heavy and a text-heavy frame. Thumb instruction counts for today's four pixel classes. | Release build byte-identical with the flag off. Two flashes of `main` agree within 0.2 ms and reproduce 31.65 / 34.6 / 33.9 / 35.1 ms compose within 0.3 ms. Counts recorded in the ledger. |
| B1 (M1) | Lift terms table | Sweeps pass. Lift-pixel count before and after recorded. Device: >= -1.0 ms compose on menu, Settings, Headphones; Home within 0.2 ms. Otherwise revert and record. |
| B2 (M2) | Mixed-cell kernel, ground-owned columns only | Sweeps pass. Device: >= -5 ms compose on all four scenes; render unchanged within 0.3 ms. |
| B3 (M3) | Bare-cell kernel. If kept as the last step: delete the oracle, keep goldens, update the ledger and `progress.md`. | Sweeps pass. Zero stack accesses in the bare loop. Device: >= -2 ms on Home. Stopping rule of 2.6 applied and stated. |
| B4 (M4) | Optional | Opened only if B3 ends above 20 ms |
| B5 | Compose and render under LDAC 990 on the antenna board, 15 forced repaints per scene, same protocol. Related to `s4n8`. | Gives the real multiplier for section 4. Needs Andreas to connect that board. |

Dependencies: B0 -> B1 -> B2 -> B3. B5 after B3.

### lnj3 (rescoped, see D3)

| Bead | Work | Acceptance |
|---|---|---|
| N1 | Census on B0's instrument: the section 3.5 script plus 60 s of resting Home; rows histogram; per-region render time inside a narrow frame (bar, each widget, rail) | Every bucket non-empty. Names where the 10.7-11.5 ms of a 68-row render goes, or says it could not. Host rows-table test (3.5 level 1) lands with today's bounds. |
| N2 | Make narrow-frame render proportional. Design by Fern once N1 names the cause (candidate: the unconditional rail redraw, `screen.rs:539`). | Focus-move render <= 6 ms on the device, pixels identical (3.5 level 2). |
| N3 | No forced repaint on wake from a dimmed panel | Host: wake from dim reports 0 rows; wake from blank still 240. Device: one frame each, read from `rb:`. |
| N4 | Column-aware rail damage | Opened only if N1 shows rail-label-only changes in a meaningful share of frames. Touches `Canvas` clip, `ui_blit_band` and the compose call: Fern designs first. |

Dependencies: N1 needs B0. N2 and N3 are independent of mbmm's kernel steps.

## 7. Open decisions for Andreas

**D1. 18-bit ground on navigator screens, or the 565 path as fallback.**
Navigator frames on this board pay the whole compose plus 6.6 ms of wire for an
18-bit ground that nobody has yet seen on a panel. The in-place 565 path
measures 41-45 ms today; mbmm is estimated to bring 666 to 41-48 ms.
- Quick path: switch navigator frames to in-place 565 on this board, keep 666
  for the art views (`backdrop_state.rs:154-166`, one policy function). Cost:
  the ground is dithered 16-bit, as on the Pimoroni; a visual call that cannot
  be made without a panel.
- Sustainable path: mbmm B0-B3, which removes the reason to choose.
- **Recommendation:** run mbmm first. Keep the 565 switch as the fallback if B3
  ends above the wire time, and judge it by eye when a panel is fitted
  (`isko.21`).

**D2. Merge the measurement instrument behind `PL_DEBUG_REMOTE`.** Three beads
have now rebuilt it on scratch branches. **Recommendation: yes**, as B0.

**D3. Rescope lnj3.** Close "narrow the transitions" as not worth doing and
replace it with N1-N3. **Recommendation: yes.**

**D4. Park `pico-link-naq0` (pipelining) and note `w8e5` does not apply to this
board.** **Recommendation: yes.**

**D5. LDAC numbers.** Everything in the LDAC rows of section 4 is an upper
bound from the other board. B5 needs the antenna board on the cable for about
10 minutes. **Recommendation:** after B3, before promising any streaming frame
rate.

## 8. Risks

- The lift cost in 1.3 is inferred from three scene deltas. If the disassembly
  in B0 shows the terms are already folded, M1 is void and the surplus is
  elsewhere; B0 exists to find that out before B1 is built.
- The mixed kernel has a data-dependent branch per pixel; text-heavy rows may
  gain less than bare rows. Settings is the scene that shows it.
- The 2.3 estimates assume 1.12-1.31 cycles per instruction. H1 was predicted
  correctly by count and wrongly by host timing; M2 and M3 follow the count.
- Home with a link (the lifted card) was not in the device scenes. Add it to
  the protocol if the sacrificial board can be given a fake link state;
  otherwise it is first measured in B5.
- A merged instrument must compile out of release builds; B0's acceptance
  checks the image.

## 9. Ledger

### 9.1 B0 baseline (bead `pico-link-737a`, 2026-12-10)

Build: `main` at `b081337b` plus the B0 instrument (`PL_DEBUG_REMOTE=ON`,
Release, `pico_link_hw`). Board: sacrificial `pico_link_hw`, Bluetooth idle, no
stream. Protocol of section 5 via `tools/compose-bench/device/` (`flash.sh`,
`measure.py`, `analyze.py`); captures are in `captures/main-b0-1.log` and
`main-b0-2.log` there. Each scene is 15 forced repaints; a frame counts only at
rows=240, r666=240, tier=0; frames are grouped by scene marker and
de-duplicated by sequence number. Home after boot is run and discarded.
Median [min..max], ms, 666 path:

| Scene | Frames (run 1 / 2) | Render | Compose | Blit |
|---|---|---|---|---|
| menu | 15 / 15 | 14.90 [14.76..15.04] / 14.87 | **34.42 [34.30..34.70]** / 34.37 | 35.52 / 35.48 |
| Settings | 14 / 15 | 22.27 [22.08..22.56] / 22.30 | **33.68 [33.51..34.00]** / 33.66 | 34.80 / 34.77 |
| Headphones | 15 / 15 | 14.61 [14.49..14.83] / 14.74 | **34.99 [34.83..35.26]** / 34.98 | 36.11 / 36.09 |
| Home (no link) | 15 / 15 | 17.74 [17.25..18.08] / 17.55 | **31.37 [31.29..31.50]** / 31.49 | 32.49 / 32.59 |

- A/A: two flashes of the same image agree on compose within 0.12 ms on every
  scene (limit 0.2).
- Against the ey4q tip (31.65 / 34.6 / 33.9 / 35.1): Home -0.28, menu -0.18,
  Settings -0.22, Headphones -0.11 ms. All within 0.3.
- Beat these in B1 to B3. The numbers B2 and B3 are judged against are the
  compose column of run 1 (run 2 differs by <= 0.12).

### 9.2 B0 thumb instruction counts (replaces est. in 1.2 and 1.3)

Counted from the `pico_link_hw` Release disassembly (`PL_DEBUG_REMOTE=OFF`, the
shipping image) of `resolve_run666` (`backdrop.rs:235`) and `rows666`
(`art_layer.rs:504`). `for_cells` is not re-counted: 116 per 16-px cell =
7.25/px from ledger H2, code unchanged.

| Pixel class | expand pre-pass | `resolve_run666` | for_cells | Total | Byte stores | Stack accesses in the resolve loop |
|---|---|---|---|---|---|---|
| Bare field | 11.75 | **31** | 7.25 | **50.0** (est. was 55) | 6 | 3 loads |
| UI (not a key) | 11.75 | **20** | 7.25 | **39.0** (est. 36) | 3 | 3 loads |
| Lift key | 11.75 | **76** | 7.25 | **95.0** (est. ~105) | 6 | about 20 |

- Expand loop is unrolled by 4 by the compiler: 47 instructions per 4 px, 12
  byte stores, one stack access per 4 px.
- Bare path: 7 instructions of key test and load, 24 of body and loop control.
- **Finding for B1 (risk 1 of section 8 is partly true).** The lift terms are
  NOT built per pixel in this build: `Lift::terms` is constant-folded into
  four-entry tables in flash (`movw/movt/ldr` from `0x100c5448..0x100c5478`, no
  division, no multiply to form constants). The 45 extra instructions of a lift
  pixel over a bare one are a table fetch for the key, three multiply-adds per
  pixel (`mla`), and about 20 stack spills and reloads from register pressure
  (the loop holds the run state, the three accumulators and the three steps).
  Hoisting the terms out of the loop as B1 describes would remove only the
  table fetch and key decode; the spills are the larger part. B1's prediction
  (-1.5 to -3 ms on the list scenes) is therefore uncertain and should be
  re-derived (for example: lift cells as their own non-spilling kernel) before
  B1 is built.

### 9.3 B0 proofs

- Oracle: `core/src/render/compose_oracle.rs` (frozen copy of the pre-change
  compose; only `ArtField::for_cells`, the dither table, `expand666`, the
  art-rect path and the `Lift` tints are shared). Scene sweep and goldens:
  `core/tests/compose_oracle.rs`, `core/tests/goldens/compose666.txt` (28
  scenes at 320x240 and 240x240, full call, 8-row strips, single rows, odd
  bands). Adversarial sweep: `adversarial_noise_matches_the_reference` in the
  oracle module (five keys, near-key values, runs 1 to 40, flat and field
  grounds, framed and square art rects at non-multiple-of-16 columns).
- Mutation checks, both caught by both sweeps: `+4` on the bare-field green
  byte in `resolve_run666`; `+1` on the blue lift term in `Lift::over11`.
- Release proof: `pico_link_hw` and Pimoroni Release builds with
  `PL_DEBUG_REMOTE=OFF` on this branch against `b081337b`: `.text`, `.data`,
  `.bss` equal to the byte (1081980 / 0 / 399788 and 1229176 / 0 / 326984);
  symbol tables equal after stripping rustc hash suffixes; none of
  `pl_ui_debug_mark_dirty`, `pl_ui_debug_title`, `pl_debug_rbench_take` nor the
  `rb:` and `RBENCH` strings present. The `.bin` files are NOT byte-identical
  (122 bytes differ in 13 pages): rustc symbol hashes and `Location` line
  numbers in `ui-ffi` moved. With the flag on the images are +16260 and +12892
  bytes of `.text`.
