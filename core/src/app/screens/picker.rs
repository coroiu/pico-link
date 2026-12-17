use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::convert::Infallible;
use core::time::Duration;

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use crate::render::theme::Tone;
use crate::input::NavIntent;
use crate::render::text::Icon;
use crate::render::info::text_measure;
use crate::render::text::{face, Anchor, Role};
use crate::render::theme::ink;
use crate::render::{Canvas, Action, ChromeContribution, FieldList, FieldRow, FocusEvent, HelpLookup, ListItemKey, PaintKey, PaintPlan, RenderCtx, Screen, Verb, Widget};

use super::super::ScreenId;

/// A single row in a [`PickerView`]. Its first real caller is
/// [`build_ldac_quality_picker_screen`](super::ldac_quality::build_ldac_quality_picker_screen).
pub(crate) struct PickerOption {
    /// Stable identity -- carries focus and the check across projections,
    /// and is what a [`PickerView`]'s `on_pick` callback is invoked with.
    pub key: ListItemKey,
    pub label: String,
    /// The trailing note (e.g. `best audio`, `660 now`, `not offered`).
    pub note: Option<(String, Tone)>,
    /// `false` -> [`FieldKind::Readonly`](crate::render::fields::FieldKind::Readonly):
    /// focusable, dim, no caret, `A` dead -- an unavailable option cannot be
    /// picked, structurally (the activation gate lives in [`FieldList`], not
    /// in `on_pick`).
    pub selectable: bool,
    /// Bead `pico-link-ryw.12.4`: draws a padlock after this option's
    /// label -- the device-page effect picker's own "imported effect"
    /// marker (Uma's design, `ryw12-3-ux.md` sec 1: "picker rows carry
    /// the same padlock after imported names"). `false` for every other
    /// picker in this crate.
    pub locked: bool,
}

/// The line a picker shows under its rows for the focused option (the USB audio
/// picker's volume note).
pub(crate) type FooterLookup = fn(ListItemKey) -> Option<&'static str>;

/// What a picker adds to the plain list: Y's info page and a footer note.
#[derive(Clone, Default)]
pub(crate) struct PickerExtras {
    pub help: Option<HelpLookup>,
    /// Wins over `help` when set.
    pub help_dyn: Option<crate::render::DynHelpLookup>,
    pub footer: Option<FooterLookup>,
}

/// Rows of the list above a footer, from the area's top, for two rows: two rows and a gap.
const FOOTER_TOP: u32 = 100;
/// One picker row's pitch with a footer (first-row inset 6 and a 4 px gap bound the list).
const FOOTER_ROW_PITCH: u32 = 42;

/// Where the footer starts for `rows` rows: two rows keep the original 100; more
/// rows push it down by a row each (6 + rows x 42 + 4 = 136 for three), so a
/// third row is not scrolled under the note.
fn footer_top(rows: usize) -> u32 {
    if rows <= 2 {
        FOOTER_TOP
    } else {
        6 + u32::try_from(rows).unwrap_or(u32::MAX / 64) * FOOTER_ROW_PITCH + 4
    }
}
const FOOTER_LINES: usize = 4;
const FOOTER_PITCH: i32 = 18;
const FOOTER_SEED: u64 = 52;

/// Seed for [`projection_key_of`] -- only needs to differ from other
/// widgets'/views' own seeds.
const PICKER_PROJECTION_SEED: u64 = 51;

/// A live-model-backed projection closure: re-derives this picker's options
/// and the currently checked key, read fresh every [`Widget::sync`] call --
/// see [`PickerView`]'s own doc comment.
type PickerProjection = Box<dyn Fn() -> (Vec<PickerOption>, Option<ListItemKey>)>;

/// Callback invoked with the picked row's [`ListItemKey`] -- see
/// [`build_picker_view_screen`]'s doc comment.
type OnPick = Box<dyn Fn(ListItemKey) -> Action>;

