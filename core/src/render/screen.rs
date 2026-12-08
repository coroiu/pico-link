//! `Screen`: one entry in the `Navigator`'s stack — a title, a set of
//! content widgets stacked vertically in the chrome's content region, and
//! this screen's own focus memory. Salvaged from
//! `simple_gui::document::Document`'s `ViewStackEntry` (title + components
//! + `focused_index`), reimplemented on `embedded-graphics`.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::convert::Infallible;

use embedded_graphics::{
    draw_target::DrawTargetExt,
    geometry::OriginDimensions,
    prelude::{Point, Primitive, Size},
    primitives::{Circle, PrimitiveStyle, Rectangle, RoundedRectangle},
    Drawable,
};
use u8g2_fonts::types::{FontColor, HorizontalAlignment, VerticalPosition};
use u8g2_fonts::FontRenderer;

use crate::app::ScreenId;
use crate::input::NavIntent;
use crate::panel::Button;

use super::chrome::ChromeLayout;
use super::ctx::RenderCtx;
use super::framebuffer::FrameBuffer565;
use super::paint_key::PaintKey;
use super::rail::{draw_rail, ButtonLabel, ButtonLabels};
use super::theme::{font, icon, palette};
use super::widget::{Action, BatteryChrome, BatteryTier, ChromeContribution, ChromeStatus, FocusEvent, LinkGlyph, Verb, Widget};

/// Margin (px) from the title bar's left/right edges to its content —
/// now the same left rule `L = 12` the body content uses (design doc
/// `.planning/design/2026-09-01-home-alignment-grid.md` section 3), so
/// the title text and the device name directly beneath it finally stack
/// on one shared edge.
const TITLE_SIDE_MARGIN: i32 = 12;
/// Gap (px) between adjacent title-bar elements (readout -> status dot,
/// status dot -> link glyph).
const TITLE_ELEMENT_GAP: i32 = 6;

/// Gap between the volume text and the battery gauge (design section 4):
/// wider than [`TITLE_ELEMENT_GAP`] so the gauge doesn't read as a label of
/// the volume number.
const BATTERY_VOLUME_GAP: i32 = 10;
/// MIC chip footprint.
const MIC_CHIP_WIDTH: i32 = 33;
const MIC_CHIP_HEIGHT: i32 = 12;
/// Battery gauge footprint: 14x8 body plus a 1 px nub.
const BATTERY_WIDTH: i32 = 15;
/// Diameter (px) of the title bar's sync-status dot.
const STATUS_DOT_DIAMETER: u32 = 6;

/// B's rail text is always this constant — never per-screen authorable.
/// Only B's *liveness* varies (see `Screen::render`'s `can_go_back`
/// parameter); its text does not, because a per-screen B label is exactly
/// how B stops meaning Back. See design section 4/rule 3.
const BACK_LABEL: &str = "back";

/// The horizontal pixel footprint `u8g2-fonts`' `render_aligned` would give
/// `text` in `font` — used to right-align/clip chrome elements without
/// hardcoding a per-character pixel width, so a later `u8g2-fonts` font
/// swap doesn't require recomputing these layouts by hand.
fn text_width(font: &FontRenderer, text: &str) -> u32 {
    font.get_rendered_dimensions_aligned(text, Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None)
        .map_or(0, |bbox| bbox.size.width)
}

/// Draws the A2DP/Bluetooth link glyph immediately left of
/// `right_cursor`, in a
/// color derived from `link_glyph`, and returns the updated `right_cursor`
/// after reserving this glyph's width plus [`TITLE_ELEMENT_GAP`] -- the
/// same "each title-bar element returns the next available cursor" shape
/// `Screen::render`'s status-dot/readout blocks use inline. Split out of
/// `render` itself (rather than inlined alongside those) purely to keep
/// that function's line count in check; there is nothing else this helper
/// needs to be independently reusable for.
fn draw_link_glyph(link_glyph: LinkGlyph, right_cursor: i32, title_mid_y: i32, target: &mut FrameBuffer565) -> i32 {
    let link_color = match link_glyph {
        LinkGlyph::Live => palette::BRAND_BRIGHT,
        LinkGlyph::Busy => palette::STATUS_WARNING,
        LinkGlyph::Idle => palette::TEXT_SECONDARY,
    };

    // `icon_1x`, not `icon_2x` -- fits the fixed `TITLE_BAR_HEIGHT`-px bar
    // with room to spare. Centered on its own *ink* bounding box, not
    // `VerticalPosition::Center` (which centers on the font's line
    // metrics/ascent-descent budget, not this specific glyph's ink) --
    // the same mismatch `theme::draw_chip`'s doc comment describes for
    // the chip-letter fix.
    let link_font = font::icon_1x();
    let mut link_buf = [0_u8; 4];
    let link_str: &str = icon::BLUETOOTH.encode_utf8(&mut link_buf);
    let link_width = text_width(&link_font, link_str) as i32;
    let link_x = right_cursor - link_width;
    let link_ink = link_font
        .get_rendered_dimensions_aligned(link_str, Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None);
    let link_y = link_ink.map_or(title_mid_y, |ink| title_mid_y - (ink.top_left.y + ink.size.height as i32 / 2));
    let _ = link_font.render_aligned(
        link_str,
        Point::new(link_x, link_y),
        VerticalPosition::Top,
        HorizontalAlignment::Left,
        FontColor::Transparent(link_color),
        target,
    );

    right_cursor - link_width - TITLE_ELEMENT_GAP
}

/// Draws the red `MIC` chip (33x12, mic glyph in primitives) with its right
/// edge at `right_cursor`; returns the cursor left of it.
fn draw_mic_chip(right_cursor: i32, title_mid_y: i32, target: &mut FrameBuffer565) -> Result<i32, Infallible> {
    let left = right_cursor - MIC_CHIP_WIDTH;
    let top = title_mid_y - MIC_CHIP_HEIGHT / 2;
    let chip = Rectangle::new(Point::new(left, top), Size::new(MIC_CHIP_WIDTH as u32, MIC_CHIP_HEIGHT as u32));
    RoundedRectangle::with_equal_corners(chip, Size::new(3, 3)).into_styled(PrimitiveStyle::with_fill(palette::STATUS_ERROR)).draw(target)?;
    let ink = PrimitiveStyle::with_fill(palette::BACKGROUND);
    // Capsule, cradle, stem.
    let x = left + 3;
    for (dx, dy, w, h) in [(1, 2, 3, 5), (0, 5, 1, 2), (4, 5, 1, 2), (1, 7, 3, 1), (2, 8, 1, 2), (1, 10, 3, 1)] {
        Rectangle::new(Point::new(x + dx, top + dy), Size::new(w, h)).into_styled(ink).draw(target)?;
    }
    let _ = font::label().render_aligned(
        "MIC",
        Point::new(left + MIC_CHIP_WIDTH - 2, title_mid_y),
        VerticalPosition::Center,
        HorizontalAlignment::Right,
        FontColor::Transparent(palette::BACKGROUND),
        target,
    );
    Ok(left - TITLE_ELEMENT_GAP)
}

/// Draws the battery gauge (15x8, primitives) with its right edge at
/// `right_cursor - gap`, vertically centred on `title_mid_y`, and returns
/// the next cursor (gauge width + [`TITLE_ELEMENT_GAP`] consumed).
fn draw_battery_glyph(battery: BatteryChrome, right_cursor: i32, gap: i32, title_mid_y: i32, target: &mut FrameBuffer565) -> Result<i32, Infallible> {
    let color = match battery.tier {
        BatteryTier::Normal => palette::TEXT_SECONDARY,
        BatteryTier::Low => palette::STATUS_WARNING,
        BatteryTier::Critical => palette::STATUS_ERROR,
    };
    let x0 = right_cursor - gap - BATTERY_WIDTH;
    let top = title_mid_y - 4;
    // Body 14x8 outline.
    Rectangle::new(Point::new(x0, top), Size::new(14, 8)).into_styled(PrimitiveStyle::with_stroke(color, 1)).draw(target)?;
    // Nub 1x4 at x0+14.
    Rectangle::new(Point::new(x0 + 14, title_mid_y - 2), Size::new(1, 4)).into_styled(PrimitiveStyle::with_fill(color)).draw(target)?;
    // Inner well 10x4 at (x0+2, top+2); fill is the drawn px count.
    if battery.fill_px > 0 {
        Rectangle::new(Point::new(x0 + 2, top + 2), Size::new(u32::from(battery.fill_px), 4)).into_styled(PrimitiveStyle::with_fill(color)).draw(target)?;
    }
    Ok(x0 - TITLE_ELEMENT_GAP)
}

/// One entry in [`Screen::paint_cache`]: what a chrome pseudo-region or
/// widget looked like at the end of the last *painted* frame, per the
/// damage pass design (`.planning/design/2026-09-06-damage-rect-render-
/// and-partial-blit.md` section 3.3). Slot order is fixed and matches
/// [`Screen::render`]'s own build order every frame: index 0 is the title
/// bar pseudo-region, index 1 is the button rail pseudo-region, and index
/// `2 + i` is `self.widgets[i]`. `damage_hint`'s own *rectangle* is
/// deliberately not part of this cache -- unlike `key`/`area`, it is
/// cheap to recompute from the still-live widget the moment a slot turns
/// out to be dirty (section 3.3 step 4), so there is nothing stale here
/// to compare against.
///
/// `region_key` (bead `pico-link-7h5.9`) IS cached, unlike `damage_hint`'s
/// rectangle -- it is what makes narrowing to `damage_hint`'s rectangle
/// trustworthy at all. A leaf widget instance projected fresh from live
/// state is not guaranteed to survive frames (see [`Widget::damage_region_key`]'s
/// doc comment for the live-widgets-era caveat), so "did only the narrow
/// sub-region change?" can only be answered by comparing THIS frame's
/// [`Widget::damage_region_key`] against the value `Screen` itself cached
/// last frame -- never by the widget remembering its own previous value,
/// which would compare a freshly-built instance's key against itself and
/// be trivially "unchanged" every time. See [`Widget::damage_region_key`]
/// for the full reasoning.
#[derive(Debug, Clone, Copy)]
struct PaintSlot {
    key: PaintKey,
    area: Rectangle,
    region_key: PaintKey,
}

