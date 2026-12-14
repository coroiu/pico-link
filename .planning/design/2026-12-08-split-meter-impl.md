# Split meter, blurred field, idle status bar: implementation design (Fern)

Fern, 2026-12-08. Beads `pico-link-24wp.26` (Split meter + field) and `pico-link-24wp.27`
(status bar on album views). Implements `2026-12-08-split-meter-ux.md` (Uma, round 2b,
commit 673ab24); this doc answers its section 5 "Needs Fern" and corrects its cost and
handoff figures where the code says otherwise.

**Andreas, 2026-12-08, after round 2b:** brightness **Low** (field max L .035), one
constant; the region scrim is dropped; the status bar needs only **4 px** above its ink,
not 8. Section 3 carries the recomputed layout table, which gives the rows back to the art.

Code read at 673ab24: `core/src/render/art_layer.rs`, `idle_art.rs`, `idle_view.rs`,
`screen.rs:700-990`, `core/src/app/mod.rs:1290-1600`, `ui-ffi/src/lib.rs:395-410, 700-745,
1080-1240`, `firmware/src/main.c:95-140, 1020-1075`, `firmware/src/st7789.c:400-440`,
`firmware/src/board.h`, `helper/src/sync.rs:195-230`.

## 1. Corrections to the UX doc

| UX doc says | Code says | Consequence |
|---|---|---|
| Full frame ~38 ms (320) / ~30 ms (240) | `st7789_blit_rows666` composes the next 8-row strip while DMA sends the current one (`st7789.c:424`). Field compose (~30-50 us/row) is under the 102 us/row SPI time, so it is hidden. | Split full frame on the custom board is ~25-28 ms (SPI-bound, same as Cover), not 38. |
| Bar + meter union ~28-29 ms | Same overlap: rows 0..200 = 201 x 102 us | ~21 ms. Still worth fixing (section 5); two rects (20 + 7 rows) bring it to ~3 ms. |
| Meter tick ~1.0 ms | 7 rows fit one strip, so no overlap: compose ~0.3 ms + SPI 0.72 ms | Correct. |
| Field cost lives only in compose | Pimoroni has `PL_BOARD_LCD_ART666 0` (`board.h:135`): the field is written into the 565 framebuffer at **render** time, not overlapped with anything | Pimoroni full frame +~6-10 ms (57,600 px at ~25 cycles). Partial repaints are negligible. Not in the UX table; acceptable. |
| "C side: main.c then sends every Split row down the 666 path" | C already sends whatever `PlRenderOut.art_y/art_h` names, and that comes from `App::idle_art_rows` = the placement (`app/mod.rs:1490`, `lib.rs:1188`) | **No C change for the field.** The only C change in this whole design is the damage-rect loop (section 5). |
| Volume-in-place goes "in the `run.rs` `on_input` path" | `run.rs`'s Runner is emulator-only. The device's input path is `pl_ui_input` (`ui-ffi/src/lib.rs:731`), which calls `IdlePolicy::on_input` then `App::handle_wake_input` | Done in `run.rs` only, the feature would work in the emulator and do nothing on the device. Section 7 puts the decision in `App`, called from both. |
| "Ruby to confirm the helper honours any square size" | `helper/src/sync.rs:212-216` renders exactly `(art_w, art_h)` and caches per size | Confirmed. 148/144/132 need no helper change. |
| Field build "chunk it if needed", "accumulate sums as chunks arrive" | A one-shot 2-6 ms build on the frame that already costs ~25 ms | Do not build either until Tess measures a resync-drop regression (section 4.3). |

Also verified: on 240 the Split times are drawn at `split_bar_y + 6 = 228` (`idle_art.rs:327`),
ink to ~row 237. The UX doc's bottom-edge bug is real.

## 2. What is not worth its complexity

- **Region scrim: dropped.** At Low the field max is L .035, and the cap is an exact bound
  (bilinear never exceeds its nodes), so every field pixel is at or below the scrim's own
  target (.036 incl. dither). UX table: TS 4.9:1 with no scrim. Checked for a reason to
  keep it: STATUS_ERROR reaches only 4.0:1 on that background, but with or without a scrim
  (the scrim target is the same L), and red appears only as the battery glyph's low tier,
  a graphic (3:1 suffices). No reason found. If a later bead raises the level, the scrim
  comes back as its own bead (design kept in the UX doc 2.2).
- **Field caching rows in SRAM, chunked builds, per-chunk accumulation:** rejected (above).
- **Three brightness levels:** one constant, `FIELD_L_MAX`, in `art_field.rs`. No setting.
- **Two-rect damage:** worth it. `PlRenderOut.rects` was shaped as an array for exactly
  this (`lib.rs:400-409`), and the C change is a loop.

