# Field: implementation design and bead breakdown

**Date:** 2026-12-08 · **Bead:** `pico-link-isko.1` (epic `pico-link-isko`) · **Author:** Fern
**Status:** Design of record for building direction A. Decisions taken as the A mockups show them.
**Inputs:** `2026-12-08-design-language.md`; `mockups/2026-12-08-design-language/design_language_mock.py`
(exact sizes, colours, spacing; "the generator" below); `2026-09-07-composite-damage-and-paint-plan.md`
(PaintPlan, adopted here); `2026-12-07-art-18bit.md` (art layer, keys, 666 strips).

Read the generator next to this doc. Every y in the generator is a **baseline**
(Pillow anchor `ls`/`ms`/`rs`), and the text API below uses the same anchors, so
Ruby ports mock coordinates directly.

---

## 0. Settled decisions (as the A mocks show them)

| Question | Settled |
|---|---|
| Field behind menus while playing | Yes. Cover field + cover accent on every screen while art is held; house field + house accent otherwise. |
| Hero | Bitrate number (`990 kbps`). Codec word moves to the label row. |
| Home meter | Horizontal: two 3 px rules of 32 segments. |
| Accent | Computed from the cover, with a contrast guard (section 3.3). House `#AC9FFF` without art. |
| Typeface | Geist + Geist Mono, OFL 1.1, baked A4 atlases. |
| Scope | All seven build steps. |
| Home rail (and bug `pico-link-rt4x`) | A = `devs` opens **Devices directly**; Y = `menu` opens the menu face; X = `why?` while faults show; B = voice/music where it exists today. This supersedes the `pico-link-hr30` binding Y = device page (the device page is one hop from Devices). See section 11, item 1. |
| Confirm dialog | Two buttons on a lifted card, A = destructive verb, B = keep (as `a_confirm`). |
| Album art Off / no helper | House field everywhere; Home card without thumbnail. |

---

## 1. Architecture in one picture

```
            Widget::render(area, ctx, &mut Canvas)        idle_art (Cover/Split)
                          |                                       |
                          v                                       v
     Canvas<'a> { fb: &mut FrameBuffer565, clip: Bands, comp: &Compositor<'a> }
        - solid draws (embedded-graphics DrawTarget, clipped)
        - clear(rect)            -> ground: KEY_FIELD (field on) or flat colour
        - fill_rrect(.., Paint::Lift(l)) -> interior KEY_LIFT[l], AA edges blended
        - text / icons / AA shapes -> blend(x, y, ink, a):
              dst = fb[x,y]; if is_key(dst) { dst = comp.sample565(x, y, dst) }
              fb[x,y] = unkey(mix(dst, ink, a))
                          |
                          v
         FrameBuffer565 (RGB565 UI layer; key pixels = "compositor decides")
              |                                     |
   565 panel: App resolves keys in place     666 panel: C asks pl_ui_compose_rows666
   over the frame's damage bands             per damaged band (unchanged C)
   (Compositor::compose_565)                 (Compositor::compose_rows666)
```

`Compositor<'a>` = `{ backdrop: &Backdrop, art: Option<ArtLayer<'a>> }`.
`Backdrop` = `{ ground: Ground, accent: Rgb8, key: PaintKey }`, owned by `App`,
`Ground` = `Flat(Rgb565)` (before step G1, and the fallback) or `Field(ArtField)`.

Three rules make this correct:

1. **Every pixel drawn in a frame was cleared in that frame.** AA blending is not
   idempotent (drawing a glyph twice thickens it). `Screen` clears its damage bands
   full-width and sets the canvas clip to those bands, so no widget can blend onto a
   pixel that was not cleared this frame. Today's SKIP-not-CLIP stays as an
   optimisation (`canvas.needs(rect)`); the clip is what makes it safe.
2. **The sampler returns exactly what the compositor would write.**
   `sample565(x, y, key)` = the 565 value `compose_565` produces at that pixel
   (same field maths, same lift, same ordered-dither threshold). So a partial repaint
   equals a full one bit for bit, on both paths.
3. **No drawn colour may equal a key.** `unkey()` on every blend output and every
   runtime-computed token. Keys are `0xF81F | g<<5` for `g in 0..=4`.

---

## 2. Anti-aliased type

### 2.1 Bake tool and licences

- `tools/fontbake/bake.py`: Python, Pillow **11.3.0** / FreeType **2.13.3** (what
  produced the mocks; pinned in `tools/fontbake/requirements.txt`). It uses the
  generator's `F()` verbatim (variable `wght` axis), basic layout, so advances are
  whole pixels and there is **no kerning**, matching the mocks.
- Vendored: `tools/fontbake/fonts/Geist[wght].ttf`, `GeistMono[wght].ttf`,
  `OFL-Geist.txt`, `OFL-GeistMono.txt` (google/fonts `ofl/geist`, `ofl/geistmono`).
  Geist's OFL declares no Reserved Font Name (checked); confirm the same for Geist
  Mono when vendoring.
- Output, committed (the firmware build never runs Python):
  `core/assets/fonts/*.a4f`, `core/assets/fonts/MANIFEST.txt` (tool versions, TTF
  sha256, per-face byte counts), `core/assets/fonts/LICENSES/OFL-*.txt`, and golden
  files for tests (section 2.5).
- `NOTICE` gains an entry: "Geist and Geist Mono (The Geist Project Authors): SIL
  OFL 1.1; baked bitmaps in core/assets/fonts; see core/assets/fonts/LICENSES."
  Coordinate with `pico-link-2tc2.11` (ships NOTICE/LICENSE with release UF2s): if it
  has merged, the font files ride its mechanism; if not, leave it a bead comment.

