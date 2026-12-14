# Split view: blurred cover field, level meter, status bar (UX)

Uma, 2026-12-08, bead `pico-link-24wp.26`. Round 2. This replaces round 1, which proposed a
flat tint.

Code read at 4886d60:
- `core/src/render/idle_art.rs`: geometry, `cover_keep`, damage rects.
- `art_layer.rs`: the compositor, `ART_KEY`, `quantise`, the 8x8 `DITHER` table,
  `KeepProfile`.
- `idle_view.rs`.
- `screen.rs`: title-bar elements and their order.
- `chrome.rs`: `TITLE_BAR_HEIGHT` is 16.
- `app/mod.rs`: `idle_level_meter`, `idle_view_content`, `handle_wake_input`,
  `apply_volume_intent`, `idle_art_wanted`.
- `run.rs:887-899`: the wake path.

Builds on:
- `2026-12-07-cover-visualizer-ux.md`: Cover meter A.
- `2026-12-07-art-18bit.md`: blit and compose costs, SRAM strips.
- `2026-12-06-now-playing-ui.md` sections 2.3 (inputs), 2.4 (Split), 3.1 (the Cover
  pillarbox).

Mockups:
- `mockups/2026-12-08-split-meter-240.png`
- `mockups/2026-12-08-split-meter-320x240.png`
- How to read them: 2x nearest-neighbour. Text is placed by its ink top, so the margins in
  the PNGs are the real margins.
- Edge guides (cyan) sit on the last forbidden row and column, so all ink must be strictly
  inside them.
- The generator `mockups/split_meter_mock.py` is the spec for the field pipeline. It also
  prints the contrast figures quoted below.

## 0. Decisions recorded

| # | Decision | By |
|---|---|---|
| 1 | Meter **A**: stereo 32-segment rule directly under the album art | Andreas, 2026-12-08 |
| 2 | Background: **blurred cover field** (this doc solves its cost) | Andreas, 2026-12-08 |
| 3 | With STATUS BAR On, knob and Up/Down **change volume in place**; the view stays | Andreas, 2026-12-08 |

## 1. Spacing and edges

Rules for every element on both faces:
- **>= 8 px** of clear space between any ink and a panel edge. Rows and columns 0..7 are
  empty, and so are the last 8.
- Side margins stay 12.
- **>= 6 px** between text blocks, and **4 px** from the art to the meter.

**Status bar: 24 rows** in the idle views; Home's stays 16. The cap top sits on **row 8**,
so the ink is on rows 8..17 (the Bluetooth glyph spans 8..18).
- There are then 5 rows free inside the bar, and the content starts at row 30.
- Measured on the mock output, the status-bar ink starts at row 8 on both faces, in Split
  and in Cover.
- Home's bar has a SURFACE fill and a hairline to frame it. Over art there is no hard
  edge, so the air does that job.
- Round 1 drew the bar ink from about row 5, which is the user's "jammed against the
  ceiling".

**Today's code already breaks the bottom rule on the 240 face.** The times are drawn at
`bar_y + 6 = 228`, so their ink ends at about row 236, ~4 px from the edge.
- Fix: on 240 the progress row goes inline, `> 1:23 =====------ -2:52`. That is 10 px tall
  instead of 21, and the bar stays ~150 px wide.
- The 320 face keeps two progress rows.

Layout (y values are ink tops; margins are measured on the mock output, not estimated):

| Face | Bar | Meter | Art | Meter rows | Title / artist | Progress | Top / bottom clear rows |
|---|---|---|---|---|---|---|---|
| 240 | Off | Off | 160 @ 40,12 | none | 180 / 199 | inline, row 220 | 12 / 11 |
| 240 | Off | On | **148** @ 46,12 | 164..170 | 178 / 197 | inline, 218 | 12 / 13 |
| 240 | On | Off | **144** @ 48,30 | none | 182 / 201 | inline, 222 | 8 / 9 |
| 240 | On | On | **132** @ 54,30 | 166..172 | 180 / 199 | inline, 220 | 8 / 11 |
| 320 | Off | Off | 160 @ 12,12 | none | column x188, from y12 | bar 200, times 206 | 12 / 27 |
| 320 | Off | On | 160 @ 12,12 | 176..182 | same | bar 200, times 206 | 12 / 27 |
| 320 | On | Off | 160 @ 12,30 | none | from y30 | bar 206, times 212 | 8 / 21 |
| 320 | On | On | 160 @ 12,30 | 194..200 | from y30 | bar 214, times 220 | 8 / 13 |