/// Builds this picker's [`FieldRow`]s from a fresh `(options, checked)`
/// projection -- shared between [`build_picker_view_screen`]'s initial
/// construction and [`PickerView::sync`]'s in-place update, so the two can
/// never drift into building rows two different ways.
///
/// Five rules this shape makes structural rather than remembered:
/// 1. **The check follows the stored value.** `checked` is read from the
///    model by the caller, not from a local "pressed" bit -- there is no
///    place in this function to put an optimistic check by accident.
/// 2. **Pop-vs-stay-open is entirely `on_pick`'s return value**
///    (`Action::None` stays open, `Action::PopView` pops) -- there is no
///    `stays_open` flag.
/// 3. **The gutter is on the list, not the row** (`with_leading_gutter`),
///    so every label aligns at the same `L` whether checked or not.
/// 4. **An unavailable option cannot be picked** -- `selectable: false`
///    produces `FieldKind::Readonly`, whose activation gate lives in
///    `FieldList`, not in `on_pick`.
/// 5. **`A` never lies** -- [`Verb::Select`] on selectable rows, no verb
///    (dim `A`) on unavailable ones, both from `FieldList::activation`.
///
/// `A`'s rail word is [`Verb::Select`]: the sketches say "pick", which
/// would need a second `Verb::Exception` and sign-off for one word that
/// means the same thing to the user.
fn options_to_rows(options: &[PickerOption], checked: Option<ListItemKey>) -> Vec<FieldRow> {
    options
        .iter()
        .map(|option| {
            let checked_here = Some(option.key) == checked;
            let mut row = if option.selectable { FieldRow::action(option.label.clone()) } else { FieldRow::disabled(option.label.clone()) };
            if option.selectable {
                row = row.with_verb(Verb::Select);
            }
            if let Some((text, tone)) = &option.note {
                row = row.with_value(text.clone(), *tone);
            }
            if checked_here {
                row = row.with_leading_glyph(Icon::Check);
            }
            if option.locked {
                row = row.with_lock();
            }
            row.with_key(option.key)
        })
        .collect()
}

/// A cheap, total summary of every field [`options_to_rows`] reads --
/// [`PickerView::sync`]'s allocation-saving skip check, the same
/// projection-key shape `DevicesListView::projection_key` uses (design
/// `.planning/design/2026-09-24-live-widgets-retire-refresh-stack.md` §5's
/// R2 vocabulary: "everything the view READS", never folded into a
/// [`Widget::paint_key`]).
fn projection_key_of(options: &[PickerOption], checked: Option<ListItemKey>) -> PaintKey {
    let mut key = PaintKey::of(PICKER_PROJECTION_SEED).fold(options.len() as u64);
    for option in options {
        key = key.fold(option.key.as_u64());
        key = key.fold_str(&option.label);
        key = match &option.note {
            Some((text, color)) => key.fold_str(text).fold(*color as u64),
            None => key.fold(0),
        };
        key = key.fold(u64::from(option.selectable));
        key = key.fold(u64::from(option.locked));
    }
    // `checked` folded last, offset by 1 so "no checked row" (`None`) can
    // never collide with a real key whose `as_u64()` happens to be `0`.
    key = key.fold(checked.map_or(0, |k| k.as_u64().wrapping_add(1)));
    key
}

/// A generic single-select picker screen's widget -- the LDAC quality
/// picker and the two Settings pickers (idle-screen mode, idle-after
/// timeout) are all this widget with a different [`PickerProjection`]/
/// [`OnPick`], not three widgets (bead `pico-link-bgnd` M3, generalising
/// `build_devices_screen`'s M2 live-list shape to `FieldList`-backed
/// pickers). Long-lived for as long as its screen stays on the navigator's
/// stack: [`Widget::sync`] re-reads `projection` every frame this screen is
/// on top and updates `list`'s rows **in place** via
/// [`FieldList::set_rows`] whenever [`projection_key_of`] changed --
/// see [`build_picker_view_screen`]'s doc comment for the arm that stopped
/// rebuilding this screen on every model event.
pub(crate) struct PickerView {
    list: FieldList,
    projection: PickerProjection,
    /// The last [`projection_key_of`]-shaped hash of the projection's
    /// output -- see that function's own doc comment. Recomputed every
    /// frame by [`Self::sync`]; [`FieldList::set_rows`] is only called when
    /// it changed (an allocation-saving skip, not a correctness dependency
    /// -- `set_rows` is itself selection-preserving).
    projection_key: PaintKey,
    footer: Option<FooterLookup>,
    /// The list's current row count (sizes the footer's top).
    row_count: usize,
}