## 3. Geometry: one table, not scattered constants

Today Split geometry is `SPLIT_ART`, `SPLIT_ART_Y`, `SPLIT_TITLE_Y`, `SPLIT_ARTIST_Y`,
`SPLIT_WIDE_TEXT_X` plus `split_wide`/`split_art_x`/`split_bar_y` branches on `w > 240`,
and `idle_art_wanted` hard-codes 160 separately (`app/mod.rs:1518`). Adding bar x meter
doubles that. Replace with one computed struct:

```rust
pub(super) struct SplitGeometry {
    pub tile: Rectangle,          // art rect
    pub meter: Option<Rectangle>, // the 7 meter rows, tile-wide
    pub text: TextBlock,          // 240: centred title/artist ys; 320: column x + top y
    pub progress: Rectangle,      // damage rect of the progress row(s)
    pub progress_inline: bool,    // 240: "> 1:23 ====---- -2:52" on one row
    pub bar: Option<Rectangle>,   // the 20-row status bar
}
impl SplitGeometry { pub fn of(w: u32, h: u32, bar: bool, meter: bool) -> Self }
```

Values are the table below. It is UX doc section 1's table with the status bar shrunk
to **20 rows, ink from row 4** (Andreas: 4 px above the bar text is enough). Ink rows 4..13
(Bluetooth glyph 4..14), 5 free rows inside, content from row 26. The 4 rows saved go to
the art; every row below the art is unchanged from the UX table, so the bottom margins are
too. Bar-Off rows are unchanged.

| Face | Bar | Meter | Art | Meter rows | Title / artist | Progress |
|---|---|---|---|---|---|---|
| 240 | Off | Off | 160 @ 40,12 | none | 180 / 199 | inline, 220 |
| 240 | Off | On | 148 @ 46,12 | 164..170 | 178 / 197 | inline, 218 |
| 240 | On | Off | **148** @ 46,26 | none | 182 / 201 | inline, 222 |
| 240 | On | On | **136** @ 52,26 | 166..172 | 180 / 199 | inline, 220 |
| 320 | Off | Off | 160 @ 12,12 | none | column x188, from y12 | bar 200, times 206 |
| 320 | Off | On | 160 @ 12,12 | 176..182 | same | bar 200, times 206 |
| 320 | On | Off | **164** @ 12,26 | none | column **x192**, from y26 | bar 206, times 212 |
| 320 | On | On | **164** @ 12,26 | 194..200 | same | bar 214, times 220 |

240 art sizes: 160 / 148 / 148 / 136 (was 160/148/144/132). On 320 with the bar on the
tile grows to 164 so its bottom stays at row 190; the text column moves 4 px right
(116 px wide instead of 120). Keeping 160 there instead is acceptable if Uma objects to the
narrower column; it would just leave 4 more clear rows at the bottom. The helper renders
any size, so 164 and 136 cost nothing new. Cover: the bar's keep band is rows 0..19 keep
1/8, 20..22 keep 1/4, 23..25 keep 1/2.

The code reads it: Everything reads from it:
`art_placement`, `art_progress_rect`, `render_meter_rows`, `split_full`, and
`App::idle_art_wanted` (which returns `tile.size`). A test pins every row of the table and
asserts all ink is inside the 8 px edge rule on both faces. Cover gets the same treatment
only for the new bar rows (its existing constants are fine).

## 4. The field

### 4.1 Contract

New `core/src/render/art_field.rs`, platform-free, no PSRAM access of its own:

```rust
pub const FIELD_L_MAX: u16 = /* Low: linear L 0.035, the only brightness knob */;

pub struct ArtField {          // ~2 KB, owned by App
    nodes: Vec<[u16; 3]>,       // 8.8 fixed, linear-light-capped, node every 16 px
    cols: u16, rows: u16, ox: i16, oy: i16, // cover-fill crop offset
    key: PaintKey,              // folds generation, art w/h, panel w/h, FIELD_L_MAX
    pub unlit: Rgb565,          // meter-unlit / progress-track colour for this field
}
impl ArtField {
    pub fn build(art: &IdleArt<'_>, panel_w: u32, panel_h: u32) -> Self; // block means, 2x tent, node grid, cap
    /// Field values for panel row y, x0..x1, at 11-bit precision per channel
    /// (the `quantise` input scale). Vertical lerp once, then incremental horizontal.
    pub fn row(&self, y: u32, x0: u32, out: &mut [[u16; 3]]);
}
```

Spec of record for the maths is `mockups/split_meter_mock.py` (`field_nodes`, `cap_nodes`);
`x^(1/2.2)` is a 64-entry LUT. Pure function of (art pixels, panel size, constant), so a
partial repaint is bit-identical to a full one.