Left and right clear columns are 12 everywhere.

- On the 240 face the art shrinks: 160 with nothing on, 148 with the meter, 144 with the
  bar, 132 with both. This is the only way to keep the margins.
- The helper sends the exact size requested: `ArtWanted` already takes any w and h. The art
  stays sharp, and toggling a setting refetches it once.
- Ruby to confirm that the helper honours any square size.
- Meter segments are uneven (4-5 px) on sizes that are not multiples of 32. That is
  invisible in the mocks.
- Cover does not move when the bar is turned on. Its band ink ends at row 227, leaving 12
  clear rows.

## 2. The blurred field

### 2.1 How Cover blends today, and whether that method applies

**How Cover works today:**
- **Cover on 320:** the *helper* composes a pillarbox. The square art sits in the centre,
  and the two 40 px sides are a blurred, half-darkened stretch of the same cover. The device
  receives one opaque 320x240 image and does no blur at all (now-playing 3.1, D5).
- **Cover on 240:** the square art fills the panel, so there is nothing to fill.
- **The device's own part:** it darkens per row only. The band keeps 1/8, its soft edge 1/2
  and 1/4, and paused keeps 1/2. This happens at source precision, followed by an ordered
  dither (`cover_keep`, `compose_rows666`).

**The same method does not fit Split.** A helper-composed full-panel Split image would:
- Bake the device's layout into the helper. The tile moves with STATUS BAR and LEVEL METER,
  so every toggle would need a new image.
- Take ~4 s to transfer (230 KB), against ~1-2 s for 160x160.
- Make text contrast impossible to guarantee on 320, because `KeepProfile` is **per row**
  and the text column shares its rows with the tile.

**So the field is generated on the device, from the tile it already has.**

The reverse is a later option: Cover on 320 could request 240x240 and let the device fill
the sides. That saves 57 KB of transfer and PSRAM. It is not needed for this bead.

### 2.2 Pipeline

The spec is `field_nodes`, `upsample`, `scrim_mask` and `dither` in the generator.

**Once per art generation:**
1. Take block means of the tile: 10x10 blocks of 16x16 px. This does most of the blurring.
2. Run two `[1,2,1]` tent passes over that 10x10 grid, clamping at the edges.
3. Build a node grid with one node every 16 px that *cover-fills* the panel:
   - 320: scale 2, rows cropped centrally, 21x16 nodes.
   - 240: scale 1.5, 16x16 nodes.
   - Each node is a bilinear sample of the 10x10 grid.
4. Cap the brightness: scale every node by `(L_level / L_max_node)^(1/2.2)`.
5. Compute one scrim factor per box: `k = (0.032 / L_max of the nodes in the box and its
   ramp)^(1/2.2)`, capped at 1.

**Per pixel, inside compose, and only for the rows being blitted:**
- Bilinear interpolation from the 4 surrounding nodes. The vertical part is done once per
  row, then 3 adds per pixel.
- Multiply by the scrim factor: `k` inside a box, ramping linearly back to 1 over 8 px.
- Quantise with the existing `quantise` and `DITHER`: 6 bits per channel on an 18-bit
  panel, 5/6/5 on the 565 path.

Properties:
- Each output pixel is a pure function of (x, y). A partial repaint is therefore
  bit-identical to a full frame, which is the compositor's existing invariant.
- Bilinear interpolation never exceeds its four nodes. The node maxima are exact bounds, so
  the contrast guarantee holds for every pixel.

**Scrim boxes:**
- Each text block gets one, padded by 6 px: the title and artist block, the progress row,
  the meter row, and the status bar.
- On 320 these are regions, not whole rows. That is why the field has to be procedural.

### 2.3 Three brightness levels and contrast

Text always sits on L <= 0.032 after its local scrim, plus at most ~0.004 from the dither.
The figures below are the worst pixel under any text, measured on the mock output across
32 tiles, both faces and three covers.