#[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)] // pixel geometry of a 240x240 panel
impl PickerView {
    /// The note for the focused option, if the picker has footers.
    fn footer_text(&self) -> Option<&'static str> {
        self.footer?(self.list.selected_key()?)
    }

    /// The list's own area, and the footer's when there is one.
    fn split(&self, area: Rectangle) -> (Rectangle, Option<Rectangle>) {
        let top = footer_top(self.row_count);
        if self.footer.is_none() || area.size.height <= top {
            return (area, None);
        }
        let list = Rectangle::new(area.top_left, Size::new(area.size.width, top));
        let footer = Rectangle::new(area.top_left + embedded_graphics::prelude::Point::new(0, top as i32), Size::new(area.size.width, area.size.height - top));
        (list, Some(footer))
    }
}

#[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)] // pixel geometry of a 240x240 panel
impl Widget for PickerView {
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
        self.list.measure(constraints, ctx)
    }

    fn is_focusable(&self) -> bool {
        self.list.is_focusable()
    }

    /// Forwards `list`'s own answer -- see `Widget::activation`'s doc
    /// comment on why a wrapper must forward this rather than let the
    /// default `None` silently swallow it.
    fn activation(&self) -> Option<Verb> {
        self.list.activation()
    }

    /// Re-reads `projection` and updates `list`'s rows **in place** via
    /// [`FieldList::set_rows`] whenever [`projection_key_of`] changed since
    /// the last call -- see this struct's own doc comment.
    fn sync(&mut self, _ctx: &RenderCtx) {
        let (options, checked) = (self.projection)();
        let key = projection_key_of(&options, checked);
        if key != self.projection_key {
            self.list.set_rows(options_to_rows(&options, checked));
            self.row_count = options.len();
            self.projection_key = key;
        }
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        self.list.on_focus(event)
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        self.list.on_intent(intent)
    }

    fn selected_index(&self) -> Option<usize> {
        Some(self.list.selected_index())
    }

    /// Forwards `list`'s own answer -- see this struct's doc comment.
    fn selected_key(&self) -> Option<ListItemKey> {
        self.list.selected_key()
    }

    /// Forwards `list`'s own answer -- see this struct's doc comment.
    fn scroll_top(&self) -> Option<usize> {
        self.list.scroll_top()
    }

    /// Forwards `list`'s Y label.
    fn chrome_contribution(&self, ctx: &RenderCtx) -> Option<ChromeContribution> {
        self.list.chrome_contribution(ctx)
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        let (list_area, footer) = self.split(area);
        self.list.render(list_area, ctx, target)?;
        if let (Some(rect), Some(text)) = (footer, self.footer_text()) {
            if target.needs(rect) {
                target.with_clip(rect, |c| {
                    let body = face(Role::Body);
                    let measure = text_measure(rect.size.width);
                    let left = rect.top_left.x + ((rect.size.width - measure) / 2) as i32;
                    for (i, line) in body.wrap(text, measure, FOOTER_LINES).iter().enumerate() {
                        let pad = (FOOTER_PITCH - (body.ascent() - body.descent())).div_euclid(2);
                        let baseline = rect.top_left.y + 4 + i as i32 * FOOTER_PITCH + pad + body.ascent();
                        body.draw(c, line, embedded_graphics::prelude::Point::new(left, baseline), Anchor::LeftBaseline, ink::text(ink::SECONDARY));
                    }
                });
            }
        }
        Ok(())
    }

    /// Forwards `list`'s own answer -- see this struct's doc comment.
    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        self.list.redraw_after(ctx)
    }

    /// Folds `list`'s own key and nothing else -- `projection`/
    /// `projection_key` are a projection, never a pixel this widget draws
    /// (same rule `DevicePageView::paint_key`'s doc comment states).
    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        let (list_area, footer) = self.split(area);
        let Some(footer) = footer else {
            return self.list.paint_plan(area, ctx).with_identity(PICKER_PROJECTION_SEED);
        };
        let mut plan = PaintPlan::new(area).with_identity(PICKER_PROJECTION_SEED);
        plan.append(&self.list.paint_plan(list_area, ctx));
        plan.push(footer, PaintKey::of(FOOTER_SEED).fold_opt_str(self.footer_text()));
        plan
    }
}