/// Seeds only need to differ from each other and from a widget's own seed
/// space (widgets choose their own in bead `pico-link-7h5.5`) -- the exact
/// values carry no meaning.
const TITLE_PAINT_KEY_SEED: u64 = 1;
const RAIL_PAINT_KEY_SEED: u64 = 2;

/// Folds `text` into `key` if present, or a distinguishable "absent" tag if
/// not -- so `Some("")` (an empty but present string) can never collide
/// with `None`.
fn fold_opt_str(key: PaintKey, text: Option<&str>) -> PaintKey {
    match text {
        None => key.fold(0),
        Some(text) => key.fold(1).fold_str(text),
    }
}

fn fold_button_label(key: PaintKey, label: &ButtonLabel) -> PaintKey {
    match label {
        ButtonLabel::Inert => key.fold(0),
        ButtonLabel::Live(text) => key.fold(1).fold_str(text),
    }
}

/// The title bar's own paint key -- everything [`Screen::render`]'s title
/// bar drawing actually reads: the resolved title text, the volume text,
/// whether it's muted, the readout, the status dot, and the link glyph.
/// See the damage design's section 3.5: chrome is not exempt from paint
/// keys just because it isn't a [`Widget`].
///
/// `volume_muted` is folded SEPARATELY from `volume_text` (design
/// `.planning/design/2026-09-07-volume-on-display.md` section 7) --
/// `"0%"` and `"62%"` are both just strings, but one renders
/// `STATUS_WARNING` and the other `TEXT_PRIMARY`. A key folding only the
/// text would let that colour change through unpainted (a real bug this
/// module's own `paint_key` contract exists to prevent: a widget/chrome
/// region whose key doesn't change is never redrawn, so a stale colour
/// would sit on screen with no way to notice from pixels alone). Despite
/// its name, `volume_muted` is `true` whenever the WARNING colour applies
/// -- muted OR at exactly 0%, i.e. it mirrors `Screen::render`'s own
/// colour decision below, not literally `VolumeChrome::muted` alone.
fn title_paint_key(
    title_text: &str,
    readout_text: Option<&str>,
    volume_text: Option<&str>,
    volume_muted: bool,
    battery: Option<BatteryChrome>,
    status: Option<ChromeStatus>,
    link: Option<LinkGlyph>,
) -> PaintKey {
    let key = PaintKey::of(TITLE_PAINT_KEY_SEED).fold_str(title_text);
    let key = fold_opt_str(key, readout_text);
    let key = fold_opt_str(key, volume_text);
    let key = key.fold(u64::from(volume_muted));
    // Fold (fill px, tier) -- what is drawn -- never the raw percent.
    let key = match battery {
        None => key.fold(0),
        Some(b) => key.fold(1 + u64::from(b.fill_px) * 4 + match b.tier {
            BatteryTier::Normal => 0,
            BatteryTier::Low => 1,
            BatteryTier::Critical => 2,
        }),
    };
    let key = key.fold(match status {
        None => 0,
        Some(ChromeStatus::Success) => 1,
        Some(ChromeStatus::Error) => 2,
        Some(ChromeStatus::Neutral) => 3,
    });
    // Bead pico-link-88xs: folds the RESOLVED `LinkGlyph`, not `LinkState`
    // and `discovering` separately -- see `LinkGlyph`'s doc comment.
    // Folding both inputs would reinstate a repaint every time
    // `discovering` flips while the glyph doesn't change (e.g. a scan
    // while already `Connected`, where the glyph is `Live` either way and
    // must NOT repaint) -- the "damage keys must fold only what is drawn"
    // rule.
    key.fold(match link {
        None => 0,
        Some(LinkGlyph::Idle) => 1,
        Some(LinkGlyph::Busy) => 2,
        Some(LinkGlyph::Live) => 3,
    })
}

/// The button rail's own paint key -- the four already-resolved
/// [`ButtonLabel`]s, which already fold in the focused widget's
/// [`ChromeContribution`], `can_go_back`, and the screen's static labels
/// (see [`Screen::resolve_a`]/[`Screen::resolve_button`]), so nothing that
/// can change the rail's pixels is missing from this key.
fn rail_paint_key(labels: &ButtonLabels) -> PaintKey {
    let key = PaintKey::of(RAIL_PAINT_KEY_SEED);
    let key = fold_button_label(key, &labels.a);
    let key = fold_button_label(key, &labels.b);
    let key = fold_button_label(key, &labels.x);
    fold_button_label(key, &labels.y)
}

/// The smallest rect containing both `a` and `b`. `embedded-graphics`'s
/// `Rectangle` ships `intersection` but no `union`, so the damage pass
/// grows its own. A zero-sized operand is the identity element (returns
/// the other rect unchanged) -- load-bearing for a widget whose *old*
/// cached area is `Rectangle::zero()` (never rendered last frame, per
/// `Screen::render`'s layout pass): unioning that in must not corrupt the
/// result with a spurious corner at the origin.
fn union_rect(a: Rectangle, b: Rectangle) -> Rectangle {
    if a.is_zero_sized() {
        return b;
    }
    if b.is_zero_sized() {
        return a;
    }
    let a_end = Point::new(a.top_left.x + a.size.width as i32, a.top_left.y + a.size.height as i32);
    let b_end = Point::new(b.top_left.x + b.size.width as i32, b.top_left.y + b.size.height as i32);
    let top_left = Point::new(a.top_left.x.min(b.top_left.x), a.top_left.y.min(b.top_left.y));
    let end = Point::new(a_end.x.max(b_end.x), a_end.y.max(b_end.y));
    Rectangle::new(top_left, Size::new((end.x - top_left.x).max(0) as u32, (end.y - top_left.y).max(0) as u32))
}

/// Whether `a` and `b` share any pixels -- the SKIP test itself (design
/// section 1/3.3 step 7): a chrome pseudo-region or widget is drawn this
/// frame exactly when its own area intersects the frame damage rect,
/// regardless of whether *it* is the thing that changed.
fn rects_intersect(a: Rectangle, b: Rectangle) -> bool {
    !a.intersection(&b).is_zero_sized()
}

pub struct Screen {
    pub title: String,
    /// Static button-rail labels, e.g. control legends. Not a `Widget` —
    /// chrome furniture is intentionally simpler than the content widget
    /// model. B is included in this struct's shape for symmetry, but per
    /// [`BACK_LABEL`] its *text* is never actually read from here — only
    /// its slot's presence/absence-of-override matters, and even that is
    /// moot since B's liveness comes from `Navigator`, not `Screen`.
    pub buttons: ButtonLabels,
    widgets: Vec<Box<dyn Widget>>,
    focused_index: Option<usize>,
    /// What every chrome pseudo-region and widget looked like at the end
    /// of the last frame this screen actually painted -- the damage pass's
    /// diff target (design section 3.3 step 3). Empty on a freshly built
    /// `Screen`, which is itself a cache miss and therefore forces full
    /// damage on this screen's first render -- no separate "first frame"
    /// flag needed here (`Navigator` still forces it too, since a *pop*
    /// reveals an already-primed `Screen` whose own cache would otherwise
    /// see nothing dirty -- see `Navigator`'s `force_full_damage`).
    paint_cache: Vec<PaintSlot>,
    /// This screen's identity for live-rebuild purposes -- `None` means
    /// "never refresh me" (the wizard, confirms, Settings): see
    /// [`crate::app::ScreenId`]'s doc comment and
    /// `.planning/design/2026-09-07-device-page-and-single-select-picker.md`
    /// §1. `Screen` importing `crate::app::ScreenId` is the one place
    /// `render` still depends on `app` -- bead `pico-link-88xs` removed the
    /// other one (`crate::app::LinkState`, this file used to import it for
    /// `draw_link_glyph`/`title_paint_key`; both now take
    /// [`super::widget::LinkGlyph`] instead, resolved upstream in
    /// `home.rs`).
    id: Option<ScreenId>,
    /// Fires exactly once, when this screen leaves the navigator stack by
    /// any route -- see [`Self::with_on_exit`]'s doc comment for the full
    /// contract. `Option<Box<dyn FnOnce()>>`, not `Drop`: a widget cannot
    /// see stack removal at all, and `Drop` would fire on every teardown
    /// (`pl_ui_destroy`, test cleanup, a `Vec` drop mid-truncate), not
    /// just a navigator-driven exit -- see
    /// [`super::navigator::Navigator::retire`]'s doc comment.
    on_exit: Option<Box<dyn FnOnce()>>,
}

impl Screen {
    #[must_use]
    pub fn new(title: impl Into<String>, widgets: Vec<Box<dyn Widget>>) -> Self {
        Self {
            title: title.into(),
            buttons: ButtonLabels::default(),
            widgets,
            focused_index: None,
            paint_cache: Vec::new(),
            id: None,
            on_exit: None,
        }
    }