### 2.2 Type scale (closed set; every A-mock size maps here)

| Role | Face | Mock uses (mock size if different) |
|---|---|---|
| `Hero` | Geist 600 50, subset `0-9 % . : - –` | Home number |
| `Display` | Geist 600 22 | no-link headline (26 at 320), connect device name, 240 Split bitrate (24) |
| `Title` | Geist 600 20 | Cover title, Split title (19), `%` after volume (20/500, drawn at 50%) |
| `Heading` | Geist 600 16 | confirm headline (17), 240 Split title |
| `Row` | Geist 600 15 | card track title, two-line row label (all weights 600; unselected at 86%) |
| `RowLight` | Geist 500 15 | `kbps` unit |
| `Body` | Geist 500 14 | single-line rows, Split/Cover artist |
| `Meta` | Geist 500 13 | status-line name, card artist, crumb, help text, fault rows |
| `MetaStrong` | Geist 600 13 | screen title, status-line volume, dialog buttons |
| `Small` | Geist 500 12 | muted help line, failure detail, confirm body |
| `Caption` | Geist 500 11 | row sub-line, footers, `ADAPTIVE`, step labels, `Scanning…` |
| `Label` | Geist 600 11, tracking +1.2 px, caller passes caps | `LDAC`, `VOLUME`, `NOT CONNECTED`, rail letter |
| `Rail` | Geist 500 10 | rail verbs |
| `Tag` | Geist 600 10, tracking +0.4 px | Split chip `LDAC 990` |
| `Micro` | Geist 600 9, tracking +0.8 px | `VOL` |
| `Mono` | Geist Mono 500 10 | times |
| `MonoL` | Geist Mono 500 11 | fault counts |

Size deviations from the mock (26/24 to 22, 19 to 20, 17 to 16) are accepted; they
cut five faces. The codec word is drawn **as received** (not upper-cased), so
`aptX HD` keeps its casing in the label row; only the qualifier is upper-cased.