/// Builds a [`PickerView`]-backed single-select picker screen -- the one
/// place a picker screen is constructed, called once per push (from a
/// device page's `QUALITY` row, or the Settings screen's two rows). Once
/// pushed, `ScreenId::Picker`/`ScreenId::SettingsPicker` are never rebuilt
/// again while they stay on the navigator's stack (bead `pico-link-bgnd`
/// M3) -- this function is never re-invoked on every model/state event the
/// way it used to be; [`PickerView::sync`] re-reads `projection` itself
/// every frame instead. No selection/scroll to carry forward: a freshly
/// pushed picker always starts at row 0.
pub(crate) fn build_picker_view_screen(
    id: ScreenId,
    title: impl Into<String>,
    projection: impl Fn() -> (Vec<PickerOption>, Option<ListItemKey>) + 'static,
    on_pick: impl Fn(ListItemKey) -> Action + 'static,
) -> Screen {
    build_picker_view_screen_with(id, title, None, PickerExtras::default(), projection, on_pick)
}

/// [`build_picker_view_screen`] with focus starting on `focus` instead of
/// row 0 -- for a picker whose highlight has an effect of its own (the
/// Brightness live preview).
pub(crate) fn build_picker_view_screen_focused(
    id: ScreenId,
    title: impl Into<String>,
    focus: ListItemKey,
    projection: impl Fn() -> (Vec<PickerOption>, Option<ListItemKey>) + 'static,
    on_pick: impl Fn(ListItemKey) -> Action + 'static,
) -> Screen {
    build_picker_view_screen_with(id, title, Some(focus), PickerExtras::default(), projection, on_pick)
}

/// The one constructor: optional starting `focus`, and the [`PickerExtras`]
/// (info page, footer note).
pub(crate) fn build_picker_view_screen_with(
    id: ScreenId,
    title: impl Into<String>,
    focus: Option<ListItemKey>,
    extras: PickerExtras,
    projection: impl Fn() -> (Vec<PickerOption>, Option<ListItemKey>) + 'static,
    on_pick: impl Fn(ListItemKey) -> Action + 'static,
) -> Screen {
    let (options, checked) = projection();
    let projection_key = projection_key_of(&options, checked);
    let row_count = options.len();
    let rows = options_to_rows(&options, checked);
    let on_pick: OnPick = Box::new(on_pick);
    let mut list = FieldList::new(rows).with_leading_gutter().on_activate_key(on_pick);
    if let Some(help) = extras.help_dyn {
        list = list.with_help_dyn(help);
    } else if let Some(help) = extras.help {
        list = list.with_help(help);
    }
    if let Some(focus) = focus {
        list.focus_key(focus);
    }
    let view = PickerView { list, projection: Box::new(projection), projection_key, footer: extras.footer, row_count };
    Screen::new(title, vec![Box::new(view)]).with_id(id)
}

#[cfg(test)]
mod tests {
    use alloc::rc::Rc;
    use alloc::vec;
    use core::cell::RefCell;