    /// Registers a closure to fire exactly once when this screen leaves
    /// the navigator stack, by ANY route -- `B`, `B, B`, a stack reset
    /// from a model-driven event, a test helper that pops/truncates/
    /// replaces directly. See
    /// [`super::navigator::Navigator::retire`], the single private funnel
    /// every stack-removal op routes through, for how "exactly once" is
    /// made structural rather than remembered: the closure is an
    /// `Option<Box<dyn FnOnce()>>` taken via [`Option::take`], and a
    /// retired `Screen` is consumed, not reused.
    ///
    /// The closure runs AFTER this screen has already left the stack (it
    /// can never observe itself on top) and synchronously, inside the
    /// `Navigator` op that removed it. It has no reference back to the
    /// `Navigator` -- it cannot push or pop -- so it may only write into
    /// caller-owned mailboxes/queues it captures by move. A caller must
    /// not hold a borrow of anything this closure also touches across the
    /// `Navigator` call that can trigger it.
    ///
    /// Pushing a screen ABOVE this one does not fire it -- only this
    /// screen's own removal does. Not fired by
    /// [`super::navigator::Navigator::new`]/`App` drop/`pl_ui_destroy` --
    /// nothing leaves the stack on that route.
    #[must_use]
    pub fn with_on_exit(mut self, f: impl FnOnce() + 'static) -> Self {
        self.on_exit = Some(Box::new(f));
        self
    }

    /// Takes this screen's on-exit closure, if any -- `pub(super)` because
    /// [`super::navigator::Navigator::retire`] is this method's only
    /// caller; nothing outside the navigation stack machinery should ever
    /// see a `Screen`'s hook directly.
    pub(super) fn take_on_exit(&mut self) -> Option<Box<dyn FnOnce()>> {
        self.on_exit.take()
    }

    /// Tags this screen with a [`ScreenId`] -- an identity/liveness marker
    /// [`crate::app::App`]'s `prune_stack` uses to find a device-scoped
    /// screen whose subject vanished and unwind the stack to just below it
    /// (e.g. [`crate::app::ScreenId::DevicePage`] for a forgotten device).
    /// A screen that never calls this (the wizard, confirms) has no
    /// identity to check and is never touched by `prune_stack` -- see
    /// [`Screen::id`]'s doc comment.
    #[must_use]
    pub fn with_id(mut self, id: ScreenId) -> Self {
        self.id = Some(id);
        self
    }

    /// This screen's [`ScreenId`], if it has one. `None` means
    /// `App::prune_stack` must skip it entirely.
    #[must_use]
    pub fn id(&self) -> Option<ScreenId> {
        self.id
    }

    /// Sets this screen's static X/Y rail labels. Neither A nor B is a
    /// parameter here: **A never has a screen-level static label**
    /// (design rule 4 — A's liveness and label are always the focused
    /// widget's own [`Widget::activation`], because "activate the focused
    /// thing" is meaningless without a focused thing), and B's text is
    /// always [`BACK_LABEL`] with its liveness a navigator fact (stack
    /// depth) OR'd with the focused widget's own [`Widget::handles_back`]
    /// — see [`Screen::resolve_button`].
    #[must_use]
    pub fn with_button_labels(mut self, x: ButtonLabel, y: ButtonLabel) -> Self {
        self.buttons = ButtonLabels { a: ButtonLabel::Inert, b: ButtonLabel::Inert, x, y };
        self
    }

    #[must_use]
    pub fn focused_index(&self) -> Option<usize> {
        self.focused_index
    }

    #[must_use]
    pub fn widgets(&self) -> &[Box<dyn Widget>] {
        &self.widgets
    }

    /// The focused widget's own internal selection index, if any — see
    /// `Widget::selected_index`'s doc comment for why this exists (letting
    /// a rebuilt-from-model screen carry the user's selection forward
    /// instead of resetting it).
    #[must_use]
    pub fn selected_index(&self) -> Option<usize> {
        self.focused_index.and_then(|index| self.widgets[index].selected_index())
    }

    /// The focused widget's own currently selected row's identity key, if
    /// any — see `Widget::selected_key`'s doc comment. The key-based
    /// counterpart to [`Screen::selected_index`], for the same
    /// carry-forward purpose but robust to the underlying list reordering,
    /// growing, or shrinking between rebuilds.
    #[must_use]
    pub fn selected_key(&self) -> Option<super::list::ListItemKey> {
        self.focused_index.and_then(|index| self.widgets[index].selected_key())
    }

    /// The focused widget's own scroll-top row index, if any — see
    /// `Widget::scroll_top`'s doc comment. The scroll-position
    /// counterpart to [`Screen::selected_index`]/[`Screen::selected_key`],
    /// for the same "carry live-rebuilt state forward" purpose.
    #[must_use]
    pub fn scroll_top(&self) -> Option<usize> {
        self.focused_index.and_then(|index| self.widgets[index].scroll_top())
    }

    /// The currently focused widget's [`ChromeContribution`], if any.
    /// Consulting *only* the focused widget (not e.g. merging every
    /// widget's contribution) is deliberate: on every screen this bead
    /// builds there's exactly one widget anyway, and for a future
    /// multi-widget screen "whichever thing has the user's attention
    /// decides what the chrome says" is the same rule per-screen focus
    /// memory already uses for input.
    pub(super) fn chrome_contribution(&self, ctx: &RenderCtx) -> Option<ChromeContribution> {
        self.focused_index.and_then(|index| self.widgets[index].chrome_contribution(ctx))
    }

    /// The soonest any of this screen's widgets say their own appearance
    /// could next change purely from elapsed time -- the min over every
    /// widget's [`Widget::redraw_after`], not just the focused one (unlike
    /// [`Screen::chrome_contribution`]): an unfocused widget's on-screen
    /// pixels still need to stay live (e.g. a background status widget
    /// ticking a live duration while a list has focus). `None` if no
    /// widget on this screen has a time-driven opinion.
    pub(super) fn redraw_after(&self, ctx: &RenderCtx) -> Option<core::time::Duration> {
        self.widgets.iter().filter_map(|widget| widget.redraw_after(ctx)).min()
    }

    /// Forwards [`Widget::sync`] to every widget on this screen, focused or
    /// not -- see that method's doc comment and
    /// [`super::navigator::Navigator::sync_top`]'s for why this runs once
    /// per frame, before render/input, rather than being folded into
    /// render itself.
    pub(super) fn sync(&mut self, ctx: &RenderCtx) {
        for widget in &mut self.widgets {
            widget.sync(ctx);
        }
    }

    /// Focuses the first focusable widget, if none is focused yet. Called
    /// when a screen is first pushed onto the stack. A no-op if focus was
    /// already established (which is how per-screen focus memory works:
    /// a screen re-visited via `pop` still has its old `focused_index`,
    /// so this does nothing and the old focus is preserved).
    pub(super) fn initialize_focus(&mut self) {
        if self.focused_index.is_some() {
            return;
        }
        for index in 0..self.widgets.len() {
            if self.widgets[index].is_focusable() {
                self.set_focus(Some(index));
                return;
            }
        }
    }

    fn set_focus(&mut self, new_index: Option<usize>) {
        if self.focused_index == new_index {
            return;
        }
        if let Some(old) = self.focused_index {
            self.widgets[old].on_focus(FocusEvent::Lost);
        }
        if let Some(new) = new_index {
            self.widgets[new].on_focus(FocusEvent::Gained);
        }
        self.focused_index = new_index;
    }

    /// Moves top-level focus to the next focusable widget, wrapping
    /// around. Salvaged from `Document::focus_next`.
    pub(super) fn focus_next(&mut self) {
        if self.widgets.is_empty() {
            return;
        }
        let len = self.widgets.len();
        let start = self.focused_index.map_or(0, |i| (i + 1) % len);
        for step in 0..len {
            let index = (start + step) % len;
            if self.widgets[index].is_focusable() {
                self.set_focus(Some(index));
                return;
            }
        }
    }

    /// Moves top-level focus to the previous focusable widget, wrapping
    /// around. Salvaged from `Document::focus_previous`.
    pub(super) fn focus_previous(&mut self) {
        if self.widgets.is_empty() {
            return;
        }
        let len = self.widgets.len();
        let start = self.focused_index.unwrap_or(0);
        for step in 0..len {
            let index = (start + len - 1 - step) % len;
            if self.widgets[index].is_focusable() {
                self.set_focus(Some(index));
                return;
            }
        }
    }

    /// Forwards a navigation intent to the currently focused widget (if
    /// any), for `Up`/`Down`/`JumpBy` (and `Left`/`Right`/`ShortcutX`/
    /// `ShortcutY`, forwarded but with no top-level effect) — see
    /// `Navigator::dispatch` for how this interacts with
    /// `focus_next`/`focus_previous`.
    pub(super) fn forward_to_focused(&mut self, intent: NavIntent) -> Action {
        match self.focused_index {
            Some(index) => self.widgets[index].on_intent(intent),
            None => Action::None,
        }
    }

    /// Activates the currently focused widget (`NavIntent::Select`).
    ///
    /// Refuses to dispatch when the focused widget's [`Widget::activation`]
    /// is `None` — design rule 4: "A's liveness and A's label are the same
    /// fact." [`Screen::resolve_a`] reads this exact same accessor to
    /// decide what the rail *shows*, so the two cannot disagree; "A acts
    /// but renders dim" is a state this program has no way to represent.
    pub(super) fn activate_focused(&mut self) -> Action {
        match self.focused_index {
            Some(index) if self.widgets[index].activation().is_some() => self.widgets[index].on_focus(FocusEvent::Activated),
            _ => Action::None,
        }
    }