### 4.2 Where it plugs into the art layer

`ArtLayer` gains an optional backdrop; `ArtPlacement` stays the *tile*:

```rust
pub struct ArtLayer<'a> { placement: ArtPlacement, pixels: ArtPixels<'a>, backdrop: Option<Backdrop<'a>> }
pub struct Backdrop<'a> { field: &'a ArtField }
```

- `compose_rows666`: for a key pixel inside the tile, unchanged. For a key pixel outside
  it, with a backdrop: the field value, through a new `quantise11` (same dither
  table, input already 11-bit, so no `<< (3 - shift)`).
- `compose_565`: with a backdrop, writes field pixels for the rows asked, **only where the
  framebuffer holds `ART_KEY`** (same rule as 666). That makes the 565 and 666 paths one
  model: the UI layer always keys "background shows here", the compositor decides what the
  background is.
- `App::idle_art_rows` returns `(0, h)` for Split when a backdrop is present, so C streams
  every row as 666. No C change.
- Cover never gets a backdrop in this work. The UX doc's "Cover 320 could request 240 and
  let the device fill the sides" is a later bead that reuses this path unchanged.

Split rendering then fills the whole framebuffer with `ART_KEY` (instead of BACKGROUND)
when art is usable, draws text/meter/progress over it, and partial repaints refill their
rows with `ART_KEY` first (the `cover_rows` pattern). No art: BACKGROUND, as today.

### 4.3 Lifecycle

- `App` owns `idle_field: Option<ArtField>`. In `render_idle_view`, if usable Split art is
  present and `idle_field`'s key differs from the art's (generation, size, panel), rebuild
  it before rendering. That frame is a full repaint anyway (the art key changed).
- The art paint key folds `ArtField::key`, so changing `FIELD_L_MAX` or the panel repaints.
- Art withdrawn or layout leaves Split: drop the field (2 KB back).
- `compose_art_rows666` (called by C per strip, between renders) borrows `idle_field`
  through `idle_art_layer`; it must never rebuild. Build happens only inside render.
- Build cost is reading the tile once from PSRAM (51-77 KB, 2-6 ms). No chunking unless
  step 8 measures new resync drops; if it does, the fallback is "build on the frame after
  art-ready, show BACKGROUND for one frame", not a chunked state machine.

### 4.4 Unlit colour

`ArtField::unlit` = field mean + 22% toward TEXT_SECONDARY (UX doc 2.3, minus the scrim),
computed at build. Meter-unlit segments and the progress track use it while a field is
shown; DIVIDER otherwise. No region scrim (section 2).

## 5. Damage: a short list, not one rect

- Core: `RenderOutput.damage: Rectangle` becomes `damage: Damage`, a fixed-capacity
  (4) list of full-width row bands, normalised: sorted, overlapping/touching bands merged,
  and two bands merged when the gap between them is under 8 rows (one window setup is
  cheaper than 8 rows). Overflow merges the closest pair. `Damage::bounding()` keeps every
  existing caller that wants one rect working unchanged; only the idle view emits more
  than one band in this work.
- `IdleViewContent::render` returns `Damage`; progress, meter and bar each push their band
  instead of `bounding(...)` (`idle_view.rs:246-247`).
- FFI: `last_damage_rects` grows to `[PlDamageRect; 4]`, filled from `Damage`. Bump
  `PL_RENDER_ABI_VERSION`, so a stale C build takes the existing full-frame fallback
  (`main.c:1020-1029`) instead of reading only `rects[0]`.
- C: `main.c:1036-1060` loops `ui_blit_band` over `rect_count`. Nothing else in C changes.
- Bands are full-width because C's blit asserts `x == 0 && w == stride`; column clipping
  stays `pico-link-7h5.11`'s business.

## 6. Status bar

### 6.1 Shared drawing

Extract from `Screen::render` (`screen.rs:880-975`) a free function plus its key:

```rust
pub(crate) struct StatusBarContent<'a> {
    pub left: Option<&'a str>,      // Home: screen title; idle: codec readout
    pub left_color: Rgb565,
    pub readout: Option<&'a str>, pub volume: Option<VolumeChrome>, pub battery: Option<BatteryChrome>,
    pub status: Option<ChromeStatus>, pub link: Option<LinkGlyph>, pub mic_live: bool,
}
pub(crate) fn status_bar_key(c: &StatusBarContent) -> PaintKey;          // today's title_paint_key + mic fold
pub(crate) fn draw_status_bar(t: &mut FrameBuffer565, rect: Rectangle, ink_mid_y: i32, c: &StatusBarContent) -> Result<(), Infallible>;
```

