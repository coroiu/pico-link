# Two panel faces: 240x240 and 320x240 with one layout model

**Date:** 2026-12-06
**Author:** Fern (fe-architect)
**Bead:** `pico-link-24wp.3` (epic `pico-link-24wp`, blocks `pico-link-24wp.5`)
**ADR:** [2026-12-06 pin-and-stretch for panel faces](../decisions/2026-12-06-panel-faces-pin-and-stretch.md),
which extends ADR 2026-08-11 (fixed chrome regions + linear stacks). It does not reopen it.
**Inputs:** `.planning/design/2026-12-06-now-playing-ui.md` sections 1.6, 2.4, 2.5, 3.1, 5;
pico-link-hw ADR `2026-11-15-display-panel-crystalfontz-cfaf240320a0.md`; bead `pico-link-jcy7`.

Terminology: **panel face** means panel size (240x240 Waveshare, 320x240 custom
board). That is not the same thing as Home's status face and menu face. Code
never gets a `Face` type (section 2), so the two meanings never meet in an
identifier.

---

## 1. What the code already does (verified 2026-12-06, main `d5defa7`)

Most of this work is already done. The render pipeline is runtime-sized
from end to end:

| Layer | Fact | Ref |
|---|---|---|
| FFI | `pl_ui_create(width, height)` takes both sizes at runtime and validates them | `ui-ffi/src/lib.rs:394-408` |
| App | `App::new(width, height)` allocates `FrameBuffer565::new(width, height)` | `core/src/app/mod.rs:398` |
| Framebuffer | Runtime `Vec`. A test checks that the resolution is a runtime parameter | `framebuffer.rs:87`, `:363` |
| Chrome | `Navigator` calls `compute_chrome(fb.size())` every frame. Title 16 high, rail 34 wide carved off the button edge, content gets everything else | `navigator.rs:401`, `chrome.rs` |
| Widgets | Lists, menus, fields, confirm, message and wizard position by `row_rect.size.width - margin` or by area centre. No panel literals | `list.rs:601,636`, `menu.rs:356-357`, `fields.rs:752-754`, `wizard.rs:146` |
| Hero | Lays out with `carve_edge`: the name band comes off the top and the 48px meter strip comes off `PANEL.button_edge()`. `hero_body` takes the rest. The banner, stat line and fault divider all size from `hero_body.size.width` | `hero.rs:808-811`, `:1005-1009`, `:1043`, `:1079` |
| Emulator | Two consts, `WIDTH`/`HEIGHT = 240` | `emulator/src/main.rs:43-44` |
| Firmware | `ST7789_WIDTH`/`HEIGHT 240` in the driver header, used by `main.c:100-101` (`pl_ui_create`) and by `st7789.c` clear/blit/window | `firmware/src/st7789.h:25-26` |

So `App::new(320, 240)` already renders a sensible Home: the rail stays 34px on
the right, the meter strip stays 48px inboard of it, and `hero_body` grows from
158 to 238px. This is exactly section 1.6 of the now-playing design. Section 4
lists the exceptions.

Uma's proposal (pin to edge, stretch, width-conditional compositions, no
virtual pixels) is therefore the model the code is already half-built on. This
design confirms it, names the rules, and closes the gaps.

## 2. Decision: no face descriptor. The widget's `area` is the only layout input

**Choice: widgets learn the face from their `area` (and from `measure`'s
`constraints`), never from `RenderCtx` and never from a global.**

Why not `RenderCtx` (ADR 2026-08-31):
- `RenderCtx` holds **frame-scoped** facts: the frame's instant and its damage
  rect. Each can change from one frame to the next, and all widgets must see the
  same value within a frame. Panel size never changes during a boot. Putting it
  there would mix a device constant into a per-frame value, and every test that
  builds `RenderCtx::at(..)` would also need to make up a panel size.
- A face descriptor would **duplicate information the area already has**, and
  the copy could disagree with it. A widget that read `ctx.panel().width` would
  be laying out against the panel, not against the space it was actually given.
  That is the absolute-coordinate coupling hero.rs already has to explain in
  comments ("abs y minus 16"). With area-only layout, the same widget is
  correct in a full-screen view, in the chrome content region, or inside a
  future split, without edits.
- `measure(constraints, ctx)` already gets the width it may use, so the
  information reaches the place that needs it without a new channel.