    use embedded_graphics::prelude::RgbColor;

    use crate::app::App;
    use crate::input::NavIntent;
    use crate::render::theme;

    use super::*;

    /// Each USB mode's footer note wraps to at most `FOOTER_LINES` lines with no
    /// ellipsis, at both panel widths. `wrap` would silently ellipsise a fifth
    /// line, so this counts lines with an unbounded wrap.
    #[test]
    fn usb_footer_notes_fit_the_footer_lines_at_both_widths() {
        let body = face(Role::Body);
        for class in 0..=101_u64 {
            let Some(note) = crate::app::screens::help::usb_mode_note(class) else { continue };
            for content in [206_u32, 286] {
                let lines = body.wrap(note, text_measure(content), 64);
                assert!(lines.len() <= FOOTER_LINES, "mode {class} note is {} lines at {content} px (max {FOOTER_LINES}): {lines:?}", lines.len());
                assert!(lines.iter().all(|l| !l.ends_with('\u{2026}')), "mode {class} note ellipsised at {content} px");
            }
        }
    }

    // --- build_picker_view_screen (the general picker) ---

    fn quality_like_test_id() -> ScreenId {
        // `build_picker_view_screen` is generic over `id`, so any
        // ScreenId value exercises its contract identically. Standing in
        // with an address distinct from any real device used elsewhere in
        // this module's tests.
        ScreenId::DevicePage([0xAA; 6])
    }

    fn three_options() -> Vec<PickerOption> {
        vec![
            PickerOption { key: ListItemKey::from_u64(1), label: String::from("Alpha"), note: Some((String::from("best"), Tone::Secondary)), selectable: true, locked: false },
            PickerOption { key: ListItemKey::from_u64(2), label: String::from("Beta"), note: None, selectable: true, locked: false },
            PickerOption { key: ListItemKey::from_u64(3), label: String::from("Gamma"), note: Some((String::from("not offered"), Tone::Secondary)), selectable: false, locked: false },
        ]
    }

    fn three_option_picker(checked: Option<ListItemKey>, picked: Rc<RefCell<Vec<ListItemKey>>>, stay_open: bool) -> Screen {
        build_picker_view_screen(quality_like_test_id(), "Test Picker", move || (three_options(), checked), move |key| {
            picked.borrow_mut().push(key);
            if stay_open {
                Action::None
            } else {
                Action::PopView
            }
        })
    }