Charset per face: ASCII 32-126, Latin-1 160-255, and `… × − ’ “ ” – ·`. Unknown
characters are skipped (today's `with_ignore_unknown_chars` behaviour), and
measuring skips them identically.

Plus one **icon atlas** (same format, private-use codepoints, baked by drawing at
4x and box-downsampling exactly like the generator's `_mask`): chevron right/left 8
and 9, play 8, play-outline 8 (host says playing, no PCM), pause 8, BT rune 13,
fault square/up/down 9, rail inert dot (r 1.5), battery outline 21x10.

### 2.3 Atlas format `A4F1` (little-endian)

```
off  size  field
0    4     magic "A4F1"
4    1     size_px
5    1     ascent  (px above baseline, u8)
6    1     descent (px below baseline, u8)
7    1     line_height
8    2     glyph_count
10   2     reserved (0)
12   12*n  glyph records, sorted by codepoint, ASCII first and contiguous:
             u16 codepoint, u8 advance, u8 w, u8 h, i8 x_off, i8 y_off (top of box
             relative to baseline, negative = up), u8 pad, u32 bitmap_offset
...        bitmaps: h rows of ceil(w/2) bytes, high nibble = left pixel, 0..15
```

Lookup: direct index for 32..=126 (contiguous ASCII prefix), binary search beyond.
Tracking is a role property in 1/16 px; the pen accumulates in 1/16 px and rounds
per glyph (the generator rounds `cx` per character).

### 2.4 Flash and RAM

- Measured with the generator's fonts at this scale and format: **185 KB** for the
  17 faces (hero 7 KB; 20-22 px faces 20-24 KB; 9-15 px faces 7-13 KB) plus the icon
  atlas (under 4 KB). Budget test: total `.a4f` bytes <= 200 KB. 16 MB flash: fine.
- RAM: zero for atlases (read in place from flash via XIP). Text is XIP-read-bound
  like the u8g2 fonts it replaces; libldac is already in SRAM, so this does not
  reopen the core1 XIP contention (`pico-link-1n4`). P2 measures it anyway.
- `u8g2-fonts` stays linked until bead P1 deletes the last use; P1 reports the flash
  delta.

### 2.5 Text API (contract)

```rust
// core/src/render/text/mod.rs
pub enum Role { Hero, Display, Title, Heading, Row, RowLight, Body, Meta, MetaStrong,
                Small, Caption, Label, Rail, Tag, Micro, Mono, MonoL }
pub fn face(role: Role) -> &'static Face;
pub enum Anchor { LeftBaseline, CenterBaseline, RightBaseline, CenterMiddle } // ls ms rs mm
impl Face {
    pub fn ascent(&self) -> i32;  pub fn descent(&self) -> i32;  pub fn line_height(&self) -> i32;
    pub fn width(&self, text: &str) -> u32;                       // with role tracking
    pub fn ellipsize<'t>(&self, text: &'t str, max: u32) -> Cow<'t, str>; // generator `ell`
    pub fn wrap(&self, text: &str, max: u32, lines: usize) -> Vec<String>; // generator `wrap`
    pub fn draw(&self, c: &mut Canvas, text: &str, at: Point, anchor: Anchor, ink: Ink) -> u32;
}
// core/src/render/theme.rs (C1)
pub struct Ink { pub rgb: Rgb8, pub alpha: u8 }   // alpha 0..=255 = token opacity
```

`CenterMiddle` (the rail letters) places the baseline at `at.y + (ascent - descent) / 2`;
the golden test pins it against Pillow.

**Blend (contract).** `a8 = (cov * ink.alpha + 7) / 15`; destination widened by bit
replication; `out8 = dst8 + ((src8 - dst8) * a8 + 127) / 255` per channel; pack to
565 round-to-nearest (no dither, as the generator's UI layer); `unkey`. Ink opacity is
applied per pixel against the real backdrop, never pre-mixed into a solid colour.

**Golden tests (F1).** The bake tool also writes `core/assets/fonts/golden/`:
`widths.txt` (Pillow `getlength` for a corpus per role: device names, track titles,
`Scanning…`, `94:DB:56:54:7C:F2`, digits) and 4-bit masks of three strings per role.
Rust asserts `Face::width` equals every line and that drawing onto a black buffer
reproduces each mask exactly. This is what makes "matches the mock" a test, not a
squint.

---

## 3. Colour tokens, ground and accent

### 3.1 Tokens (C1, `theme::ink`)

- `INK = #F4F1EA` at `PRIMARY 100%`, `STRONG 82%`, `SECONDARY 60%`, `TERTIARY 40%`
  (and the generator's in-between uses, 86/95/50/45%, as named constants where a
  mock uses them).
- State: `WARN #FFBA40`, `ERR #FF6054`, `OK #6EDE96`. State only, never decoration.
- `accent()`: from the canvas' backdrop (section 3.3). The meter does not use it.
- Lifts (paint tokens, section 4): `PANEL` ink 6.5%, `DIALOG` ink 8%,
  `SELECTED` ink 11% (the generator's 10% keep-button folds in), `ALERT` ERR 7%.
- Card hairline: ink 9%; tile ring: white 10%.
- Old `palette::*` stays until P1 deletes it; new code must not use it.
- `FieldRow`/list colours become a `Tone` enum (`Primary, Strong, Secondary,
  Tertiary, Accent, Warn, Err, Ok`) resolved at draw time; no `Rgb565` in row data.

### 3.2 Contrast, measured (sRGB blend over the worst ground)

| Ground | 100% | 82% | 60% | 50% | 40% |
|---|---|---|---|---|---|
| Cover field at cap (L 0.035) | 11.0 | 7.9 | 5.1 | 4.0 | 3.1 |
| ...+ PANEL lift | 9.1 | 6.7 | 4.4 | 3.6 | 2.9 |
| ...+ SELECTED lift | 7.9 | 6.0 | 4.0 | 3.3 | 2.7 |
| House field (L 0.02) | 13.3 | 9.4 | 5.7 | 4.5 | 3.4 |

Guarantee written into a test: primary and strong ink >= 4.5:1 on every ground;
secondary >= 4.5:1 on the bare field, >= 4.0:1 on lifts; tertiary is for
non-essential text only (hints, footers, disabled) and must be >= 2.5:1. The mock's
50% row sub-line on a selected row is 3.3:1: a UX note for Uma, not a blocker
(section 11).

### 3.3 Cover-derived accent

Computed inside `ArtField::build` in the same pass that reads every pixel:

1. 64-bin histogram of saturation `(max - min) >> 2`, each bin carrying count and
   RGB sums (1.3 KB temporary).
2. From the top bin down, take bins until >= 30% of pixels (the generator's 70th
   percentile); mean RGB of those.
3. HSV (f32; the M33 has an FPU). If S < 0.10 or V < 0.08 (grey, black or white
   cover) use the house accent.
4. `s = clamp(S, 0.35, 0.58)`, `v = 1.0`.
5. **Contrast guard:** while linear luminance < **0.3325** and s > 0, lower s by
   0.02. 0.3325 is the luminance that gives 4.5:1 against the field cap
   (`4.5 * (0.035 + 0.05) - 0.05`). Measured: red stops at s 0.56, blue at 0.44,
   violet at 0.50; every hue passes by s = 0 (white). House `#AC9FFF` has L 0.408
   (5.4:1).
6. Result goes in `Backdrop::accent`, folded into `Backdrop::key`.

No-art fallback: `Ground::Field(ArtField::house(w, h))` (the generator's
`cover_house` bilinear corners TL (70,64,120), TR (40,64,104), BL (92,58,92),
BR (128,92,72), synthesised straight into the 10x10 grid, then the same tent passes,
capped at `FIELD_L_MAX_HOUSE` = 0.02 = 1311) and `accent = #AC9FFF`. Both fields are
about 2 KB; `App` keeps the house field built once and the cover field per image.

Known overlap: an orange cover gives an amber-like accent next to `WARN`. Muted is
never carried by colour alone (its label text and the dimmed number change too), so
this is accepted.

---

## 4. Compositing over the field

### 4.1 Keys

| Key | Value | Compositor writes |
|---|---|---|
| `KEY_FIELD` | `0xF81F` (today's `ART_KEY`) | art inside the art rect, else the ground |
| `KEY_LIFT_PANEL` | `0xF83F` | ground blended toward ink at 6.5% |
| `KEY_LIFT_DIALOG` | `0xF85F` | ground toward ink 8% |
| `KEY_LIFT_SELECTED` | `0xF87F` | ground toward ink 11% |
| `KEY_LIFT_ALERT` | `0xF89F` | ground toward ERR 7% |

`is_key(v) = v & 0xF81F == 0xF81F && green(v) <= 4`; `unkey(v)` clears blue bit 0.
The existing "no theme colour equals ART_KEY" test widens to the whole family.

Lift blending happens at the field's 11-bit precision before quantising, so on the
666 panel a lifted panel is as smooth as the bare field. Lifts never stack: a lift
painted over anything but `KEY_FIELD` falls back to a concrete blend (correct, just
565).

### 4.2 Paint primitives (contract, `render/paint.rs`)

```rust
pub enum Paint { Ink(Ink), Lift(Lift) }
impl Canvas<'_> {
    pub fn clear(&mut self, r: Rectangle);                          // ground
    pub fn fill_rrect(&mut self, r: Rectangle, radius_16: u16, p: Paint);
    pub fn stroke_rrect(&mut self, r: Rectangle, radius_16: u16, width_16: u16, ink: Ink);
    pub fn icon(&mut self, glyph: Icon, at: Point, anchor: Anchor, ink: Ink);
    pub fn image565(&mut self, r: Rectangle, px: &[u16], radius_16: u16); // card thumbnail
    pub fn with_clip<R>(&mut self, r: Rectangle, f: impl FnOnce(&mut Canvas) -> R) -> R;
    pub fn needs(&self, r: Rectangle) -> bool;                      // intersects a damage band
}
```

Radii in 1/16 px (the generator uses 1.5, 2.5, 9.5). Rounded-rect coverage is
computed analytically per corner pixel with 4x4 supersampling (corners only; at most
a few hundred pixels per shape). `Paint::Lift` writes the lift key for full-coverage
pixels and a sampler blend for partial ones. With `Ground::Flat`, `clear` writes the
flat colour and lifts are concrete blends: widgets are identical code in both modes.

### 4.3 The 565 framebuffer path (Pimoroni 240x240, emulator default)

After `Navigator::render`, `App::render` runs `Compositor::compose_565` over each
damage band: every key pixel becomes its dithered ground/lift value. Text and shape
edges already blended against `sample565`, which is the same value, so the order
does not matter and partial equals full. Pixels outside the bands are untouched and
already resolved from earlier frames; a band being repainted is re-cleared to keys
by `Screen` first. The emulator, headless and PNG modes see a complete 565 frame
with no change.

### 4.4 The 666 strip path (custom board 320x240)

The framebuffer keeps its keys between frames. `App::compose_rows666` (renamed from
`compose_art_rows666`, FFI symbol `pl_ui_compose_rows666` unchanged) builds the frame
compositor (ground + lifts, plus the art layer in the idle view) and
`compose_rows666` expands UI pixels, resolves `KEY_FIELD` and lift keys at 666 with
dither, and art inside the art rect. `idle_art_rows()` becomes `composed_rows()`:
the whole panel whenever the ground is a field, the art rows for an art-only frame,
`None` for a flat ground. **No C changes**: `ui_blit_band` already sends any
`art_y..art_h` rows through the strip compositor.

Cost: with the field on, every blitted row is 3 bytes/pixel instead of 2 (+50% SPI
per damaged row; a full 320x240 frame is about 25 ms at 75 MHz instead of 16 ms).
Partial repaints keep it small (section 5). AA edge pixels on this panel are 565
values next to 666 neighbours: at most one 6-bit step off, the trade the generator
already models.

### 4.5 What menus show when nothing is playing

The house field at L 0.02 with the house accent, on every screen including Home
no-link. It is a real field (dithered gradient), not a flat colour, so the look does
not jump when art arrives; only its hue and brightness change.

### 4.6 Art and the backdrop lifecycle

- `App` builds the backdrop from the art passed to `render_with_art` **on every
  frame type**, not only in the idle view (today `idle_field` is Split-only and
  dropped on leaving the view). The field derives from whatever art size is held
  (Split tile or Cover panel). Album art Off or no art: house.
- On `Backdrop::key` change (new image, art dropped, accent change): one forced full
  damage. That is one full repaint per track change.
- The idle Split view uses the same backdrop (one field ever allocated, as now).
- The Home card thumbnail (320 only, 66 px) is a box-downscaled, ordered-dithered
  565 copy cached per art generation (8.7 KB), drawn with `image565` and rounded
  corners; it is UI layer, not 666.
- Art-key sampling: the sampler handles `KEY_FIELD` inside the art rect by reading
  the art pixel with its row keep (bead A1), so AA text over the Cover scrim blends
  correctly on the 666 path.

---

## 5. Damage and repaint cost

### 5.1 PaintPlan, adopted

Bead F3 implements `2026-09-07-composite-damage-and-paint-plan.md` section 3:
`Widget::paint_plan(area, ctx) -> PaintPlan` (fixed capacity 20 keyed regions,
collapse-to-whole on overflow), replacing `paint_key`/`damage_hint`/
`damage_region_key`. `Screen` diffs plans (chrome slots included, no `index >= 2`
offset), turns changed regions into **full-width row bands** (damage on this device is
row-granular; `main.c` blits full-width bands), merges them with `Damage::push`
(max 4, 8-row merge gap), clears the bands to ground, sets the canvas clip to them,
and redraws every chrome slot or widget that intersects a band. `Navigator::render`
returns `Damage`; `RenderOutput.damage` already is one; ABI v3 already carries 4 rects.

### 5.2 Per screen (rows blitted, 240-row panel)

| Screen / event | Regions that change | Rows |
|---|---|---|
| Home, meter tick (4 Hz) | meter rules y 114-123 | 10 |
| Home, adaptive bitrate change (~1 Hz) | hero number band y 52-102 | ~50 |
| Home, progress + times (1 Hz) | card progress + times y 199-221 | ~23 |
| Home, volume step | label + number + bar y 38-122 (status-line volume hidden) | ~85 |
| Home, battery/volume in status line | y 0-24 | 24 |
| List focus move | two rows (29 or 42 px) | 58-84 |
| List edit value change | one row | 29 |
| List scroll by one | list body | ~210 |
| Wizard step | stepper + status text | ~80 |
| Track change / art arrives / accent change | whole frame | 240 |

The horizontal meter makes `pico-link-yn5i.2` (per-segment meter regions) moot: one
10-row band per tick, inside its stopping rule (dirty rows under ~60). The bitrate
no longer forces a full hero repaint (`pico-link-4ny`). Close both after P2 measures
them.

### 5.3 CPU estimates (to verify in P2)

AA text: about 15-30 cycles a pixel, plus about 30 when the pixel is a key (field
sample); a full menu screen is about 10k text pixels, ~3 ms. Full-frame 565 compose:
~5 ms; 666 compose already runs in the art path (logged `compose_us`). Field build
plus accent: one pass over the art, ~2-4 ms, once per image.

---

## 6. The two boards

Layout is driven by width, never by board ID:

- Content width `CW = W - RAIL` (34). Card thumbnail when `CW >= 260`. Meter pitch
  `(CW - 28) / 32` (8 at 320, 5 at 240). `VOL` micro-label only when the status line
  has room for it. Two-line Split text column on 320; text below the tile on 240
  (tile 164 vs 136, as the generator).
- Chrome: rail full height at the button edge (`PANEL.button_edge()`), slot centres
  44/100/156/212 kept (four slots in rows 16..240); status line 24 rows over the
  content columns only; content starts at y 24.
- 565 (Pimoroni) dithers the field at 565; 666 (custom) dithers at 666. Same code.
- Knob-only (custom): edit chevrons still drawn; knob edits as today.

---

## 7. Screen contracts (what each restyled widget must draw)

Coordinates are the generator's. Short form; the generator is the reference.

- **Status line** (C1): Home: BT rune (accent if linked, ink 40% if not) at x 14,
  name `Meta` 82% at x 30 y 17, right-to-left from `W-RAIL-12`: volume `MetaStrong`
  90%, `VOL` `Micro` 45% (if room), battery outline 60%. Other screens: optional
  chevron + crumb `Meta` 50% + `/` 30%, title `MetaStrong` 100%, right readout
  `Caption` 50%. Crumb = title of the screen below when that screen is not Home
  (navigator passes `parent_title`).
- **Rail** (C1): live: ring 18x18 r6 ink 42%, letter `Label` 95% centred, verb
  `Rail` 60% at slot centre +16. Inert: dot r1.5 ink 20%. No boxes, no dividers.
- **Single-line rows** (C2a, `fields.rs`/`menu.rs`): pitch 29 (menu face 34), first
  row y 30, selection `fill_rrect(8, y, CW-16, pitch-2, r8, Lift::Selected)`, label
  `Body` x 20 at 100%/80%, value right at `CW-18`; edit row: accent chevrons around
  the value; nav row: chevron 60%/30% with value 55% left of it; danger in ERR; off at
  35%. Scroll track 2 px at `CW-5`, thumb 45%. One PaintPlan region per row plus one
  for the scroll indicator.
- **Two-line rows** (C2b, `list.rs`): pitch 42, label `Row` 100%/86%, sub-line
  `Caption` 50% (Connected: OK dot r2.5 + OK text), signal bars right, nav chevron on
  the selected row, footer `Caption` 45% at y 230.
- **Home status face** (H2/H3/H4): label row y 50 (`Label`, codec in accent, qualifier
  `Caption` caps 40%); number y 98 (`Hero`) + unit (`RowLight` 55%); meter at y 114
  (2 rows, 3 px tall, 6 px apart, 32 segments: last 3 ERR, next 6 WARN, rest ink
  92%, unlit ink 13%, hold ink 100%); card lift at (8,140,CW-16,90) r10 +
  hairline; thumbnail (20,152) 66 px r5; title `Row`, artist `Meta` 62%, progress
  3 px r1.5 (16%/100%), play/pause icon 80%, times `Mono` 60%/45%.
  States: playing/paused (meter blank when paused); volume (label `VOLUME` accent,
  `62` + `%`, bar 6 px r3 at y 114, status-line volume hidden); muted (label
  `MUTED ON THE COMPUTER`/`... HEADPHONES` WARN, number 35%, help line `Small` WARN at
  y 120 replacing the meter); volume zero (same pattern, `VOLUME AT 0`); fallback
  (codec word in WARN, qualifier = today's fallback reason, X = `why?`); connected
  idle (no bitrate: `–` at 35% + unit); voice (label `mSBC`/`CVSD` accent +
  `VOICE`, meter row 1 out level, row 2 mic level); no link (label `NOT CONNECTED`
  50%, `Display` "Pair headphones" y 86, wrapped help `Meta` 60% from y 110).
  Fault panel (H4) replaces the card: `Lift::Alert` (8,150,CW-16,80) r10, up to 3
  rows at y 172/194/216 (icon + `Meta` name in state colour + `MonoL` `×n` right);
  >3 keys: row 3 becomes `+N more`; "recent" tier at 60% of the state colour
  (replaces `*_DIM`).
- **Wizard** (W1): title `Pair headphones`; device name `Display` centred y 82;
  4-segment stepper y 112 (4 px r2, current accent or ERR on failure, done 100%,
  todo 16%) with step labels `Caption` y 134; status `Meta` 70% y 172; failure two
  lines (`Meta` 85%, `Small` 55%), rail X = retry, B = back; scanning list = C2b
  rows with right readout `Scanning…` and footer.
- **Confirm** (W2): `Lift::Dialog` card (18,52,CW-36,140) r12 + hairline; headline
  `Heading` centred y 86; body `Small` 60% y 108/124; buttons at y 148 h 30 r8: keep
  `Lift::Selected`, destructive ERR 90% with dark text; rail A = destructive verb,
  B = keep. **MessageView** restyled to the same type/ink (no card).
- **Album views** (A2): Cover: full art, scrim from y 118 to 240 toward (6,6,8) at
  93% (smooth per-row keep), title `Title` y 196, artist `Body` 68% y 215, progress
  y 226. Split: tile r6 + white 10% ring; 320: title `Title` wrapped to 3 lines at
  x s+30 y 34 (pitch 23), artist `Body` 62%, chip ring r9.5 + `Tag`, meter at s+22,
  progress y 212 with play icon and times; 240: as `a_split_240`.

---

## 8. Tests and fixtures

- **Existing invariants keep passing at every bead**:
  `damage_rendered_frame_matches_a_full_frame_render_of_the_same_state_for_every_screen`
  (extended in F5 to run with a field ground on both the 565 path and a 666 strip
  compose, and for both house and a synthetic cover), the freshness invariant, the
  A-rail liveness invariant, and the knob runthrough crawl.
- **New invariants (F5, then every bead):** no key value survives a 565 compose;
  every key in a 666 frame lies in `composed_rows()`; sampler equals compose at
  every key pixel of every screen.
- **Unit tests per foundation bead** (listed per bead in section 10).
- **Fixtures.** All existing fixture sets (`home-screenshots`, `idle-view-screenshots`,
  `unbonded-`, `wizard-`, `battery-`, `micboost-`, `ldac-seen-`, `ryw12-`,
  `fixtures/*`) stay enforced byte-for-byte; a visual bead regenerates the ones it
  changes and says which. G1 adds `field-screenshots/{320x240,240x240,320x240-666}/`,
  one fixture per A mock (names = mock names), rendered from deterministic synthetic
  covers ported from the generator (`dusk`, `kiln`, `paper`) in
  `core/tests/support/covers.rs`. G1 also adds `tools/field_compare.py`: a 3x
  side-by-side sheet (fixture | mock | diff) per name, which is how every visual
  bead's "matches mock X" acceptance is reviewed, at zoom (CLAUDE.md render
  discipline).
- **Codec epic overlap:** `pico-link-2tc2.9` adds `aptX HD` hero fixtures. H2 adds
  label-row fixtures for `aptX` and `aptX HD` itself; whichever merges second
  regenerates.

---

## 9. Migration and shippability

Each bead merges to a working, shippable `main`. Where the look is mixed:

| After | On screen | Until |
|---|---|---|
| F1-F5 | today's look, byte-identical fixtures (proven by the fixture tests) | - |
| C1 | new status line and rail, old bodies and u8g2 text inside | C2a/C2b |
| C2a+C2b | lists new; Home hero, wizard, dialogs, messages, album views old | G1/H/W/A |
| G1 | field on everywhere; old Home/wizard/confirm cards draw opaque on the field | H2-H4, W1, W2 |
| A2 | everything new except stragglers P1 sweeps | P1 |

Do **not tag a release** between C1 and P2 (standing rule: release hardware-tested
changes only; a mixed look is not a release).

---

## 10. Beads (ordered; not created)

Each is one Sonnet dispatch (~100k tokens). Files are the primary ones; tests in the
same files and fixture regeneration are implied. "Parallel" lists beads that touch
disjoint files and may run at the same time.

**F1 AA type: bake tool, atlases, runtime.** Scope: section 2. Files: new
`tools/fontbake/*`, `core/assets/fonts/*`, `core/src/render/text/{mod,atlas}.rs`,
`render/mod.rs` (one line), `NOTICE`. Draws onto `FrameBuffer565` directly via a
small `BlendTarget` trait (Canvas implements it in F5). Acceptance: golden widths and
masks match Pillow for every role; atlas total <= 200 KB; no call site switched;
all fixtures byte-identical. Deps: none. Parallel: H1, F4.

**H1 Home rail: A opens Devices, Y opens the menu face (`pico-link-rt4x`).** Scope:
`HomeView::activation`/`on_focus` (A and centre push Devices), `ShortcutY` opens the
menu face (label `menu`), menu face Y inert, module doc rewritten; update
`test_support` helpers, `invariants.rs:394`, `home.rs:1142`, `screen.rs:1137`, knob
runthrough `open_menu`. Files: `render/home.rs`, `app/test_support.rs`,
`app/invariants.rs`, `app/knob_runthrough_tests.rs`, tests that open the menu (~44
sites). Acceptance: rail label equals behaviour on both faces (invariant), knob
crawl green, Home fixtures regenerated (label only). Deps: none. Parallel: F1, F4.

**F4 Compositor core.** Scope: section 4.1/3.3 as a pure module: key family +
`unkey`, `Lift`, `Backdrop`/`Ground`, `ArtField::house`, accent with guard,
`Compositor { compose_565, compose_rows666, sample565 }` generalising
`ArtLayer::compose_*` (art path behaviour unchanged). No App wiring. Files:
`render/art_field.rs`, `render/art_layer.rs`, new `render/backdrop.rs`. Acceptance:
sample565 == compose_565 at every pixel for house + 3 synthetic covers with all lift
keys; 666 strip at 565 precision equals 565 compose for UI pixels; accent >= 0.3325 L
for a hue sweep and the 3 covers; grey/black/white covers give the house accent; idle
fixtures byte-identical. Deps: none. Parallel: F1, H1, F2, F3.

**F2 Canvas.** Scope: `Canvas<'a>` (fb + clip + compositor ref, initially a flat
compositor), `Widget::render(&mut Canvas)`, `DrawTarget for Canvas` (clip-aware),
`with_clip` replacing the 10 `target.clipped(..)` sites, `canvas.clear()` replacing
every `palette::BACKGROUND` clear. Mechanical, 24 files (`render/*`,
`app/screens/*`, tests). Acceptance: every fixture byte-identical; all tests green.
Deps: H1 (shares `home.rs`). Parallel: F4 only. Serial point: nothing else in flight.

**F3 PaintPlan and band damage.** Scope: section 5.1. Files: `render/widget.rs`,
`screen.rs`, `navigator.rs`, `damage.rs`, `ctx.rs`, `hero.rs` (migrate its meter
footprint to a plan region), `home.rs` (forward plan), `app/mod.rs` (`render()`),
`paint_key.rs`. Acceptance: fixtures byte-identical; damage==full invariant green;
new tests: focus move in a 7-row list reports two bands; overflow collapses safely;
`damage_hint`/`damage_region_key` deleted. Deps: F2. Parallel: F4.

**F5 Paint primitives and backdrop wiring.** Scope: section 4.2-4.6 behind
`Ground::Flat`: Canvas blend with key sampling, `Paint`, rrect fill/stroke, icons,
`image565`, text draw on Canvas; `App` owns `Backdrop` (flat by default) and the
house field; `compose_565` per band in `App::render`; `composed_rows()` and
`compose_rows666` for navigator frames; idle Split uses `App`'s backdrop; FFI
`pl_ui_compose_rows666` routed to the new compose (C unchanged); thumbnail cache.
Files: `render/canvas.rs`, new `render/paint.rs`, `render/text/mod.rs`,
`app/mod.rs`, `render/idle_art.rs` (field source only), `ui-ffi/src/lib.rs`.
Acceptance: section 8 new invariants pass with a test-only field ground; AA-over-key
equals AA-over-composed bit for bit; clip respected (blend outside a band is a
no-op); flat-ground fixtures byte-identical; idle fixtures byte-identical. Deps: F1,
F3, F4. Parallel: none.

**C1 Tokens, status line, quiet rail.** Scope: section 3.1, 6, 7 (status line,
rail); `theme::ink`, `Tone`, `Ink`; shared helpers (selection lift, chevrons, edit
chevrons, scroll indicator) live here so C2a/C2b do not edit `theme.rs`; navigator
passes `parent_title`; hero drops its device-name band (now in the status line).
Files: `theme.rs`, `chrome.rs`, `status_bar.rs`, `rail.rs`, `screen.rs`,
`navigator.rs`, `hero.rs` (name band only). Acceptance: status line and rail match
`a_settings`, `a_home`, `a_devices` top 24 rows and rail column at 3x; 240 matches
`a_settings_240`; all fixture sets regenerated and inspected. Deps: F5. Parallel:
none.

**C2a Single-line rows: FieldList and MenuList.** Scope: section 7 single-line rows,
per-row PaintPlan, `FieldRow` colours to `Tone` with callers updated. Files:
`render/fields.rs`, `render/menu.rs`, `render/spacer.rs`, callers in
`app/screens/{effects,device_page,settings,ldac_quality,picker,why_page}.rs`,
`render/home.rs` (menu face). Acceptance: row geometry and selection match
`a_settings`, `a_device`, `a_effect`, `a_menu` (labels may still be caps until C3);
focus move damages two bands. Deps: C1. Parallel: C2b.

**C2b Two-line rows: VerticalList.** Scope: section 7 two-line rows, signal bars,
status dot, footer. Files: `render/list.rs`, `app/screens/devices.rs`,
`render/wizard.rs` (scan list call sites only). Acceptance: matches `a_devices`,
`a_pair`, `a_pair_240`; per-row PaintPlan. Deps: C1. Parallel: C2a.

**C3 Sentence case and copy.** Scope: every label/title literal to the mocks'
sentence case (`Home row`, `Idle view`, `Codec`, `Quality`, `Frequency`, `Mic
boost`, `Headphones`, `Pair headphones`, menu rows `Headphones/Effects/Settings` with
right values); test assertions updated. Files: `app/screens/*.rs`, `render/home.rs`
(menu rows), `render/wizard.rs` (titles). Coordinate: `device_page.rs` codec row
literal only; do not touch codec word tables (`pico-link-2tc2`). Acceptance: text
matches the A mocks; knob crawl green. Deps: C2a, C2b. Parallel: G1.

**G1 Field everywhere.** Scope: switch `Ground` to the house/cover field and accent
in `App`; full damage on backdrop key change; synthetic covers in test support;
`field-screenshots` example + enforcing test; `tools/field_compare.py`. Files:
`app/mod.rs`, `core/tests/support/covers.rs`, new `core/examples/field_screenshots.rs`,
new `core/tests/field_fixtures.rs`, `tools/field_compare.py`, `emulator/src/art_preview.rs`
(art for any screen). Acceptance: `a_menu`, `a_settings`, `a_devices` (dusk),
`a_settings_240` match at 3x; 666 variant composes with no key leak; idle Split
unchanged. Deps: C2a, C2b. Parallel: C3.

**H2 Home top block.** Scope: new status face top: label row, hero number,
horizontal meter (shared `render/meter.rs`), volume in place, muted/zero/fallback/
idle/voice/no-link states, PaintPlan regions per section 5.2; retire the vertical
meter, banner and alignment-grid constants from `hero.rs`. Files: `render/hero.rs`
(rewrite the top half), new `render/meter.rs`, `render/home.rs`. Acceptance: matches
`a_home` top 130 rows, `a_volume`, `a_home_muted`, `a_home_nolink`, `a_home_240`;
fixtures for aptX/aptX HD label rows; meter tick damages <= 10 rows, bitrate change
<= 52. Deps: G1, C3. Parallel: W1, W2, A1.

**H3 Home track card.** Scope: card lift + hairline, thumbnail, title/artist,
progress, play/pause/no-PCM icons, times; no track = no card. Files:
`render/hero.rs` (card), `render/home.rs`. Acceptance: matches `a_home`,
`a_home_paused`, `a_home_240`; progress tick damages the card's progress band only.
Deps: H2. Parallel: W1, W2, A1.

**H4 Home fault panel.** Scope: alert lift panel replacing the card while faults show,
3 rows + overflow, recent tier at 60%, X = `why?`; retire the old strip code and the
`*_DIM` tokens. Files: `render/hero.rs`, `render/fault_glyph.rs`, `render/home.rs`.
Acceptance: matches `a_home_fault`; existing fault-strip tests re-expressed (tier,
ordering, overflow, retire timing). Deps: H3. Parallel: A2.

**W1 Wizard.** Scope: section 7 wizard. Files: `render/wizard.rs`. Acceptance:
matches `a_connect`, `a_failed`; scanning matches `a_pair`. Deps: G1, C3. Parallel:
H2, H3, W2, A1.

**W2 Confirm dialog and MessageView.** Scope: section 7 confirm (A destructive, B
keep) and message restyle. Files: `render/confirm.rs`, `render/message.rs`, callers
of `ConfirmView` in `app/screens/{devices,device_page,effects}.rs` (button wiring
only). Acceptance: matches `a_confirm`; destructive action still needs two
deliberate presses from the device page; knob crawl green. Deps: G1, C3. Parallel:
H2, H3, W1, A1.

**A1 Compositor art features.** Scope: per-row keep as a 0..256 multiplier (smooth
scrim), rounded art corners and the tile ring composed in the compositor, art-key
sampling in `sample565`. Files: `render/art_layer.rs`, `render/backdrop.rs`,
`render/canvas.rs`. Acceptance: sampler == compose inside the art rect for Cover
and Split on both paths; corners and ring bit-identical across 565 and 666 at 565
precision. Deps: G1. Parallel: H2, H3, W1, W2.

**A2 Album views restyle.** Scope: Cover and Split per section 7 on Canvas, shared
meter, chip, progress, status bar to the C1 status line style. Files:
`render/idle_art.rs`, `render/idle_view.rs`, `render/idle_bar.rs`. Acceptance:
matches `a_cover`, `a_cover_kiln`, `a_split`, `a_split_kiln`, `a_split_paper`,
`a_split_240`; idle fixtures regenerated incl. 666. Deps: A1, H2. Parallel: H4.

**P1 240 pass, sweep and retire.** Scope: every `*_240` mock checked; remaining
screens (why page, effects list, LDAC quality picker, settings root) visually
consistent; delete `palette::*` remnants, u8g2 font roles, `draw_selection`, the
vertical meter tables; drop `u8g2-fonts` if unused and report the flash delta.
Files: wide but deletion-only plus stragglers. Acceptance: no `u8g2_fonts` use (or a
listed reason), every fixture set regenerated and reviewed with the compare sheet.
Deps: H4, W1, W2, A2. Parallel: none.

**P2 Hardware proof (Tess).** Scope: flash both boards; webcam per key screen;
measure on hardware under real LDAC: dirty rows per frame on Home (target < 60),
render and blit times, compose time on 666, resync drops vs main, by-ear check.
Acceptance: numbers in the bead; then close `pico-link-yn5i.2` and `pico-link-4ny`
if met. Deps: P1.

Order and waves: {F1, H1, F4} -> F2 -> F3 -> F5 -> C1 -> {C2a, C2b} -> {C3, G1}
-> {H2, W1, W2, A1} -> {H3} -> {H4, A2} -> P1 -> P2. 20 beads.

---

## 11. Hacks to retire (not ported forward)

- `Screen` unioning all changes into one rect (a full-height scan for a two-row focus
  move). Replaced by band damage.
- `damage_hint` + `damage_region_key` complement-key pairing (prose-only invariant).
  Replaced by PaintPlan.
- The vertical 174 px OUT meter and its absolute-y grid (`HERO_MIN_HEIGHT`,
  `NAME_BAND_HEIGHT`, `METER_STRIP_WIDTH`), the row-colour `STATUS_*_DIM` tokens, the
  fixed `BITRATE_SLOT_WIDTH` anti-jitter slot (bands are cleared now).
- `Keep` as power-of-two shifts (banded scrim). Replaced by a multiplier.
- `idle_field` living only in Split and dying on view change.
- Title-bar and rail boxes/dividers; the `SELECTION_ACCENT_WIDTH` bar.
- `FontColor::Transparent` 1-bit text and per-site `text_width`/`truncate` copies in
  five files: one `Face` API.

## 12. Risks and open questions

1. **Y binding.** Settling rt4x as the mock shows moves Y from the device page
   (`pico-link-hr30`, an Andreas ruling) to the menu face. If Andreas wants Y to stay
   the device page, the alternative fix is A labelled `menu`; H1 is the only bead
   affected.
2. **Contrast of 50% ink on selected rows** (3.3:1) is the mock's choice; flag to Uma.
3. **666 SPI cost:** field on means every blitted row is 18-bit. Fine for partial
   repaints; a scroll or track change costs ~25 ms on the custom board. P2 measures.
4. **Row pitch changes** (29/42) change how many rows fit, which moves scrolling in
   tests that assume a visible count; C2a/C2b own those test updates.
5. **F2 is a serial point** touching 24 files; dispatch it with nothing else in
   flight, and F3 right after.
6. **Pillow/FreeType drift:** re-baking with other versions changes glyphs; the
   manifest records versions and the golden test catches drift.
7. **The custom board's panel** is unverified on hardware per CLAUDE.md; P2 needs it
   fitted for the 666 proof.