Why not a global `const PANEL_SIZE` or a cargo feature per face: there are two
boards today, the emulator must switch at runtime (section 6), and
`framebuffer.rs`'s module doc already forbids size literals in widgets.

**The one legitimate non-render consumer** is the app telling the helper what
art size to send (now-playing 3.1: Cover is 240x240 or 320x240). The app reads
it as data, `App::panel_size() -> Size` (from `self.framebuffer.size()`), and
never as a layout branch. The rule: **the app layer may report the panel size
over a protocol, but it must not branch screen construction on it.**

`PANEL` (`core/src/panel.rs`, orientation: which edge the buttons are on) stays
a compile-time const. Both boards have their buttons on the right (custom
board: knob on the left, A/B/X/Y diamond on the right, pico-link-hw README
`pilink-4qc`). Orientation and size are independent, and neither becomes part
of the other.

## 3. The layout rules (what the ADR makes binding)

1. **Vertical grid is fixed, horizontal is pin-and-stretch.** Both faces have 240
   rows, so every y constant stays an absolute, area-relative constant. Every x
   position is either **pinned** to an edge of the widget's own area (fixed px
   offset from left, from right, or from `PANEL.button_edge()`), or it
   **stretches** (a width or budget computed as `area.width - pinned stuff`).
   There are no proportional (percentage) positions and no virtual pixels. Bitmap
   fonts (u8g2 helv*) and art cannot scale by 1.33x, so scaled coordinates would
   put fixed-size glyphs at fractional positions.
2. **Fixed-size things stay fixed:** title bar 16, rail 34, meter strip 48 (12+12+4+12+8),
   12px margins, the 4 < 8 < 12 gap rhythm, glyph sizes, the 160x160 art.
   Extra width goes to the stretch element. Nothing is stretched just to
   fill space (now-playing 1.6, last bullet).
3. **Width-conditional compositions** (section 5) choose a composition by
   comparing the widget's own area width with a **threshold derived from the
   composition's own parts** (a const expression), never with a panel literal.
4. **Width budgets for text are resolved at render time against the real area**,
   not chosen in the app layer against a hardcoded worst case (section 4.3).
5. **Supported envelope:** content heights of exactly 224 (240-row panels with
   the 16px title bar), content widths from 206 (240 face) upward. A face outside
   that envelope (a different height, or narrower than 240) is a **new design
   pass**, not a configuration. Hero enforces this with a documented minimum
   (section 4.1) and the golden tests cover exactly the supported faces.
   Narrower faces are hard because every measured string budget (banner 134px,
   device name, "Sony WH-1000XM5" 144px) was measured at 240. Wider faces are
   free because budgets only grow.

## 4. Hero and friends: which constants stay, which become derived

### 4.1 hero.rs

**Stay as they are** (vertical grid or fixed-size parts, valid for any 240-row
face): `TOP_PADDING` 12, `GAP_NAME_TO_HERO` 12, `HERO_SLOT_HEIGHT` 32,
`GAP_HERO_TO_BITRATE` 4, `BANNER_HEIGHT` 20, `BANNER_TOP` 100, `STAT_TOP` 128,
`NAME_BAND_HEIGHT` (derived already), `FAULT_DIVIDER_Y` 158, `FAULT_ROW_HEIGHT` 12,
`FAULT_ROW_TOP` [200,188,176,164], `FAULT_ROW_CAP` 4, the 24wp.4 track constants
(`TRACK_*_TOP`, `STAT_TOP_WITH_TRACK` 144), `METER_STRIP_WIDTH` 48 and its parts
(`LEAD_GAP`, `TRAIL_GAP`, `CHANNEL_WIDTH`, `CHANNEL_GAP`), `METER_BLOCK_BOTTOM_INSET`
10, `theme::VERTICAL_METER_GLYPH_HEIGHT` 174. These are **left-pinned** offsets
inside `hero_body`: `LEFT_MARGIN` 12, `FAULT_GLYPH_X` 12, `FAULT_NAME_X` 24,
`BANNER_TEXT_INSET` 12. `BITRATE_SLOT_WIDTH` 120 also stays: it is a left-aligned
anti-jitter clear slot, it fits both faces, and stretching it would only clear
more background.

**Become derived (right-pinned):**