| Level | Field max L (grey equivalent) | Under text | TS | TP | TS with no scrim |
|---|---|---|---|---|---|
| Low | 0.035 (~53/255) | <= 0.036 | **>= 4.8:1** | >= 11.0:1 | 4.9:1 (no scrim needed) |
| **Mid (recommended)** | 0.08 (~80/255) | <= 0.036 | **>= 4.8:1** | >= 11.0:1 | 3.2:1 (fails) |
| High | 0.18 (~118/255) | <= 0.036 | **>= 4.8:1** | >= 11.0:1 | 2.0:1 (fails) |

- On dark covers the scrim barely acts: TS reaches 6.6-7.7:1 at 240.
- On a background of L <= 0.036, WARN, ERR and BRAND_BRIGHT reach 6.9, 4.0 and 4.3:1.
- Unlit meter segments and the progress track no longer use DIVIDER. They use the scrim's
  mean colour plus 22% toward TEXT_SECONDARY (~1.5:1).
- **Mid** is the recommendation. It answers "a bit dark", and the scrim card stays subtle.
  High makes the card obvious on light covers.
- No setting in v1. A later setting would be a three-value row that changes only `L_level`.

States:
- No art, loading, or declined: BACKGROUND, as today. On a track change the field goes with
  the tile.
- Paused: the field is unchanged, the text dims, and the meter is absent.
- The Text layout is untouched.

### 2.4 Cost

**Basis:**
- SPI per row at 75 MHz: 666 takes 102 us at 320 and 77 us at 240. 565 takes 68 / 51 us.
- Field generation is ~15 cycles per pixel: ~32 us per row at 320, ~24 us at 240.
- Field rows read **no PSRAM**. Only the tile rows do.

| Repaint | 320 | 240 | When |
|---|---|---|---|
| Meter tick, 7 rows (field recomputed under it, meter drawn) | **~1.0 ms** | **~0.75 ms** | up to 20 Hz; 1.5-2% of core 0 |
| Progress, 19 rows / 10 rows inline | ~2.7 ms | ~1.0 ms | 1 Hz |
| Status bar, 24 rows | ~3.4 ms | ~2.4 ms | on change |
| Full frame (field plus PSRAM compose for the tile rows) | ~38 ms | ~30 ms | art arrival, track change, toggle |

- Redrawing under the meter is just recomputing the field for those rows. There is no
  cache.
- Rejected: precomputing those rows in SRAM. It would take ~50 KB to save ~30 us per row.
- The full frame is in the same range as Cover's today (25-35 ms). Today's Split full frame
  is ~22 ms.

**Memory:**
- SRAM: the nodes are 21x16x3 u16 = 2,016 B at 320 and 1,536 B at 240. The block means
  (600 B) are transient. The scrim list is under 100 B.
- Total: **under 2.7 KB of SRAM and zero PSRAM**.

**Building it without stalling audio:**
- The build reads the tile from PSRAM: 51 KB for RGB565, 77 KB for RGB888. At 13-24 MB/s
  that is ~2-6 ms, plus ~1 ms of sums.
- It runs once, at art-ready, inside a moment that already costs a ~30-38 ms full frame.
- LDAC runs on core 1 from SRAM, and the audio rings are in SRAM. Tess to A/B resync drops
  for QMI contention.
- If needed, chunk the build: one block-row per superloop pass (16 tile rows, ~8 KB), so
  10 passes of <= 0.7 ms each. The art and the field are revealed together.
- In reserve: accumulate the block sums as the art chunks arrive.

**Banding:**
- The field is computed at more than 8-bit precision, then ordered-dithered.
- One 16 px cell spans only a few codes, so there are no contour bands (see the 4x zoom
  tiles).
- On 666 the dither is invisible at 1x.
- On 565 a checker texture shows at 4x. It should vanish at 1x on the dimmed panel; the
  webcam check confirms it.

## 3. Meter A on the field

- A tile-width rule, 4 px below the tile. Its rows are listed in section 1.
- Those rows are field rows, never tile rows.
- Behaviour is the same as on Cover: absent when the reading is stale (200 ms), when
  paused, when MUTED, and at volume 0.
- Remove the Cover-only guard in `idle_level_meter`.

## 4. Status bar

**Setting:** Settings > Now Playing > **STATUS BAR: On / Off**, directly under LEVEL METER.
- Default Off. Stored in a spare `np_settings` bit.
- Applies to Cover, Split and Text. Text drops its "NOW PLAYING" label when the bar is On.