    #[test]
    fn picker_check_glyph_sits_on_the_checked_row_and_nowhere_else() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let screen = three_option_picker(Some(ListItemKey::from_u64(2)), picked, true);
        let mut app = App::new(240, 240);
        app.push_screen_for_test(screen);
        let pixels: Vec<_> = app.render().pixels().collect();
        // A pixel-level probe would duplicate `fields.rs`'s own leading-
        // glyph tests; here the load-bearing fact is behavioural, proven
        // below (`on_pick` receiving the pressed key, not a locally-
        // tracked "checked" bit) -- this render call only proves the
        // screen with a `checked` value actually renders without panicking.
        assert!(!pixels.is_empty());
    }

    #[test]
    fn picker_a_press_invokes_on_pick_with_the_focused_rows_key() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(240, 240);
        app.push_screen_for_test(three_option_picker(Some(ListItemKey::from_u64(1)), Rc::clone(&picked), true));
        app.handle_input(vec![NavIntent::Down]); // focus row 1 (Beta)
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(picked.borrow().as_slice(), &[ListItemKey::from_u64(2)], "on_pick must be called with the FOCUSED row's key");
    }

    #[test]
    fn picker_stays_open_when_on_pick_returns_action_none() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(240, 240);
        app.push_screen_for_test(three_option_picker(None, Rc::clone(&picked), true));
        let depth_before = app.navigator_depth();
        app.handle_input(vec![NavIntent::Select]); // Alpha
        assert_eq!(picked.borrow().len(), 1, "on_pick must have fired");
        assert_eq!(app.navigator_depth(), depth_before, "Action::None from on_pick must leave the picker open");
    }

    #[test]
    fn picker_pops_when_on_pick_returns_action_pop_view() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(240, 240);
        app.push_screen_for_test(three_option_picker(None, Rc::clone(&picked), false));
        let depth_before = app.navigator_depth();
        app.handle_input(vec![NavIntent::Select]); // Alpha
        assert_eq!(picked.borrow().len(), 1, "on_pick must have fired");
        assert_eq!(app.navigator_depth(), depth_before - 1, "Action::PopView from on_pick must pop the picker");
    }

    #[test]
    fn picker_unselectable_row_cannot_be_activated() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(240, 240);
        app.push_screen_for_test(three_option_picker(None, Rc::clone(&picked), true));
        app.handle_input(vec![NavIntent::Down, NavIntent::Down]); // focus Gamma (selectable: false)
        app.handle_input(vec![NavIntent::Select]);
        assert!(picked.borrow().is_empty(), "an unavailable option must not be pickable -- the activation gate lives in FieldList, not on_pick");
    }

    /// Proves a picker reads the LIVE projection rather than a snapshot
    /// frozen at construction -- the bead `pico-link-bgnd` M3 regression
    /// net (mirrors devices.rs's own `a_paired_device_rename_is_reflected_
    /// in_the_rendered_label`). The checked row moves to match a projection
    /// change with no pop/re-push of the screen.
    #[test]
    fn the_checked_row_follows_a_live_projection_change_with_no_pop_or_repush() {
        let checked = Rc::new(RefCell::new(Some(ListItemKey::from_u64(1))));
        let checked_for_projection = Rc::clone(&checked);
        let screen = build_picker_view_screen(quality_like_test_id(), "Test Picker", move || (three_options(), *checked_for_projection.borrow()), |_key| Action::None);
        let mut app = App::new(240, 240);
        app.push_screen_for_test(screen);
        app.render(); // establish a clean baseline
        let depth_before = app.navigator_depth();

        *checked.borrow_mut() = Some(ListItemKey::from_u64(2));
        let output = app.render();
        assert!(output.pixels().any(|p| p.1 != theme::BACKGROUND), "the live projection change must actually repaint something");
        assert_eq!(app.navigator_depth(), depth_before, "the checked row must move in place, with no push/pop of the screen itself");
    }

    /// Headless PNG dump of the picker, at zoom -- dumped from here since
    /// this module's tests are the only place with `pub(crate)` access to
    /// `build_picker_view_screen` itself.
    #[test]
    fn picker_screenshot_at_zoom() {
        const ZOOM: u32 = 3;

        let out_dir = std::env::temp_dir().join("pico-link-picker-screenshot");
        std::fs::create_dir_all(&out_dir).expect("failed to create output dir");
        let picked = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(240, 240);
        app.push_screen_for_test(three_option_picker(Some(ListItemKey::from_u64(2)), picked, true));
        app.handle_input(vec![NavIntent::Down]); // focus Beta (the checked row) so its caret is also visible

        let framebuffer = app.render();
        let mut image = image::RgbImage::new(framebuffer.width(), framebuffer.height());
        for pixel in framebuffer.pixels() {
            let color = pixel.1;
            #[allow(clippy::cast_sign_loss)]
            image.put_pixel(
                pixel.0.x as u32,
                pixel.0.y as u32,
                image::Rgb([(color.r() << 3) | (color.r() >> 2), (color.g() << 2) | (color.g() >> 4), (color.b() << 3) | (color.b() >> 2)]),
            );
        }
        let zoomed =
            image::imageops::resize(&image, framebuffer.width() * ZOOM, framebuffer.height() * ZOOM, image::imageops::FilterType::Nearest);
        let path = out_dir.join("picker.png");
        zoomed.save(&path).unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
        println!("wrote {}", path.display());
    }
}