| Constant | Today | Becomes | 240 value | 320 value |
|---|---|---|---|---|
| `FAULT_COUNT_RIGHT_X` | 145 (absolute, relative to hero_body left) | `text_right_rule(hero_body) - 1` | 145 | 225 |
| (new) text right rule | implied by 158-12 | `fn text_right_rule(body: Rectangle) -> i32 { body.size.width as i32 - RIGHT_MARGIN }` (hero_body-relative, exclusive) | 146 | 226 |

That is the **only** hero geometry constant that assumed the 240 face. It makes
the fault count stay at x145 on 320x240, 80px left of the column the design wants
(x225, now-playing 1.6 "Fault count right rule follows the text rule"). Ruby
must confirm 145 == 158 - 12 - 1 with the existing goldens, which stay
byte-identical. The 24wp.4 track block (title budget, progress bar end) must use
`text_right_rule`, not new literals. 24wp.4 depends on this helper.

**Add a guard:** `const HERO_MIN_HEIGHT: u32 = NAME_BAND_HEIGHT + VERTICAL_METER_GLYPH_HEIGHT
+ METER_BLOCK_BOTTOM_INSET` (= 224). Add a `debug_assert!(area.size.height >= HERO_MIN_HEIGHT)` in
`render`, with a doc comment pointing at rule 5. Release builds keep clipping
as they do today. This is how a future third face that changes height fails
loudly in tests instead of silently overlapping rows.

### 4.2 Meter, rail, fault strip: where the 80 columns go

- **Meter:** pinned. Same 48px strip, same channel widths, same 174px height. It
  stays next to the rail, so on 320x240 it is still at the button edge. The
  wider gap between text and meter is empty space by design (now-playing 1.6).
  Widening the channels would change the gap rhythm and make the meter look
  louder than on the 240 face. That is a UX call, and Uma has made it.
- **Rail:** pinned. 34px, same slot math (`rail.rs` sizes from `rail.size`).
  Nothing changes. Open UX item for the custom board: its buttons are a
  **diamond** (Y top, X left, B right, A bottom), not the Waveshare's column, so
  the rail's top-to-bottom A/B/X/Y order may not match where the buttons are.
  That is `PANEL.slot_order` territory and goes to Uma. Not in this design.
- **Fault strip:** names stay at x24. The count follows the text right rule
  (section 4.1). The divider already spans `hero_body.size.width`. Same 4 rows.
  Pre-existing and not caused by two faces: the fault name is not truncated
  against the count column. The 320 face makes that safer, not worse.
- **Banner, stat line, device name, track block:** already stretch (or will via
  `text_right_rule`). Budgets grow 134 -> 214 (banner), 182 -> 262 (name),
  122 -> 202 (track title).

### 4.3 App-layer width budgets (hack to retire, low priority)

`app/screens/device_page.rs:88` `DEVICE_PAGE_ADAPTIVE_VALUE_BUDGET_PX = 182` and
`app/screens/effects.rs:467` `BAND_ROW_VALUE_BUDGET_PX = 182` pick a text form
(and in effects, a font) **in the app layer, at screen-build time, against
206 - 2x12 hardcoded**. On the 320 face they still fit (budgets only grow), but
they shorten text that would fit. That is not a correctness bug, but it is
layout logic sitting in the wrong layer.

Fix: `fields.rs` rows take an ordered `ValueVariants` (preferred first;
each variant is `(String, ValueFont)`), and the row picks the first that fits its
**real** value column at render time. The paint key folds all variants, which is
deterministic, so damage stays correct. The app builds the list and no longer
measures anything. On 240 the chosen variant must be the same as today. The
device-page and effects fixtures prove that.

## 5. Width-conditional compositions: the contract

Uma narrowed the need. Home spends the extra width by stretching. Only the
fullscreen now-playing view (24wp.5) composes differently per face: Split puts
art above text on 240 and art beside text on 320, and Cover has 320 background
art. That is **one** widget with **two** compositions. It does not justify a
general "slot visible if width >= N" framework, and ADR 2026-08-11 forbids
growing one.

**Convention (no new framework type):**

```rust
// In the widget's module. The threshold is built from the parts, never `== 320`.
const SPLIT_SIDE_BY_SIDE_MIN_WIDTH: u32 =
    MARGIN + ART_SIZE + ART_TEXT_GAP + SPLIT_TEXT_MIN_WIDTH + MARGIN; // 12+160+16+120+12 = 320

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SplitComposition { Stacked, SideBySide }

fn composition_for(area: Rectangle) -> SplitComposition {
    if area.size.width >= SPLIT_SIDE_BY_SIDE_MIN_WIDTH { SplitComposition::SideBySide }
    else { SplitComposition::Stacked }
}
```