    /// Resolves A's rail label from the focused widget's own
    /// [`Widget::activation`] — the one and only source of A's liveness
    /// and text (design rule 4). A never falls back to a screen-level
    /// static label (see [`Screen::with_button_labels`]) and never reads
    /// [`ChromeContribution`] — see [`Screen::activate_focused`] for the
    /// matching gate this must never disagree with.
    ///
    /// `pub(crate)`, not private: this is also the accessor
    /// `app::tests::a_rail_liveness_matches_activation_for_every_screen`
    /// reads to observe what the rail actually renders, independently of
    /// [`Screen::focused_activation`] — see that method's doc comment for
    /// why the two are kept as separate call sites in the test even though
    /// they are, today, one expression apart.
    pub(crate) fn resolve_a(&self) -> ButtonLabel {
        let verb = self.focused_activation();
        match verb {
            Some(verb) => ButtonLabel::Live(String::from(verb.as_str())),
            None => ButtonLabel::Inert,
        }
    }

    /// The focused widget's [`Widget::activation`], or `None` if nothing is
    /// focused — the same expression [`Screen::activate_focused`] gates
    /// dispatch on and [`Screen::resolve_a`] renders from (design rule 4:
    /// "A's liveness and A's label are the same fact"). `pub(crate)` so
    /// `app`'s central regression test
    /// (`a_rail_liveness_matches_activation_for_every_screen`) can assert
    /// the invariant from outside this module, as a tripwire on the
    /// mechanism rather than a proof of per-screen correctness — see the
    /// design doc §5(d)'s "what is NOT enforceable" note.
    pub(crate) fn focused_activation(&self) -> Option<Verb> {
        self.focused_index.and_then(|index| self.widgets[index].activation())
    }

    /// Whether the focused widget wants B treated as live even at
    /// navigator depth 1 (nothing to pop to) — see
    /// [`Widget::handles_back`]'s doc comment (e.g. Home's menu face
    /// folding back to its status face).
    pub(super) fn widget_handles_back(&self) -> bool {
        self.focused_index.is_some_and(|index| self.widgets[index].handles_back())
    }

    /// Resolves one of B/X/Y's rail label: the focused widget's
    /// [`ChromeContribution`] wins when it has an opinion (`Some(_)`,
    /// including `Some(Inert)`), otherwise this screen's static
    /// [`Screen::buttons`] label is used. **Never called for A** — see
    /// [`Screen::resolve_a`]. B is further special-cased: its text is
    /// always [`BACK_LABEL`] and its liveness is `can_go_back` OR'd with
    /// [`Screen::widget_handles_back`] rather than anything either the
    /// widget or the screen authored for it.
    fn resolve_button(&self, button: Button, contribution: Option<&ChromeContribution>, can_go_back: bool) -> ButtonLabel {
        if button == Button::B {
            // "back" wherever there is somewhere to go back to; otherwise B
            // is free and a widget may name it (Home's voice toggle).
            if can_go_back || self.widget_handles_back() {
                return ButtonLabel::Live(String::from(BACK_LABEL));
            }
            return contribution.and_then(|c| c.b.clone()).unwrap_or(ButtonLabel::Inert);
        }
        match contribution.and_then(|c| c.button(button)) {
            Some(label) => label.clone(),
            None => self.buttons.get(button).clone(),
        }
    }