**Contents:**
- Left: the codec readout ("LDAC 990" / "AAC" / "SBC") in TEXT_PRIMARY, live with ABR.
- Right, from the edge inward: Bluetooth glyph, volume % (MUTE or 0% in STATUS_WARNING),
  battery gauge, and the MIC chip when it is live. This is Home's order and colours.
- 24 rows, cap top on row 8, 12 px side margins.

**Blend:**
- Cover: rows 0..23 keep 1/8, 24..26 keep 1/4, 27..29 keep 1/2. This mirrors the band.
- Split: a scrim box over the field, with the ramp instead of a hairline.
- No art: SURFACE plus DIVIDER, as on Home.

**MUTED:** with the bar On, the bar's MUTE is the only indicator. The in-content label is
not drawn.

**Inputs with STATUS BAR On (decision 3):**

| Input | Effect |
|---|---|
| Knob CW / CCW (custom board) | volume +/-1 step in place; view stays at VIEW_BRIGHT; only the bar's volume repaints |
| Up / Down (Pimoroni) | same, with Home's hold-to-repeat |
| A, B, X, Y, Left, Right, joystick press, encoder push | wake to Home, swallowed (unchanged) |

- With STATUS BAR Off, nothing changes: every input wakes, and a knob step that wakes is
  applied on Home (`handle_wake_input`).
- These views never had a temporary volume overlay, and none is added. The bar is the
  readout.
- A volume step does not end the view. The view still ends on the pause grace, Stopped, or
  helper loss.

**Cost:**
- 24 rows per volume step, ~2.4-3.4 ms. A fast spin at ~20 steps/s costs ~50-70 ms/s.
- **The real problem is the single bounding rect.** A frame where the bar and the meter both
  change unions rows 0..~200 at Split 320, about 29 ms. Every frame of a knob spin with the
  meter live does this.
- A two-rect `PlRenderOut` brings that frame to ~4.5 ms. With volume-in-place decided, it is
  needed now.

## 5. Needs Fern

1. **Procedural backdrop in the art layer.**
   - The Split `ArtPlacement` becomes whole-panel (`art_y` 0, `art_h` 240), with the tile as
     an inner rect.
   - Wherever the framebuffer holds `ART_KEY` outside the tile, `compose_rows666` and
     `compose_565` emit field pixels.
   - C side: `main.c` then sends every Split row down the 666 path, as it already does for
     Cover. Today only rows 12..172 go that way.
2. **Region scrim.** `KeepProfile` is per row. The scrim needs a rect list with continuous
   factors and ramps. Fern to decide where it lives.
3. **Field lifecycle.**
   - The field is built at art-ready and owned with the art generation.
   - The art key folds in the field generation and the level.
   - The scrim boxes come from the text layout, so a change in text extent must repaint.
4. **Two-rect damage output** (section 4).
5. **Shared title-bar drawing.** Extract it from `screen.rs` into a helper that takes the
   background treatment as a parameter, because the idle view does not use `Screen`.
6. **Geometry changes.**
   - `idle_art_wanted` returns 160 / 148 / 144 / 132 on 240.
   - The inline progress row changes `progress_rect`.
   - The status bar is 24 rows.

## 6. Handoff

**Ruby (after Fern):**
- Port `field_nodes`, `cap_nodes` and `scrim_mask` to integer maths: 8.8 fixed point for the
  nodes, and a small LUT for `x^(1/2.2)`. Generate the field per row inside compose.
- Drop the Cover-only meter guard.
- Add the STATUS BAR setting.
- Volume-in-place: in the `run.rs` `on_input` path, `in_view` + bar On + a volume intent
  means `apply_volume_intent`, mark dirty, and no wake.
- Tests:
  - With all settings Off, 240 differs from today only by the inline progress row.
  - A partial compose equals a full compose on field rows.
  - For synthetic covers (white, black, saturated, stripes), every pixel under a scrim is
    <= L 0.036.
  - Status-bar ink starts at row >= 8.
  - A volume intent keeps `in_view` true and changes only the bar key. Any other input still
    wakes.

**Tess:**
- On the custom panel, webcam Low, Mid and High at VIEW_BRIGHT, checking the scrim card and
  565 dither visibility.
- Measure the meter tick, a bar+meter frame, and art arrival plus the field build.
- Run an LDAC A/B for 10 minutes with the meter live and a knob spin. Expect no new resync
  drops.