Rules:
- The **same function** is used by `render`, `damage_hint` and `measure` (the
  `meter_footprint` pattern in hero.rs:641: one source for geometry, so render
  and damage can never disagree).
- The composition is a pure function of `area`, and `area` is fixed for a boot,
  so it does not need to be folded into the paint key. Tests must render **both**
  compositions, by building the widget against a 206/240-wide and a 320-wide
  area, independent of any panel.
- Text inside a composition follows rule 4 (resolve against the real column).
- If a second widget ever needs this, and only then, extract a 5-line
  `fn pick<T: Copy>(width: u32, options: &[(u32, T)]) -> T` into `chrome.rs`.
  Not before.

The art size the helper is asked for (now-playing 3.1) comes from
`App::panel_size()` and the chosen style, not from the composition enum. The
composition decides where art goes. The panel decides what size Cover art is.

## 6. Framebuffer, surface, FFI, firmware

- **Rust: stays runtime-sized.** `FrameBuffer565<const W, const H>` was considered
  and rejected. It would put generics on every widget and every test helper, it
  would not let the emulator switch faces at runtime, and runtime sizing costs
  nothing measurable (it is already runtime, and stride is read per blit).
- **`DisplaySurface`/FFI: no signature change.** `pl_ui_create(w, h)` and the
  damage-rect stride (`ui-ffi/src/lib.rs:896`) already carry size. ABI is
  unchanged, so no FFI version bump.
- **Firmware: per-board compile-time geometry in `board.h`.** Each board is its own
  build (`-DPICO_BOARD`), so C constants per board are correct:
  `PL_BOARD_LCD_WIDTH`, `PL_BOARD_LCD_HEIGHT`, `PL_BOARD_LCD_MADCTL`,
  `PL_BOARD_LCD_INVERT`, `PL_BOARD_LCD_X_OFFSET`/`Y_OFFSET`. `st7789.h`
  `ST7789_WIDTH/HEIGHT` become aliases of these (or are removed), and
  `main.c:100-101` passes them to `pl_ui_create`. Waveshare values stay exactly
  as today (240, 240, 0x60, on, 0, 0). The custom board gets 320, 240, and
  MADCTL/inversion from `pico-link-jcy7`'s bench results (0xA0 for the bench
  mounting, RGB, INVON. The final mounting value is still open).
- **Rust heap is the real risk.** `ui-ffi/src/lib.rs:157` has a fixed
  `HEAP_SIZE = 192 KiB`. The 240 framebuffer takes 115,200 B of that, leaving
  ~77 KiB for everything else. At 320x240 the framebuffer takes 153,600 B,
  leaving **~38 KiB**, which halves the headroom for screens, strings, the fault
  log and preset store. The heap must be sized per board as
  `FB bytes + today's non-FB headroom`. The **mechanism is Ada's call** (it
  is the FFI/memory seam): either a build-time constant from CMake into ui-ffi,
  or a C-owned arena passed in before `pl_ui_create`. My recommendation is the
  C-owned arena sized in `board.h`, because then all board geometry stays in
  one file. Measure the current heap high-water first (24wp.2's allocator work
  is the natural place). The custom board has no CYW43/BTstack today, so its
  SRAM has room for the extra 38 KiB. Keep the framebuffer in SRAM, not PSRAM,
  because the blit runs in the hot path (bead `pico-link-ary`).

## 7. Emulator and golden screenshots

- **Emulator:** replace the `WIDTH`/`HEIGHT` consts with `--panel 240x240|320x240`
  (default 240x240). It applies to windowed, headless `--dump-png` and the HTTP
  screenshot path. Window scale stays the same.
- **Goldens:** `core/tests/home_screenshot_fixtures.rs` already does a
  byte-compare of `home-screenshots/*.png` against a fresh render in plain
  `cargo test`. Change `home_fixtures::generate(out_dir)` to
  `generate(out_dir, Size)`. The 240 set **stays at its current paths** so it is
  provably unchanged. The 320 set goes to `home-screenshots/320x240/`. Do the
  same for `fixtures/fault-strip/` and for the menu face (`pico-link-xlb3`,
  which has no golden at all today).