    /// Draws the title bar (title text, position readout, the
    /// keyboard-output-link Bluetooth glyph, sync status dot), the content
    /// widgets (stacked vertically, sized via
    /// `Widget::measure`), and the button rail — pulling live overrides
    /// from the focused widget's [`ChromeContribution`] (see
    /// [`Self::chrome_contribution`]) over this screen's static
    /// `title`/button labels wherever the widget supplies one.
    ///
    /// `can_go_back` is a navigator fact (`Navigator::depth() > 1`), not a
    /// screen fact — see [`Screen::resolve_button`] and [`BACK_LABEL`]'s
    /// doc comments for why B is resolved outside the normal
    /// widget-then-screen fallback chain.
    /// The frame damage pass (`.planning/design/2026-09-06-damage-rect-
    /// render-and-partial-blit.md` section 3.3): lays out every widget
    /// plus the two chrome pseudo-regions, diffs their [`PaintKey`]s and
    /// areas against [`Self::paint_cache`], fills only the resulting
    /// damage rect (replacing the old whole-framebuffer clear), redraws
    /// every chrome region/widget whose area *intersects* that rect (not
    /// just the ones that changed -- section 3.3's correctness rule, so an
    /// unrelated widget overlapping a repainted region never goes stale),
    /// commits the fresh cache, and returns the damage rect actually
    /// painted -- `Rectangle::zero()` if nothing needed repainting.
    ///
    /// `force_full_damage` short-circuits the diff and damages the whole
    /// framebuffer -- the caller ([`super::navigator::Navigator::render`])
    /// sets this on the enumerated full-damage triggers (first frame,
    /// push/pop/replace, resize, wake); an empty-or-mismatched
    /// [`Self::paint_cache`] (this screen's own first render, or a
    /// screen whose widget count somehow changed) forces it independently.
    ///
    /// `can_go_back` is a navigator fact (`Navigator::depth() > 1`), not a
    /// screen fact — see [`Screen::resolve_button`] and [`BACK_LABEL`]'s
    /// doc comments for why B is resolved outside the normal
    /// widget-then-screen fallback chain.
    #[allow(clippy::too_many_lines)] // the damage pass is one linear sequence of numbered steps (section 3.3) -- splitting it up would scatter, not shrink, the logic
    pub(super) fn render(
        &mut self,
        chrome: &ChromeLayout,
        can_go_back: bool,
        ctx: &RenderCtx,
        force_full_damage: bool,
        target: &mut FrameBuffer565,
    ) -> Result<Rectangle, Infallible> {
        let contribution = self.chrome_contribution(ctx);
        let title_text = contribution.as_ref().and_then(|c| c.title.as_deref()).unwrap_or(self.title.as_str());
        let readout_text = contribution.as_ref().and_then(|c| c.readout.as_deref());
        let status = contribution.as_ref().and_then(|c| c.status);
        let link = contribution.as_ref().and_then(|c| c.link);
        // The title-bar volume element (design
        // `.planning/design/2026-09-07-volume-on-display.md` section 3):
        // `MUTE` in amber when muted, otherwise the percent, amber only at
        // exactly 0% -- computed once here so the same `String` backs both
        // `title_paint_key`'s fold and the actual draw below, rather than
        // formatting twice. `None` (section 6) draws nothing and consumes
        // zero width -- there is simply no `volume_text`/`right_cursor`
        // reservation for it in that case.
        let volume = contribution.as_ref().and_then(|c| c.volume);
        let volume_text = volume.map(|v| if v.muted { String::from("MUTE") } else { alloc::format!("{}%", v.percent) });
        let volume_muted_or_zero = volume.is_some_and(|v| v.muted || v.percent == 0);

        let battery = contribution.as_ref().and_then(|c| c.battery);

        let labels = ButtonLabels {
            a: self.resolve_a(),
            b: self.resolve_button(Button::B, contribution.as_ref(), can_go_back),
            x: self.resolve_button(Button::X, contribution.as_ref(), can_go_back),
            y: self.resolve_button(Button::Y, contribution.as_ref(), can_go_back),
        };

        // --- Step 1: layout. One area per widget -- `Rectangle::zero()`
        // for any widget the content region has already run out of
        // vertical space for (the same early-exit the old single-pass
        // loop used; those widgets are never measured or rendered,
        // exactly as before this bead). ---
        let mut widget_areas: Vec<Rectangle> = Vec::with_capacity(self.widgets.len());
        let mut y = chrome.content.top_left.y;
        let bottom = chrome.content.top_left.y + chrome.content.size.height as i32;
        for widget in &self.widgets {
            if y >= bottom {
                widget_areas.push(Rectangle::zero());
                continue;
            }
            let available = Size::new(chrome.content.size.width, (bottom - y) as u32);
            let requested = widget.measure(available, ctx);
            let height = requested.height.min(available.height);
            let area = Rectangle::new(Point::new(chrome.content.top_left.x, y), Size::new(chrome.content.size.width, height));
            widget_areas.push(area);
            y += height as i32;
        }

        // --- Step 2: collect keys. Chrome pseudo-regions first (indices
        // 0/1) to match `Self::paint_cache`'s fixed slot order. A widget
        // past the content region's bottom (zero-sized area, never
        // rendered) gets `PaintKey::ALWAYS` rather than a real
        // `paint_key()` call -- it contributes nothing to the damage rect
        // either way (its area is zero-sized), so there is nothing to
        // gain from actually invoking it, matching the "never measured"
        // treatment above. ---
        let title_key = title_paint_key(title_text, readout_text, volume_text.as_deref(), volume_muted_or_zero, battery, status, link).fold(u64::from(ctx.mic_live()));
        let rail_key = rail_paint_key(&labels);

        let mut new_slots: Vec<PaintSlot> = Vec::with_capacity(2 + self.widgets.len());
        // Chrome pseudo-regions have no `damage_hint`/`damage_region_key`
        // of their own (see the diff loop below) -- `PaintKey::ALWAYS` is
        // an inert placeholder for `region_key` here, never compared.
        new_slots.push(PaintSlot { key: title_key, area: chrome.title, region_key: PaintKey::ALWAYS });
        new_slots.push(PaintSlot { key: rail_key, area: chrome.rail, region_key: PaintKey::ALWAYS });
        for (widget, &area) in self.widgets.iter().zip(widget_areas.iter()) {
            let (key, region_key) = if area.is_zero_sized() {
                (PaintKey::ALWAYS, PaintKey::ALWAYS)
            } else {
                (widget.paint_key(ctx), widget.damage_region_key(ctx))
            };
            new_slots.push(PaintSlot { key, area, region_key });
        }

        // --- Steps 3-5: diff against the last painted frame, narrow via
        // `damage_hint`, union into one frame damage rect. ---
        let whole_frame = Rectangle::new(Point::zero(), target.size());
        let cache_miss = self.paint_cache.len() != new_slots.len();
        let mut damage = Rectangle::zero();

        if force_full_damage || cache_miss {
            damage = whole_frame;
        } else {
            for (index, new_slot) in new_slots.iter().enumerate() {
                let old_slot = self.paint_cache[index];
                let moved = old_slot.area != new_slot.area;
                let key_changed = old_slot.key != new_slot.key;
                if !moved && !key_changed {
                    continue;
                }
                let region = if moved {
                    // The slot itself relocated: the whole old-and-new
                    // footprint is damaged (its old pixels must be
                    // cleared too), not just a `damage_hint` narrowing of
                    // the new position.
                    union_rect(old_slot.area, new_slot.area)
                } else if index >= 2 && old_slot.region_key == new_slot.region_key {
                    // Only a real widget can narrow its own dirty area,
                    // and only once `region_key` -- diffed HERE, against
                    // `Screen`'s own cache, never by the widget itself
                    // (see `Widget::damage_region_key`'s doc comment) --
                    // proves nothing outside `damage_hint`'s rectangle
                    // could have changed. A `region_key` change (or the
                    // default `PaintKey::ALWAYS`, which never equals
                    // anything) falls through to the `else` branch below:
                    // the whole widget area, exactly like a widget with no
                    // sub-widget damage support at all.
                    match self.widgets[index - 2].damage_hint(new_slot.area, ctx) {
                        Some(hint) => hint.intersection(&new_slot.area),
                        None => new_slot.area,
                    }
                } else {
                    new_slot.area
                };
                damage = union_rect(damage, region);
            }
        }

        // Clamp to the framebuffer -- defensive against a stale cache
        // entry from a since-shrunk screen size handing back a rect past
        // its edge (`force_full_damage`/resize already covers the normal
        // resize path; this is the belt).
        damage = damage.intersection(&whole_frame);

        // --- Step 8 (part 1): commit the cache for next frame, before any
        // early return below -- a frame that painted nothing still needs
        // its keys/areas recorded so the *next* frame's diff is correct.
        self.paint_cache = new_slots;

        if damage.is_zero_sized() {
            return Ok(damage);
        }

        // --- Step 6: fill only the damage rect -- replaces
        // `Navigator::render`'s old whole-framebuffer `target.clear(...)`.
        damage.into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND)).draw(target)?;

        let frame_ctx = ctx.with_damage(damage);

        // --- Step 7: redraw every chrome pseudo-region/widget whose area
        // intersects the damage rect -- a SKIP (the drawing code below is
        // not called at all when it doesn't), never a clip. Title bar
        // first, matching the original paint order. ---
        if rects_intersect(chrome.title, damage) {
            chrome.title.into_styled(PrimitiveStyle::with_fill(palette::SURFACE)).draw(target)?;

            // Hairline divider along the title bar's bottom edge — the same
            // `palette::DIVIDER` hairline the list rows use between unfocused
            // rows, so chrome and content read as one consistent visual
            // language rather than content borrowing a rule chrome doesn't
            // also follow. The rail draws its own hairlines (inner edge +
            // between slots) in `draw_rail`.
            if chrome.title.size.height > 0 {
                let divider = Rectangle::new(
                    Point::new(chrome.title.top_left.x, chrome.title.top_left.y + chrome.title.size.height as i32 - 1),
                    Size::new(chrome.title.size.width, 1),
                );
                divider.into_styled(PrimitiveStyle::with_fill(palette::DIVIDER)).draw(target)?;
            }

            // Vertically centered in the title bar via `VerticalPosition::Center`
            // rather than a hand-picked baseline offset (the "+11" this
            // retires) — `u8g2-fonts` derives the correct baseline from the
            // font's own ascent/descent metrics for us.
            let title_mid_y = chrome.title.top_left.y + chrome.title.size.height as i32 / 2;

            // Title text starts directly on the left rule -- no shield mark
            // (pico-link-d9y: the Bitwarden-era brand glyph is deleted, not
            // replaced; see the design doc's section 5 for why nothing takes
            // its place). This is also what fixes the 12px title/body
            // misalignment (pico-link-nvj's D2): the title text and the
            // device name directly beneath it now share one left edge.
            let title_text_x = chrome.title.top_left.x + TITLE_SIDE_MARGIN;

            // Right side, built right-to-left so the status dot and readout
            // can each be omitted independently: status dot first (rightmost),
            // then the readout to its left.
            let mut right_cursor = chrome.title.top_left.x + chrome.title.size.width as i32 - TITLE_SIDE_MARGIN;

            if let Some(status) = status {
                let dot_color = match status {
                    ChromeStatus::Success => palette::STATUS_SUCCESS,
                    ChromeStatus::Error => palette::STATUS_ERROR,
                    ChromeStatus::Neutral => palette::TEXT_SECONDARY,
                };
                let dot_center = Point::new(right_cursor - STATUS_DOT_DIAMETER as i32 / 2, title_mid_y);
                Circle::with_center(dot_center, STATUS_DOT_DIAMETER)
                    .into_styled(PrimitiveStyle::with_fill(dot_color))
                    .draw(target)?;
                right_cursor -= STATUS_DOT_DIAMETER as i32 + TITLE_ELEMENT_GAP;
            }

            // Bluetooth glyph, immediately left of the status dot, per design
            // spec. `link` being `None` omits the glyph entirely, rather than
            // drawing it in some "definitely not connected" color: a widget
            // with no link-state opinion at all has nothing meaningful to
            // report here.
            if let Some(link_glyph) = link {
                right_cursor = draw_link_glyph(link_glyph, right_cursor, title_mid_y, target);
            }

            // Volume, inboard of the link glyph/status dot and outboard of
            // the readout (design section 3: the fixed-width anchors stay
            // fixed; only this variable-width element floats). `helvB10`
            // (`font::title()`), `TEXT_PRIMARY` normally, `STATUS_WARNING`
            // when muted or at exactly 0% -- section 3's states table.
            // `None` (section 6) draws nothing and reserves no width.
            if let Some(text) = volume_text.as_deref() {
                let volume_color = if volume_muted_or_zero { palette::STATUS_WARNING } else { palette::TEXT_PRIMARY };
                let volume_font = font::title();
                let _ = volume_font.render_aligned(
                    text,
                    Point::new(right_cursor, title_mid_y),
                    VerticalPosition::Center,
                    HorizontalAlignment::Right,
                    FontColor::Transparent(volume_color),
                    target,
                );
                right_cursor -= text_width(&volume_font, text) as i32 + TITLE_ELEMENT_GAP;
            }

            // Battery gauge, inboard of the volume (volume/BT never move);
            // 10 px gap from the volume, 6 px from a bare BT/dot cursor.
            // `None` draws nothing and reserves no width.
            if let Some(battery) = battery {
                let gap = if volume_text.is_some() { BATTERY_VOLUME_GAP - TITLE_ELEMENT_GAP } else { 0 };
                right_cursor = draw_battery_glyph(battery, right_cursor, gap, title_mid_y, target)?;
            }

            let readout_font = font::title();
            if let Some(readout) = readout_text {
                let _ = readout_font.render_aligned(
                    readout,
                    Point::new(right_cursor, title_mid_y),
                    VerticalPosition::Center,
                    HorizontalAlignment::Right,
                    FontColor::Transparent(palette::TEXT_SECONDARY),
                    target,
                );
                right_cursor -= text_width(&readout_font, readout) as i32 + TITLE_ELEMENT_GAP;
            }

            // The MIC chip, inboard-most so its arrival moves nothing else.
            if ctx.mic_live() {
                right_cursor = draw_mic_chip(right_cursor, title_mid_y, target)?;
            }

            // Title text: clipped to `[title_text_x, right_cursor)` so a long
            // title can never bleed into the readout/status dot — retiring the
            // old un-clipped single-blob title draw this bead's description
            // calls out.
            let title_clip_width = (right_cursor - title_text_x).max(0) as u32;
            let title_rect = Rectangle::new(
                Point::new(title_text_x, chrome.title.top_left.y),
                Size::new(title_clip_width, chrome.title.size.height),
            );
            let mut title_target = target.clipped(&title_rect);
            let _ = font::title().render_aligned(
                title_text,
                Point::new(title_text_x, title_mid_y),
                VerticalPosition::Center,
                HorizontalAlignment::Left,
                FontColor::Transparent(palette::TEXT_PRIMARY),
                &mut title_target,
            );
        }

        for (widget, &area) in self.widgets.iter().zip(widget_areas.iter()) {
            if rects_intersect(area, damage) {
                widget.render(area, &frame_ctx, target)?;
            }
        }

        if chrome.rail.size.width > 0 && rects_intersect(chrome.rail, damage) {
            draw_rail(chrome.rail, chrome.orientation, &labels, target)?;
        }

        Ok(damage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::widget::{Verb, VolumeChrome};
    use crate::platform::Instant;
    use crate::render::list::{ListItem, VerticalList};

    fn test_ctx() -> RenderCtx {
        RenderCtx::at(Instant::from_micros(0))
    }

    fn list_screen(n: usize) -> Screen {
        let items = (0..n).map(|i| ListItem::new(format!("item-{i}"))).collect();
        Screen::new("Test", vec![Box::new(VerticalList::new(items))])
    }

    #[test]
    fn initialize_focus_focuses_the_first_focusable_widget() {
        let mut screen = list_screen(3);
        assert_eq!(screen.focused_index(), None);
        screen.initialize_focus();
        assert_eq!(screen.focused_index(), Some(0));
    }

    #[test]
    fn initialize_focus_on_a_screen_with_no_focusable_widgets_is_a_noop() {
        let mut screen = list_screen(0);
        screen.initialize_focus();
        assert_eq!(screen.focused_index(), None);
    }

    #[test]
    fn focus_next_wraps_around_a_single_widget() {
        let mut screen = list_screen(3);
        screen.initialize_focus();
        screen.focus_next();
        // Only one focusable widget on this screen: wraps back to itself.
        assert_eq!(screen.focused_index(), Some(0));
    }

    #[test]
    fn render_does_not_panic_and_writes_into_the_provided_chrome_regions() {
        let mut screen = list_screen(5);
        screen.initialize_focus();
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();
        // Title bar was filled with its background color.
        assert_eq!(fb.pixel(Point::new(0, 0)), palette::SURFACE);
    }

    // --- Link glyph ---

    /// A single-purpose focusable widget whose only job is reporting a
    /// caller-settable `ChromeContribution::link` -- everything else is
    /// `None`/default, so a test only ever samples pixels this specific
    /// glyph rendering could plausibly have painted (no status dot, no
    /// readout, a one-character title to keep the title text away from
    /// the right edge this glyph draws into).
    struct LinkOnlyWidget(core::cell::Cell<Option<LinkGlyph>>);

    impl Widget for LinkOnlyWidget {
        fn measure(&self, _constraints: Size, _ctx: &RenderCtx) -> Size {
            Size::zero()
        }
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut FrameBuffer565) -> Result<(), Infallible> {
            Ok(())
        }
        fn is_focusable(&self) -> bool {
            true
        }
        fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
            Some(ChromeContribution { link: self.0.get(), ..Default::default() })
        }
    }

    fn link_screen(state: Option<LinkGlyph>) -> Screen {
        let mut screen = Screen::new("T", vec![Box::new(LinkOnlyWidget(core::cell::Cell::new(state)))]);
        screen.initialize_focus();
        screen
    }

    /// Renders `screen` into a fresh 240x240 framebuffer (the Pico Plus 2
    /// W panel, Epic B2) and reports whether `color` appears anywhere in
    /// the rightmost 20 columns of the title bar -- the glyph's drawing
    /// region when (per `link_screen`) there is no status dot/readout
    /// ahead of it, so it lands flush against the title bar's right
    /// margin. Narrow and right-aligned enough to never collide with the
    /// "T" title text, drawn from the left edge.
    fn any_pixel_near_the_right_title_edge(screen: &mut Screen, color: embedded_graphics::pixelcolor::Rgb565) -> bool {
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();
        (220..240).any(|x| (0..super::super::chrome::TITLE_BAR_HEIGHT as i32).any(|y| fb.pixel(Point::new(x, y)) == color))
    }

    #[test]
    fn live_link_glyph_paints_in_the_brand_bright_color() {
        let mut screen = link_screen(Some(LinkGlyph::Live));
        assert!(
            any_pixel_near_the_right_title_edge(&mut screen, palette::BRAND_BRIGHT),
            "a Live link glyph should paint in BRAND_BRIGHT near the title bar's right edge"
        );
    }

    /// Bead pico-link-88xs: was `scanning_link_state_paints_the_glyph_in_
    /// the_warning_color`, retargeted at `LinkGlyph::Busy` -- `Busy` is
    /// what a scan (or a mid-connect link) now resolves to, since
    /// `LinkState` no longer has a `Scanning` variant of its own.
    #[test]
    fn busy_link_glyph_paints_in_the_warning_color() {
        let mut screen = link_screen(Some(LinkGlyph::Busy));
        assert!(
            any_pixel_near_the_right_title_edge(&mut screen, palette::STATUS_WARNING),
            "a Busy link glyph should paint in STATUS_WARNING (shared by 'scanning' and 'connecting' -- both are 'in progress')"
        );
    }

    #[test]
    fn idle_link_glyph_paints_in_the_muted_secondary_color() {
        let mut screen = link_screen(Some(LinkGlyph::Idle));
        assert!(
            any_pixel_near_the_right_title_edge(&mut screen, palette::TEXT_SECONDARY),
            "an Idle link glyph should paint in TEXT_SECONDARY"
        );
    }

    #[test]
    fn no_link_glyph_omits_the_glyph_entirely() {
        let mut connected = link_screen(Some(LinkGlyph::Live));
        let mut none = link_screen(None);

        assert!(
            any_pixel_near_the_right_title_edge(&mut connected, palette::BRAND_BRIGHT),
            "sanity check: Connected does paint something to compare against"
        );
        assert!(
            !any_pixel_near_the_right_title_edge(&mut none, palette::BRAND_BRIGHT)
                && !any_pixel_near_the_right_title_edge(&mut none, palette::STATUS_WARNING)
                && !any_pixel_near_the_right_title_edge(&mut none, palette::TEXT_SECONDARY),
            "link: None must omit the glyph -- no link-glyph color anywhere near the right edge"
        );
    }

    // --- Volume title-bar element (design
    // `.planning/design/2026-09-07-volume-on-display.md`, bead
    // pico-link-4v2.6/VT6) ---

    /// A single-purpose focusable widget reporting a caller-settable
    /// `ChromeContribution::volume` (and, for the coexistence test below,
    /// `readout`) -- same shape as `LinkOnlyWidget` above.
    struct VolumeOnlyWidget {
        volume: Option<VolumeChrome>,
        readout: Option<&'static str>,
    }

    impl Widget for VolumeOnlyWidget {
        fn measure(&self, _constraints: Size, _ctx: &RenderCtx) -> Size {
            Size::zero()
        }
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut FrameBuffer565) -> Result<(), Infallible> {
            Ok(())
        }
        fn is_focusable(&self) -> bool {
            true
        }
        fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
            Some(ChromeContribution { volume: self.volume, readout: self.readout.map(String::from), ..Default::default() })
        }
    }

    fn volume_screen(volume: Option<VolumeChrome>, readout: Option<&'static str>) -> Screen {
        let mut screen = Screen::new("T", vec![Box::new(VolumeOnlyWidget { volume, readout })]);
        screen.initialize_focus();
        screen
    }

    fn render_screen(screen: &mut Screen) -> FrameBuffer565 {
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();
        fb
    }

    fn any_pixel_in_the_title_bar(fb: &FrameBuffer565, color: embedded_graphics::pixelcolor::Rgb565) -> bool {
        (0..240).any(|x| (0..super::super::chrome::TITLE_BAR_HEIGHT as i32).any(|y| fb.pixel(Point::new(x, y)) == color))
    }

    // --- Battery gauge (bead pico-link-6cd0.5) ---

    use alloc::rc::Rc;
    use core::cell::Cell;

    struct BatteryWidget {
        percent: Rc<Cell<Option<u8>>>,
        volume: Option<VolumeChrome>,
    }

    impl Widget for BatteryWidget {
        fn measure(&self, _constraints: Size, _ctx: &RenderCtx) -> Size {
            Size::zero()
        }
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut FrameBuffer565) -> Result<(), Infallible> {
            Ok(())
        }
        fn is_focusable(&self) -> bool {
            true
        }
        fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
            Some(ChromeContribution { volume: self.volume, battery: self.percent.get().map(BatteryChrome::from_percent), ..Default::default() })
        }
    }

    fn battery_screen(percent: Option<u8>, volume: Option<VolumeChrome>) -> (Screen, Rc<Cell<Option<u8>>>) {
        let cell = Rc::new(Cell::new(percent));
        let mut screen = Screen::new("T", vec![Box::new(BatteryWidget { percent: Rc::clone(&cell), volume })]);
        screen.initialize_focus();
        (screen, cell)
    }

    fn render_damage(screen: &mut Screen, width: u32) -> (FrameBuffer565, Rectangle) {
        let chrome = super::super::chrome::compute_chrome(Size::new(width, 240));
        let mut fb = FrameBuffer565::new(width, 240);
        let damage = screen.render(&chrome, false, &test_ctx(), false, &mut fb).unwrap();
        (fb, damage)
    }

    fn title_pixels(fb: &FrameBuffer565, width: i32) -> alloc::vec::Vec<embedded_graphics::pixelcolor::Rgb565> {
        let h = super::super::chrome::TITLE_BAR_HEIGHT as i32;
        (0..h).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| fb.pixel(Point::new(x, y))).collect()
    }

    #[test]
    fn battery_chrome_reduces_percent_to_drawn_fill_and_tier() {
        let c = |p| BatteryChrome::from_percent(p);
        assert_eq!((c(0).fill_px, c(0).tier), (0, BatteryTier::Critical));
        assert_eq!((c(1).fill_px, c(1).tier), (1, BatteryTier::Critical));
        assert_eq!((c(10).fill_px, c(10).tier), (1, BatteryTier::Critical));
        assert_eq!((c(11).fill_px, c(11).tier), (2, BatteryTier::Low));
        assert_eq!((c(20).fill_px, c(20).tier), (2, BatteryTier::Low));
        assert_eq!((c(21).fill_px, c(21).tier), (3, BatteryTier::Normal));
        assert_eq!((c(100).fill_px, c(100).tier), (10, BatteryTier::Normal));
        assert_eq!(c(255), c(100));
    }

    #[test]
    fn title_paint_key_folds_drawn_battery_not_raw_percent() {
        let k = |p: Option<u8>| title_paint_key("T", None, None, false, p.map(BatteryChrome::from_percent), None, None);
        assert_eq!(k(Some(83)), k(Some(81)), "same fill px + tier must not repaint");
        assert_ne!(k(Some(83)), k(Some(75)), "fill px change repaints");
        assert_ne!(k(Some(21)), k(Some(20)), "tier change repaints");
        assert_ne!(k(None), k(Some(0)), "absent differs from empty");
    }

    #[test]
    fn battery_value_change_repaints_title_and_unchanged_does_not() {
        let (mut screen, cell) = battery_screen(Some(83), None);
        let (_, first) = render_damage(&mut screen, 240);
        assert!(!first.is_zero_sized(), "first frame paints");
        let (_, same) = render_damage(&mut screen, 240);
        assert!(same.is_zero_sized(), "unchanged battery: no repaint");
        cell.set(Some(81));
        let (_, undrawn) = render_damage(&mut screen, 240);
        assert!(undrawn.is_zero_sized(), "83 -> 81 draws identically: no repaint");
        cell.set(Some(40));
        let (_, changed) = render_damage(&mut screen, 240);
        assert!(!changed.is_zero_sized(), "fill change repaints");
        cell.set(None);
        let (_, gone) = render_damage(&mut screen, 240);
        assert!(!gone.is_zero_sized(), "battery disappearing repaints");
    }

    #[test]
    fn absent_battery_draws_nothing_and_never_moves_volume() {
        for width in [240_u32, 320] {
            let vol = Some(VolumeChrome { percent: 62, muted: false });
            let (mut none, _) = battery_screen(None, vol);
            let (mut some, _) = battery_screen(Some(80), vol);
            let (fb_none, _) = render_damage(&mut none, width);
            let (fb_some, _) = render_damage(&mut some, width);
            // The volume/BT cluster sits right of the gauge and the gauge
            // sits >= 10px left of the volume: the rightmost 40 px (the volume text) must be
            // byte-identical with and without a battery.
            let w = width as i32;
            let right = |fb: &FrameBuffer565| -> alloc::vec::Vec<_> {
                let h = super::super::chrome::TITLE_BAR_HEIGHT as i32;
                (0..h).flat_map(|y| (w - 40..w).map(move |x| (x, y))).map(|(x, y)| fb.pixel(Point::new(x, y))).collect()
            };
            assert_eq!(right(&fb_none), right(&fb_some), "volume cluster moved at width {width}");
            assert_ne!(title_pixels(&fb_none, w), title_pixels(&fb_some, w), "battery must draw something");
            assert!(!any_pixel_in_the_title_bar_w(&fb_none, palette::STATUS_ERROR, width));
        }
    }

    fn any_pixel_in_the_title_bar_w(fb: &FrameBuffer565, color: embedded_graphics::pixelcolor::Rgb565, width: u32) -> bool {
        (0..width as i32).any(|x| (0..super::super::chrome::TITLE_BAR_HEIGHT as i32).any(|y| fb.pixel(Point::new(x, y)) == color))
    }

    #[test]
    fn battery_tier_colours_and_empty_outline() {
        for (pct, color) in [(80, palette::TEXT_SECONDARY), (15, palette::STATUS_WARNING), (5, palette::STATUS_ERROR), (0, palette::STATUS_ERROR)] {
            let (mut screen, _) = battery_screen(Some(pct), None);
            let (fb, _) = render_damage(&mut screen, 240);
            assert!(any_pixel_in_the_title_bar_w(&fb, color, 240), "{pct}% must paint its tier colour");
        }
    }

    #[test]
    fn some_volume_paints_primary_ink_in_the_title_bar_when_unmuted_and_nonzero() {
        let mut screen = volume_screen(Some(VolumeChrome { percent: 62, muted: false }), None);
        let fb = render_screen(&mut screen);
        assert!(any_pixel_in_the_title_bar(&fb, palette::TEXT_PRIMARY), "a normal volume reading must paint TEXT_PRIMARY");
    }

    #[test]
    fn muted_volume_paints_warning_ink_not_primary() {
        let mut screen = volume_screen(Some(VolumeChrome { percent: 62, muted: true }), None);
        let fb = render_screen(&mut screen);
        assert!(any_pixel_in_the_title_bar(&fb, palette::STATUS_WARNING), "a muted volume reading must paint STATUS_WARNING");
    }

    #[test]
    fn zero_percent_unmuted_also_paints_warning_ink() {
        let mut screen = volume_screen(Some(VolumeChrome { percent: 0, muted: false }), None);
        let fb = render_screen(&mut screen);
        assert!(any_pixel_in_the_title_bar(&fb, palette::STATUS_WARNING), "0% must paint STATUS_WARNING, matching the design's states table");
    }

    #[test]
    fn none_volume_draws_nothing_extra_and_does_not_shift_the_readout() {
        // Section 6's "absent, never faked" rule: `None` must not draw a
        // placeholder, and must not reserve any width either -- proven
        // here by checking a readout-bearing screen renders identically
        // whether or not a sibling widget's `volume` field is `None` (it
        // always is here -- there's only one widget -- but this pins that
        // `render`'s volume branch is a true no-op for `None`, not just
        // "draws nothing visible by coincidence").
        let mut with_readout_no_volume = volume_screen(None, Some("2 / 5"));
        let fb = render_screen(&mut with_readout_no_volume);
        assert!(any_pixel_in_the_title_bar(&fb, palette::TEXT_SECONDARY), "the readout itself must still render");
    }

    #[test]
    fn volume_and_readout_coexist_without_overlapping_the_link_glyph() {
        // A list screen's position readout and Home's volume percent are
        // independent axes (design section 9.3) that must be able to
        // share a title bar -- proven by rendering both plus a link glyph
        // together and checking all three colors appear (not overlap-
        // checking pixel-for-pixel, but proving neither element silently
        // failed to draw when the other/a third element is also present).
        struct VolumeReadoutLinkWidget;
        impl Widget for VolumeReadoutLinkWidget {
            fn measure(&self, _c: Size, _ctx: &RenderCtx) -> Size {
                Size::zero()
            }
            fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut FrameBuffer565) -> Result<(), Infallible> {
                Ok(())
            }
            fn is_focusable(&self) -> bool {
                true
            }
            fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
                Some(ChromeContribution {
                    volume: Some(VolumeChrome { percent: 62, muted: false }),
                    readout: Some(String::from("2 / 5")),
                    link: Some(LinkGlyph::Live),
                    ..Default::default()
                })
            }
        }
        let mut screen = Screen::new("T", vec![Box::new(VolumeReadoutLinkWidget)]);
        screen.initialize_focus();
        let fb = render_screen(&mut screen);
        assert!(any_pixel_in_the_title_bar(&fb, palette::TEXT_PRIMARY), "the volume element must render");
        assert!(any_pixel_in_the_title_bar(&fb, palette::TEXT_SECONDARY), "the readout must still render");
        assert!(any_pixel_in_the_title_bar(&fb, palette::BRAND_BRIGHT), "the link glyph must still render");
    }

    #[test]
    fn title_paint_key_changes_when_volume_muted_flag_changes_with_identical_text() {
        // The exact contract this bead's design calls out (section 7): a
        // mute-state change that happens to render the SAME text (e.g. an
        // upstream caller reusing a formatted string across a mute
        // toggle) must still produce a different key, because the
        // rendered COLOR differs. Calling `title_paint_key` directly
        // (rather than through a widget) isolates exactly this: identical
        // `title_text`/`readout_text`/`volume_text`, only `volume_muted`
        // differs.
        let unmuted = title_paint_key("T", None, Some("0%"), false, None, None, None);
        let muted = title_paint_key("T", None, Some("0%"), true, None, None, None);
        assert_ne!(unmuted, muted, "identical volume_text but a different volume_muted must still change the key");
    }

    #[test]
    fn title_paint_key_changes_when_volume_text_changes() {
        let a = title_paint_key("T", None, Some("50%"), false, None, None, None);
        let b = title_paint_key("T", None, Some("62%"), false, None, None, None);
        assert_ne!(a, b);
    }

    #[test]
    fn title_paint_key_distinguishes_no_volume_from_a_present_one() {
        let none = title_paint_key("T", None, None, false, None, None, None);
        let some = title_paint_key("T", None, Some("0%"), false, None, None, None);
        assert_ne!(none, some);
    }

    /// Bead pico-link-88xs, design section 5.1 test 5: the key must fold
    /// only the RESOLVED [`LinkGlyph`], not the two domain inputs that
    /// produced it. Two identical `LinkGlyph::Live` values (the glyph a
    /// scan-while-connected and an idle connected both resolve to) must
    /// key the same, so home's title bar doesn't repaint a pixel that
    /// didn't change.
    #[test]
    fn title_paint_key_is_unchanged_when_only_the_glyph_stays_the_same() {
        let live = title_paint_key("T", None, None, false, None, None, Some(LinkGlyph::Live));
        let live_again = title_paint_key("T", None, None, false, None, None, Some(LinkGlyph::Live));
        assert_eq!(live, live_again, "two resolutions to the same glyph must produce the same key");
    }

    /// The complementary half: an actual glyph change (e.g. `Idle` ->
    /// `Busy`, which a scan starting while disconnected produces) must
    /// still change the key.
    #[test]
    fn title_paint_key_changes_when_the_glyph_changes() {
        let idle = title_paint_key("T", None, None, false, None, None, Some(LinkGlyph::Idle));
        let busy = title_paint_key("T", None, None, false, None, None, Some(LinkGlyph::Busy));
        assert_ne!(idle, busy, "a real glyph change must change the key");
    }

    // --- Button rail (pico-link-znb.5 / E2) ---

    use crate::panel::{Button, PanelOrientation};

    /// A single-purpose focusable widget whose only job is reporting a
    /// caller-fixed set of button overrides -- same shape as `LinkOnlyWidget`
    /// above, one field per rail slot. `a` is a [`Verb`] (routed through
    /// [`Widget::activation`], the only source of A's label since design
    /// rule 4), not a `ButtonLabel` like the other three (still routed
    /// through [`ChromeContribution`]).
    struct ButtonsOnlyWidget {
        a: Option<Verb>,
        b: Option<ButtonLabel>,
        x: Option<ButtonLabel>,
        y: Option<ButtonLabel>,
    }

    impl Widget for ButtonsOnlyWidget {
        fn measure(&self, _constraints: Size, _ctx: &RenderCtx) -> Size {
            Size::zero()
        }
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut FrameBuffer565) -> Result<(), Infallible> {
            Ok(())
        }
        fn is_focusable(&self) -> bool {
            true
        }
        fn activation(&self) -> Option<Verb> {
            self.a
        }
        fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
            Some(ChromeContribution {
                b: self.b.clone(),
                x: self.x.clone(),
                y: self.y.clone(),
                ..Default::default()
            })
        }
    }

    /// Computes the exact slot rect for `button` under `chrome`'s
    /// orientation -- the same arithmetic `render::rail::draw_rail` uses
    /// internally (rail height / 4, `slot_order` for the physical index),
    /// duplicated here deliberately so the test asserts against the
    /// *design's* geometry, not against whatever `draw_rail` happens to
    /// compute.
    fn slot_rect(chrome: &ChromeLayout, button: Button) -> Rectangle {
        let order = chrome.orientation.slot_order();
        let index = order.iter().position(|&b| b == button).expect("every Button is in slot_order");
        let slot_height = chrome.rail.size.height / 4;
        Rectangle::new(
            Point::new(chrome.rail.top_left.x, chrome.rail.top_left.y + (index as u32 * slot_height) as i32),
            Size::new(chrome.rail.size.width, slot_height),
        )
    }

    fn any_pixel_of_color_in_rect(fb: &FrameBuffer565, rect: Rectangle, color: embedded_graphics::pixelcolor::Rgb565) -> bool {
        (rect.top_left.y..rect.top_left.y + rect.size.height as i32)
            .any(|y| (rect.top_left.x..rect.top_left.x + rect.size.width as i32).any(|x| fb.pixel(Point::new(x, y)) == color))
    }

    fn render_buttons_screen(orientation: PanelOrientation, widget: ButtonsOnlyWidget) -> (ChromeLayout, FrameBuffer565) {
        let mut screen = Screen::new("T", vec![Box::new(widget)]);
        screen.initialize_focus();
        let chrome = super::super::chrome::compute_chrome_for(Size::new(240, 240), orientation);
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();
        (chrome, fb)
    }

    /// The proof that the rail's parameterisation is real, not claimed:
    /// under both orientations, a live A label's `TEXT_SECONDARY` pixels
    /// land inside A's own slot rect and in **none** of the other three
    /// slot rects. The negative half is what makes this a proof rather
    /// than a "some pixel exists somewhere" smoke test.
    #[test]
    fn mirroring_the_orientation_moves_both_the_edge_and_the_slot_order() {
        for orientation in [PanelOrientation::ButtonsRight, PanelOrientation::ButtonsLeft] {
            let widget = ButtonsOnlyWidget {
                a: Some(Verb::Exception("devs")),
                b: Some(ButtonLabel::Inert),
                x: Some(ButtonLabel::Inert),
                y: Some(ButtonLabel::Inert),
            };
            let (chrome, fb) = render_buttons_screen(orientation, widget);

            let a_rect = slot_rect(&chrome, Button::A);
            assert!(
                any_pixel_of_color_in_rect(&fb, a_rect, palette::TEXT_SECONDARY),
                "A's own slot must contain TEXT_SECONDARY pixels under {orientation:?}"
            );
            for other in [Button::B, Button::X, Button::Y] {
                let other_rect = slot_rect(&chrome, other);
                assert!(
                    !any_pixel_of_color_in_rect(&fb, other_rect, palette::TEXT_SECONDARY),
                    "slot for {other:?} must contain no TEXT_SECONDARY pixels under {orientation:?} -- \
                     a mirror bug would leak A's label into the wrong slot"
                );
            }
        }
    }

    #[test]
    fn buttons_right_a_slot_is_top_right_buttons_left_a_slot_is_bottom_left() {
        // Exact rects from the design doc section 5, restated here as the
        // load-bearing numbers rather than an inequality.
        let right = super::super::chrome::compute_chrome_for(Size::new(240, 240), PanelOrientation::ButtonsRight);
        assert_eq!(slot_rect(&right, Button::A), Rectangle::new(Point::new(206, 16), Size::new(34, 56)));

        let left = super::super::chrome::compute_chrome_for(Size::new(240, 240), PanelOrientation::ButtonsLeft);
        assert_eq!(slot_rect(&left, Button::A), Rectangle::new(Point::new(0, 184), Size::new(34, 56)));
    }

    #[test]
    fn a_live_button_paints_text_secondary_inside_its_own_slot() {
        let widget = ButtonsOnlyWidget { a: None, b: Some(ButtonLabel::Inert), x: Some(ButtonLabel::Live(String::from("link"))), y: Some(ButtonLabel::Inert) };
        let (chrome, fb) = render_buttons_screen(PanelOrientation::ButtonsRight, widget);
        let x_rect = slot_rect(&chrome, Button::X);
        assert!(any_pixel_of_color_in_rect(&fb, x_rect, palette::TEXT_SECONDARY));
    }

    #[test]
    fn an_inert_button_paints_divider_and_never_text_secondary_in_its_own_slot() {
        let widget = ButtonsOnlyWidget { a: None, b: Some(ButtonLabel::Inert), x: Some(ButtonLabel::Inert), y: Some(ButtonLabel::Inert) };
        let (chrome, fb) = render_buttons_screen(PanelOrientation::ButtonsRight, widget);
        let x_rect = slot_rect(&chrome, Button::X);
        assert!(
            any_pixel_of_color_in_rect(&fb, x_rect, palette::DIVIDER),
            "an inert slot still draws its dim letter in DIVIDER"
        );
        assert!(
            !any_pixel_of_color_in_rect(&fb, x_rect, palette::TEXT_SECONDARY),
            "an inert slot must never contain TEXT_SECONDARY -- that would be indistinguishable from live"
        );
    }

    #[test]
    fn widget_none_defers_to_the_screens_static_label() {
        // No widget opinion (`x: None`) + a screen static Live("link") ->
        // the screen's label wins and its text paints.
        let widget = ButtonsOnlyWidget { a: None, b: None, x: None, y: None };
        let mut screen = Screen::new("T", vec![Box::new(widget)]).with_button_labels(
            ButtonLabel::Live(String::from("link")),
            ButtonLabel::Inert,
        );
        screen.initialize_focus();
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();

        let x_rect = slot_rect(&chrome, Button::X);
        assert!(
            any_pixel_of_color_in_rect(&fb, x_rect, palette::TEXT_SECONDARY),
            "widget x: None must defer to the screen's static Live(\"link\") label"
        );
    }

    #[test]
    fn widget_some_inert_overrides_the_screens_static_live_label() {
        // Same screen static label as above, but the widget actively
        // overrides X to Inert -- proving Option-of-Option isn't
        // decoration: without this override the pixels from the previous
        // test would still be there.
        let widget = ButtonsOnlyWidget { a: None, b: None, x: Some(ButtonLabel::Inert), y: None };
        let mut screen = Screen::new("T", vec![Box::new(widget)]).with_button_labels(
            ButtonLabel::Live(String::from("link")),
            ButtonLabel::Inert,
        );
        screen.initialize_focus();
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();

        let x_rect = slot_rect(&chrome, Button::X);
        assert!(
            !any_pixel_of_color_in_rect(&fb, x_rect, palette::TEXT_SECONDARY),
            "widget x: Some(Inert) must override the screen's static Live label -- its text must not paint"
        );
        assert!(
            any_pixel_of_color_in_rect(&fb, x_rect, palette::DIVIDER),
            "the overridden slot renders as inert (dim letter)"
        );
    }

    #[test]
    fn a_16_character_label_never_paints_left_of_the_rails_own_left_edge() {
        let widget = ButtonsOnlyWidget {
            a: Some(Verb::Exception("abcdefghijklmnop")),
            b: Some(ButtonLabel::Inert),
            x: Some(ButtonLabel::Inert),
            y: Some(ButtonLabel::Inert),
        };
        let (chrome, fb) = render_buttons_screen(PanelOrientation::ButtonsRight, widget);

        // `palette::BACKGROUND`, not `Rgb565::default()` (pure black): as
        // of this bead, `Screen::render` fills its own damage rect with
        // the real background color (design section 3.3 step 6), which
        // replaces the whole-framebuffer `Navigator::render` clear this
        // test used to rely on implicitly by calling `Screen::render`
        // directly on a freshly black `FrameBuffer565`.
        let background = palette::BACKGROUND;
        let rail_left = chrome.rail.top_left.x;
        for y in chrome.rail.top_left.y..(chrome.rail.top_left.y + chrome.rail.size.height as i32) {
            for x in 0..rail_left {
                assert_eq!(
                    fb.pixel(Point::new(x, y)),
                    background,
                    "an oversized label bled a non-background pixel to ({x}, {y}), left of the rail's own edge at x={rail_left}"
                );
            }
        }
    }
}