Background is **not** a parameter: the caller fills the rect first (Home: SURFACE +
DIVIDER hairline as today; Cover: its keyed/darkened rows; Split: `ART_KEY`, i.e. the
plain field; no art: SURFACE + DIVIDER). The function draws ink only. `ink_mid_y` carries
the 16-row vs 20-row difference. Step 6 is a pure refactor: Home screenshots must be
pixel-identical.

### 6.2 In the idle views

- Setting: `np_settings` bit `status_bar`, default Off, row under LEVEL METER. It must also
  travel in the backup image (`backup.rs:169` writes the np bytes; extend the third byte the
  way `level_meter` did and add a fixture like `backup_fixtures.rs:334`).
- `IdleViewContent` gains `bar: Option<IdleBar>` (the drawn values only: readout string,
  volume, battery, link, mic) and `IdleKeys` gains `bar: PaintKey`. The bar key is **not**
  folded into the art key, so a volume step repaints 20 rows, not the panel.
- Cover: `KeepProfile::Cover` gains `top_band: bool` (rows 0..19 keep 1/8, 20..22 1/4,
  23..25 1/2), folded into the art key since toggling it changes the cover rows.
- MUTED: with the bar on, `cover_text`/`split_muted` skip the in-content label.
- Text layout: bar replaces the "NOW PLAYING" label.

## 7. Volume in place

One decision point in `App`, called by both input paths:

```rust
/// In the idle view with STATUS BAR On, a batch made only of volume intents
/// (KnobCw/Ccw, Up/Down) is applied in place and returns true: the caller
/// must NOT wake. Any other batch returns false and the caller wakes as today.
pub fn view_volume_input(&mut self, intents: &[NavIntent]) -> bool;
```

- `pl_ui_input` (`lib.rs:731`): before `ui.idle.on_input()`, `if ui.idle.in_view() &&
  ui.app.view_volume_input(&mapped) { return; }`. Same in the emulator Runner's input path
  (`run.rs:887-899`), so the three run modes agree.
- `repeat_held_volume` (`app/mod.rs:1332`) keeps hold-to-repeat alive when
  `on_home_status_face() || (idle_view_active && status_bar)`.
- `IdlePolicy` is untouched: the view stays in `PowerState::View`, so backlight stays at
  VIEW_BRIGHT and the view still ends only on pause grace / Stopped / helper loss.
- Mixed batch (volume + A in one call): wakes, and `handle_wake_input` applies nothing
  (not Home), matching "A wakes, swallowed".

## 8. Implementation steps (one bead each)

| # | Step | Visible? | Deps |
|---|---|---|---|
| 1 | `SplitGeometry` table (section 3) + 240 inline progress row + `idle_art_wanted` from it; all settings Off differs from today only by the inline row | yes: 240 bottom edge fixed | - |
| 2 | Split meter on BACKGROUND: drop the Cover guard (`app/mod.rs:1528`) and the Cover filter in `meter_key` (`idle_art.rs:119`), meter rows from the geometry, 240 tile 148 when on | **yes: meter in Split** | 1 |
| 3 | Damage list (section 5): core `Damage`, idle view emits bands, FFI 4 slots + ABI bump, C loop | no (fewer ms) | - |
| 4 | `ArtField` + backdrop in compose_565/666, `FIELD_L_MAX` = Low, field lifecycle in App, unlit colour from the field | **yes: blurred field** | 2 |
| 5 | Extract `draw_status_bar` / `status_bar_key` from `screen.rs`; Home pixel-identical | no | - |
| 6 | STATUS BAR setting + backup bit + 20-row bar in Cover/Split/Text, own key and band, MUTED moves, bar-on geometry rows | **yes: status bar** | 3, 4, 5 |
| 7 | Volume in place (section 7), both input paths, hold-repeat | yes | 6 |
| 8 | Tess on the custom panel: webcam field at Low, 565 dither on Pimoroni, meter tick / bar+meter frame / art arrival timings, 10 min LDAC A/B with meter + knob spin | - | 7 |

Steps 1, 3 and 5 can run in parallel.

## 9. Hacks retired, not ported

- Scattered `SPLIT_*` constants and `w > 240` branches -> `SplitGeometry`.
- The 240 times overflowing the bottom edge -> inline progress row.
- Cover-only meter guards in two places -> meter is a layout-independent element.
- "Phase 1: one bounding rect, only `rects[0]` is read" (`main.c:1046`, `lib.rs:404`) ->
  the damage list the FFI was shaped for.
- `idle_art_wanted`'s hard-coded 160 duplicating the placement -> both read the geometry.

## 10. Open

- Pimoroni 565 dither texture at 1x: Tess's webcam in step 8 decides whether it is visible
  at Low. If so the fix is a finer dither tile, not a scrim.
- 320 bar-on tile 164 vs 160 (section 3): Fern recommends 164; Uma may veto for column width.