- **CI does not run `cargo test` at all** (`.github/workflows/firmware.yml` and
  `web-pages.yml` contain no `cargo test` step, checked). So "both faces in CI"
  first needs a host test job: `cargo test --workspace` on ubuntu. That job
  is valuable on its own. The firmware matrix already builds `pico-link-hw`,
  which catches the C geometry plumbing at compile time.
- Verification discipline still applies: inspect the 320 goldens **at zoom**
  before blessing them, and check them against the now-playing round-3 mocks
  (`np3-home-track-320x240.png`, `-faults-`, `-banner-`).

## 8. Migration order (the 240 face stays byte-identical at every step)

Each step is one bead. Every step ends with the existing 240 goldens byte-identical.

| # | Bead (proposed title) | Owner | Depends on | 240 proof |
|---|---|---|---|---|
| L1 | Hero: derive the fault-count/text right rule from `hero_body`; add `text_right_rule()` and `HERO_MIN_HEIGHT` guard; unit tests rendering Home at 206 and 286 content width | Ruby | - | home + fault-strip goldens unchanged |
| L2 | Two-face goldens: `generate(out_dir, Size)`, `home-screenshots/320x240/`, fault-strip at 320, menu-face golden at both sizes (absorbs `pico-link-xlb3`) | Ruby (Tess verifies at zoom) | L1 | 240 files untouched in the diff |
| L3 | CI: host job running `cargo test --workspace` | Tess / Ruby | - (more valuable after L2) | n/a |
| L4 | Emulator `--panel WxH` flag for windowed, headless and HTTP | Ruby | - | default run unchanged |
| L5 | Firmware: per-board LCD geometry in `board.h`; `st7789.c`/`main.c` read it; Waveshare values unchanged | Ruby | - (coordinate with `pico-link-jcy7`) | Waveshare `.uf2` behaviour unchanged; hw matrix builds |
| L6 | Rust heap sized per board (Ada picks mechanism; measure high-water first) | Ada design, then Ruby | L5; relates `pico-link-24wp.2` | Waveshare heap unchanged |
| L7 | `fields.rs` `ValueVariants`: resolve value-text degrade at render; delete the two 182px app-layer budgets | Ruby | L2 (for 320 device-page/effects check) | device-page/effects renders unchanged |

Existing beads that pick up this contract:
- `pico-link-24wp.4` (Home track block) **depends on L1** and uses `text_right_rule`
  for title budget and bar end. Its goldens must land at both faces (L2).
- `pico-link-24wp.5` (idle view) uses section 5's composition convention. It
  needs L2 and L4 to be testable at 320.
- `pico-link-jcy7` (panel bring-up) should land after or with L5, so the panel
  driver reads geometry from `board.h` instead of adding a second set of constants.
  Running the 320 UI on hardware needs L5 + L6 + jcy7.

P2 for L1, L2, L4, L5, L6 (they gate milestone G at 320). P3 for L7. L3 is P2
because without it every golden above is only enforced when someone runs tests
locally.

## 9. Hacks to retire (and things that are not hacks)

Retire:
- `FAULT_COUNT_RIGHT_X = 145`: an absolute x that assumed hero_body was 158 wide (L1).
- The 182px app-layer budgets in `device_page.rs` and `effects.rs` (L7).
- `ST7789_WIDTH/HEIGHT 240` in the generic driver header (L5).
- `emulator/src/main.rs` `WIDTH`/`HEIGHT` consts (L4).
- The fixed 192 KiB heap, sized for one panel (L6).

Explicitly **not** hacks (do not "fix" them into proportions):
- The absolute y grid in hero.rs. It is measured against real font ink, and
  both faces share it.
- The 48px meter strip and the 34px rail. Pinned by design.
- `BITRATE_SLOT_WIDTH` 120.

## 10. Open questions

- **For Andreas:** percentage or virtual-pixel layout is **rejected**. Is that
  acceptable? Bitmap fonts and 160x160 art cannot land on 1.33x-scaled
  coordinates, and the code already pins and stretches. Recommend: accept.
- **For Andreas:** should the supported envelope be "240-row panels only", with
  any other height counted as a new design pass (rule 5)? Recommend: yes. The
  alternative is a per-height vertical grid built now for a panel nobody has.
- **For Ada:** heap mechanism (section 6). Recommend the C-owned arena sized in
  `board.h`.
- **For Uma:** custom-board rail order against the A/B/X/Y **diamond** (section 4.2).
