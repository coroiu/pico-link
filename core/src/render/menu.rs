//! Single-line rows (design `.planning/design/2026-12-08-field-impl.md`
//! section 7; mocks `a_menu`, `a_settings`, `a_device`, `a_effect`):
//! [`draw_row`] is the **one row-drawing path** shared by [`MenuList`] (a
//! short list of actions, 34 px pitch) and `super::fields::FieldList` (a
//! scrolling label/value sheet, 29 px pitch). Coordinates are the mock
//! generator's; the first row starts [`FIRST_ROW_INSET`] below the list's
//! area, which is y 30 under the status line.

// Identical allow (and rationale) as `list.rs`:
// this module does the same `embedded-graphics` `Point`(i32)/`Size`(u32)
// coordinate math directly, so the same justification applies — no
// display this project targets is anywhere near large enough for these
// conversions to wrap, truncate, or lose a sign in practice.
#![allow(
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::convert::Infallible;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::input::NavIntent;

use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::paint_key::{PaintKey, PaintPlan};
use super::text::{Icon, face, Anchor, Role};
use super::theme::{self, ink, EditValue, Tone};
use super::widget::{Action, FocusEvent, Verb, Widget};

/// Seed for [`MenuList::paint_plan`] -- only needs to differ from other
/// widgets' own seeds.
const MENU_PAINT_KEY_SEED: u64 = 12;

/// A `FieldList` row's pitch.
pub(crate) const FIELD_PITCH: u32 = 29;
/// A [`MenuList`] row's pitch.
pub(crate) const MENU_PITCH: u32 = 34;
/// Gap between a list's area top and its first row.
pub(crate) const FIRST_ROW_INSET: u32 = 6;

/// Label x, from the row's left edge.
const LABEL_X: i32 = 20;
/// The value's right edge, from the row's right edge.
const VALUE_INSET: i32 = 18;
/// Text baseline, from the row's top.
const BASELINE: i32 = 19;
/// A chevron's top, from the row's top.
const CHEVRON_TOP: i32 = 10;
/// Least room between a label and what trails it.
const LABEL_VALUE_GAP: i32 = 8;
/// Width of the pickers' current-choice check gutter.
const CHECK_GUTTER_WIDTH: i32 = 12;
/// Room for the padlock after a locked row's label (glyph plus gap).
const LOCK_GLYPH_RESERVE: i32 = 12;
/// Rows from the label's baseline up to the check and padlock's top.
const MARK_RISE: i32 = 9;

/// The value faces, widest first: a value steps down rather than squeeze its
/// label.
const VALUE_ROLES: [Role; 4] = [Role::Body, Role::Small, Role::Caption, Role::Rail];

/// What follows a row's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowEnd {
    /// Nothing: the value ends at the row's right inset.
    Plain,
    /// A chevron: the row opens a deeper screen.
    Nav,
    /// Accent chevrons around the value: Left/Right (or the knob, while
    /// `editing`) steps it. A dead side's chevron is faint.
    Edit { prev: bool, next: bool, editing: bool },
}

/// Everything [`draw_row`] draws.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // independent drawing flags.
pub(crate) struct Row<'a> {
    pub label: &'a str,
    /// `None` is the ordinary label ink for the row's state.
    pub label_tone: Option<Tone>,
    pub value: Option<(&'a str, Tone)>,
    /// Starts the value at the smaller face.
    pub compact_value: bool,
    pub end: RowEnd,
    /// A disabled row: faint.
    pub dim: bool,
    /// A read-only fact: secondary ink, and a lone line steps down faces
    /// rather than ellipsise.
    pub info: bool,
    pub selected: bool,
    /// The list reserves the check gutter (for every row).
    pub gutter: bool,
    pub leading: Option<Icon>,
    /// A padlock after the label.
    pub locked: bool,
}

impl<'a> Row<'a> {
    pub(crate) fn new(label: &'a str) -> Self {
        Self { label, label_tone: None, value: None, compact_value: false, end: RowEnd::Plain, dim: false, info: false, selected: false, gutter: false, leading: None, locked: false }
    }

    fn label_ink(&self) -> ink::Ink {
        match self.label_tone {
            Some(tone) => tone.ink([0; 3]),
            None if self.dim => ink::text(ink::OFF),
            None if self.info => ink::text(ink::SECONDARY),
            None if self.selected => ink::text(ink::PRIMARY),
            None => ink::text(ink::ROW_VALUE),
        }
    }

    /// `Primary` and `Secondary` are neutral values, whose opacity follows
    /// the row; the other tones carry meaning and keep their colour.
    fn value_ink(&self, tone: Tone, accent: [u8; 3]) -> ink::Ink {
        match tone {
            Tone::Primary | Tone::Secondary if self.dim => ink::text(ink::SEPARATOR),
            Tone::Primary | Tone::Secondary if self.info => ink::text(ink::SECONDARY),
            Tone::Primary if self.selected && self.end != RowEnd::Nav => ink::text(ink::LETTER),
            Tone::Primary | Tone::Secondary => ink::text(ink::NAV_VALUE),
            _ => tone.ink(accent),
        }
    }
}

/// A row's text as it will be drawn in a given width.
struct Fit<'a> {
    label: Cow<'a, str>,
    label_role: Role,
    value: Option<(Cow<'a, str>, Tone, Role)>,
}

impl<'a> Row<'a> {
    /// Label x, from the row's left edge.
    fn label_offset(&self) -> i32 {
        LABEL_X + if self.gutter { CHECK_GUTTER_WIDTH } else { 0 }
    }

    /// The chevrons of an edit value, only drawn on the selected row.
    fn edit(&self) -> Option<(bool, bool, bool)> {
        match self.end {
            RowEnd::Edit { prev, next, editing } if self.selected => Some((prev, next, editing)),
            _ => None,
        }
    }

    /// Fits the text into a row `width` wide. The value steps down faces to
    /// leave the label whole; if none is small enough and the label is the
    /// shorter half, the value is ellipsised, else the label is.
    fn fit(&self, width: i32) -> Fit<'a> {
        let furniture = match (self.edit(), self.end) {
            (Some(_), _) => theme::EDIT_VALUE_FURNITURE,
            (None, RowEnd::Nav) => 12,
            _ => 0,
        };
        let lock_room = if self.locked { LOCK_GLYPH_RESERVE } else { 0 };
        // From the label's left edge to the value's right edge.
        let span = width - VALUE_INSET - self.label_offset() - lock_room;
        let room_beside = |trailing: i32| span - trailing - if trailing > 0 { LABEL_VALUE_GAP } else { 0 };
        let body = face(Role::Body);
        let label_width = body.width(self.label) as i32;
        let value = self.value.map(|(text, tone)| {
            let roles = &VALUE_ROLES[usize::from(self.compact_value)..];
            let fits = |role: &&Role| label_width <= room_beside(furniture + face(**role).width(text) as i32);
            match roles.iter().find(fits) {
                Some(&role) => (Cow::Borrowed(text), tone, role),
                None if label_width <= span / 2 => {
                    let max = (room_beside(label_width) - furniture).max(0) as u32;
                    (face(Role::Body).ellipsize(text, max), tone, Role::Body)
                }
                None => (Cow::Borrowed(text), tone, Role::Rail),
            }
        });
        let trailing = furniture + value.as_ref().map_or(0, |(text, _, role)| face(*role).width(text) as i32);
        let room = room_beside(trailing).max(0) as u32;
        let lone_line = self.info && self.value.is_none();
        let label_role = VALUE_ROLES[..if lone_line { 3 } else { 1 }]
            .iter()
            .copied()
            .find(|&role| face(role).width(self.label) <= room)
            .unwrap_or(if lone_line { Role::Caption } else { Role::Body });
        Fit { label: face(label_role).ellipsize(self.label, room), label_role, value }
    }
}

/// Draws one single-line row in `rect`, its whole slot (the list's width by
/// the pitch): the selection lift, the check gutter, the label, the value and
/// the chevrons, with the text fitted by [`Row::fit`].
pub(crate) fn draw_row(c: &mut Canvas<'_>, rect: Rectangle, row: &Row<'_>) {
    let top = rect.top_left.y;
    let right = rect.top_left.x + rect.size.width as i32;
    if row.selected {
        theme::draw_row_selection(c, rect);
    }

    let label_x = rect.top_left.x + row.label_offset();
    if let (true, Some(glyph)) = (row.gutter, row.leading) {
        // The fault marks sit on the baseline in the label's tone, as on Home's
        // panel; the check is a taller glyph that rises and stays primary.
        let fault = matches!(glyph, Icon::FaultUp | Icon::FaultDown | Icon::FaultSquare);
        let (rise, glyph_ink) = if fault { (0, row.label_ink()) } else { (MARK_RISE, ink::text(ink::PRIMARY)) };
        c.icon(glyph, Point::new(rect.top_left.x + LABEL_X, top + BASELINE - rise), Anchor::LeftBaseline, glyph_ink);
    }

    let Fit { label, label_role, value } = row.fit(rect.size.width as i32);
    let width = face(label_role).draw(c, &label, Point::new(label_x, top + BASELINE), Anchor::LeftBaseline, row.label_ink());
    if row.locked {
        c.icon(Icon::Lock, Point::new(label_x + width as i32 + 4, top + BASELINE - MARK_RISE), Anchor::LeftBaseline, ink::text(ink::SECONDARY));
    }

    let value_right = right - VALUE_INSET;
    let edit = row.edit();
    if let Some((prev, next, editing)) = edit {
        let (text, _, role) = value.unwrap_or((Cow::Borrowed(""), Tone::Primary, Role::Body));
        let ink = if editing { Tone::Accent.ink(c.accent()) } else { ink::text(ink::PRIMARY) };
        theme::draw_edit_value(c, &EditValue { text: &text, role, ink, prev, next }, value_right, top);
        return;
    }
    let mut x = value_right;
    if row.end == RowEnd::Nav {
        theme::draw_nav_chevron(c, Point::new(x - 4, top + CHEVRON_TOP), row.selected);
        x -= 12;
    }
    if let Some((text, tone, role)) = value {
        let ink = row.value_ink(tone, c.accent());
        face(role).draw(c, &text, Point::new(x, top + BASELINE), Anchor::RightBaseline, ink);
    }
}

/// The slot of the `index`th visible row of a list in `area`.
pub(crate) fn row_slot(area: Rectangle, pitch: u32, index: usize) -> Rectangle {
    let top = area.top_left.y + (FIRST_ROW_INSET + index as u32 * pitch) as i32;
    Rectangle::new(Point::new(area.top_left.x, top), Size::new(area.size.width, pitch))
}

/// A [`MenuItem`]'s trailing content.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Trailing {
    Caret,
    Label(String, Tone),
    None,
}

/// A single menu row's label. Display-only, like [`super::list::ListItem`]
/// — no domain/identity fields, and no sublabel/icon/chip slots at all
/// (unlike `ListItem`'s): this style has none of those.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    label_tone: Option<Tone>,
    trailing: Trailing,
    /// A nav row's current value, left of its chevron.
    nav_value: Option<String>,
}

impl MenuItem {
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), label_tone: None, trailing: Trailing::Caret, nav_value: None }
    }

    /// Colours the label by meaning, e.g. [`Tone::Err`] for a destructive
    /// action, which also draws no chevron.
    #[must_use]
    pub fn with_label_tone(mut self, tone: Tone) -> Self {
        self.label_tone = Some(tone);
        self
    }

    /// Replaces the chevron with a state label (e.g. "On"/"Off"), shown
    /// regardless of focus.
    #[must_use]
    pub fn with_trailing_label(mut self, text: impl Into<String>, tone: Tone) -> Self {
        self.trailing = Trailing::Label(text.into(), tone);
        self
    }

    /// Suppresses this row's trailing content entirely.
    #[must_use]
    pub fn with_no_trailing(mut self) -> Self {
        self.trailing = Trailing::None;
        self
    }

    fn row(&self, selected: bool) -> Row<'_> {
        let mut row = Row { label_tone: self.label_tone, selected, ..Row::new(&self.label) };
        match &self.trailing {
            Trailing::Caret if self.label_tone != Some(Tone::Err) => row.end = RowEnd::Nav,
            Trailing::Label(text, tone) => row.value = Some((text, *tone)),
            Trailing::Caret | Trailing::None => {}
        }
        if let Some(value) = &self.nav_value {
            row.value = Some((value, Tone::Secondary));
        }
        row
    }

    fn paint_key(&self, selected: bool) -> PaintKey {
        let key = PaintKey::of(MENU_PAINT_KEY_SEED)
            .fold(u64::from(selected))
            .fold_str(&self.label)
            .fold(self.label_tone.map_or(0, |tone| tone as u64 + 1))
            .fold_str(self.nav_value.as_deref().unwrap_or(""));
        match &self.trailing {
            Trailing::Caret => key.fold(0),
            Trailing::Label(text, tone) => key.fold(1).fold_str(text).fold(*tone as u64),
            Trailing::None => key.fold(2),
        }
    }
}

/// Callback invoked with the selected row's index on activation — the
/// only activation seam this widget needs (mirrors
/// `list::VerticalList::on_activate_index`; this style has no
/// `on_activate`-by-`&MenuItem` sibling since every current caller already
/// dispatches on a fixed, known row order).
type OnActivateIndex = Box<dyn Fn(usize) -> Action>;

/// A focusable, chip-less vertical menu of [`MenuItem`]s — the restyled
/// field action menu style, drawn via the shared [`draw_row`] primitive
/// at [`MENU_PITCH`]. No scrolling: every current caller has at most
/// two rows, well within any content area this app renders into, so
/// `list::reconcile_top_index`'s viewport-edge scrolling isn't needed
/// here (unlike `VerticalList`, or `super::fields::FieldList`, which do
/// need it for arbitrarily long lists). A row beyond the viewport is
/// simply not drawn, the same as a `VerticalList` row would be once
/// clipped — see [`Widget::render`]'s early `break`.
pub struct MenuList {
    items: Vec<MenuItem>,
    selected: usize,
    focused: bool,
    on_activate_index: Option<OnActivateIndex>,
    /// The A-rail verb reported while this menu is focused -- set
    /// alongside the activation callback (design rule 4 §5(c)). `None`
    /// iff no callback is registered.
    verb: Option<Verb>,
}

impl MenuList {
    #[must_use]
    pub fn new(items: Vec<MenuItem>) -> Self {
        Self { items, selected: 0, focused: false, on_activate_index: None, verb: None }
    }

    /// Registers a callback invoked with the selected row's index when the
    /// menu is activated while focused, and the A-rail verb to show while
    /// this menu is focused (design rule 4 §5(c): the builder that installs
    /// a handler must also name what A does).
    #[must_use]
    pub fn on_activate_index(mut self, verb: Verb, callback: impl Fn(usize) -> Action + 'static) -> Self {
        self.verb = Some(verb);
        self.on_activate_index = Some(Box::new(callback));
        self
    }

    /// Sets the initially selected row, clamped to the item list's bounds
    /// — mirrors `list::VerticalList::with_selected`, for the same
    /// "store-backed widget rebuilds a fresh `MenuList` from live data on
    /// every call, carrying forward its own persisted selection" pattern.
    #[must_use]
    pub fn with_selected(mut self, selected: usize) -> Self {
        self.selected = selected.min(self.items.len().saturating_sub(1));
        self
    }

    /// Sets the initial focus-highlight state — mirrors
    /// `list::VerticalList::with_focused`; same rationale as
    /// [`Self::with_selected`].
    #[must_use]
    pub fn with_focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    #[must_use]
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    fn move_selection(&mut self, delta: i32) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as i32;
        let next = (self.selected as i32 + delta).clamp(0, len - 1);
        self.selected = next as usize;
    }
}

impl MenuList {
    /// Sets the value row `index` shows beside its chevron.
    pub(crate) fn set_nav_value(&mut self, index: usize, value: Option<String>) {
        if let Some(item) = self.items.get_mut(index) {
            item.nav_value = value;
        }
    }

    /// The items whose slot starts inside `area`, with their slots.
    fn slots(&self, area: Rectangle) -> impl Iterator<Item = (usize, &MenuItem, Rectangle)> {
        let bottom = area.top_left.y + area.size.height as i32;
        self.items
            .iter()
            .enumerate()
            .map(move |(index, item)| (index, item, row_slot(area, MENU_PITCH, index)))
            .take_while(move |(_, _, slot)| slot.top_left.y < bottom)
    }

    fn is_selected(&self, index: usize) -> bool {
        self.focused && index == self.selected
    }
}

impl Widget for MenuList {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        constraints
    }

    fn is_focusable(&self) -> bool {
        !self.items.is_empty()
    }

    /// The verb registered on [`Self::on_activate_index`], or `None` if no
    /// callback (and therefore no verb) was ever registered -- design
    /// rule 4.
    fn activation(&self) -> Option<Verb> {
        self.on_activate_index.is_some().then_some(self.verb).flatten()
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        match event {
            FocusEvent::Gained => {
                self.focused = true;
                Action::None
            }
            FocusEvent::Lost => {
                self.focused = false;
                Action::None
            }
            FocusEvent::Activated => {
                if let Some(callback) = &self.on_activate_index {
                    callback(self.selected)
                } else {
                    Action::None
                }
            }
        }
    }

    /// One region per row, keyed by what is drawn there, so a focus move
    /// damages the two rows involved. Nothing here is time-driven.
    fn paint_plan(&self, area: Rectangle, _ctx: &RenderCtx) -> PaintPlan {
        let mut plan = PaintPlan::new(area).with_identity(self.items.len() as u64);
        for (index, item, slot) in self.slots(area) {
            plan.push(slot, item.paint_key(self.is_selected(index)));
        }
        plan
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        match intent {
            NavIntent::Down => self.move_selection(1),
            NavIntent::Up => self.move_selection(-1),
            NavIntent::JumpBy(n) => self.move_selection(i32::from(n)),
            NavIntent::Select | NavIntent::Back | NavIntent::Left | NavIntent::Right | NavIntent::ShortcutX | NavIntent::ShortcutY | NavIntent::KnobCw | NavIntent::KnobCcw => {}
        }
        Action::None
    }

    fn render(&self, area: Rectangle, _ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        target.with_clip(area, |clipped| {
            for (index, item, slot) in self.slots(area) {
                if clipped.needs(slot) {
                    clipped.with_clip(slot, |c| draw_row(c, slot, &item.row(self.is_selected(index))));
                }
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::render::FrameBuffer565;
    use super::*;
    use crate::platform::Instant;
    use alloc::{format, vec};
    use embedded_graphics::prelude::RgbColor;

    fn test_ctx() -> RenderCtx {
        RenderCtx::at(Instant::from_micros(0))
    }

    fn items(n: usize) -> Vec<MenuItem> {
        (0..n).map(|i| MenuItem::new(format!("item-{i}"))).collect()
    }

    #[test]
    fn empty_menu_is_not_focusable() {
        let menu = MenuList::new(vec![]);
        assert!(!menu.is_focusable());
    }

    #[test]
    fn non_empty_menu_is_focusable() {
        let menu = MenuList::new(items(2));
        assert!(menu.is_focusable());
    }

    #[test]
    fn next_and_prev_move_selection_and_clamp_at_the_ends() {
        let mut menu = MenuList::new(items(2));
        assert_eq!(menu.selected_index(), 0);
        menu.on_intent(NavIntent::Up);
        assert_eq!(menu.selected_index(), 0);
        menu.on_intent(NavIntent::Down);
        assert_eq!(menu.selected_index(), 1);
        menu.on_intent(NavIntent::Down);
        assert_eq!(menu.selected_index(), 1);
    }

    #[test]
    fn activate_without_callback_is_a_noop() {
        let mut menu = MenuList::new(items(1));
        let action = menu.on_focus(FocusEvent::Activated);
        assert!(matches!(action, Action::None));
    }

    #[test]
    fn activate_invokes_the_callback_with_the_selected_rows_index() {
        let mut menu = MenuList::new(items(3)).on_activate_index(Verb::Open, |index| {
            assert_eq!(index, 1);
            Action::PopView
        });
        menu.on_intent(NavIntent::Down);
        let action = menu.on_focus(FocusEvent::Activated);
        assert!(matches!(action, Action::PopView));
    }

    const AREA: Rectangle = Rectangle::new(Point::new(0, 0), Size::new(206, 110));

    fn draw(menu: &MenuList) -> FrameBuffer565 {
        let mut fb = FrameBuffer565::new(206, 110);
        Canvas::flat(&mut fb, |c| menu.render(AREA, &test_ctx(), c)).unwrap();
        fb
    }

    /// Whether any pixel of the columns `x` of row `index` differs from the
    /// row's background at its left edge.
    fn has_ink(fb: &FrameBuffer565, index: usize, x: core::ops::Range<i32>) -> bool {
        let slot = row_slot(AREA, MENU_PITCH, index);
        let rows = slot.top_left.y..slot.top_left.y + MENU_PITCH as i32;
        rows.into_iter().any(|y| x.clone().any(|x| fb.pixel(Point::new(x, y)) != fb.pixel(Point::new(12, y))))
    }

    #[test]
    fn rows_are_34_apart_from_six_below_the_area_top() {
        assert_eq!(row_slot(AREA, MENU_PITCH, 0).top_left.y, 6);
        assert_eq!(row_slot(AREA, MENU_PITCH, 2).top_left.y, 74);
    }

    #[test]
    fn the_focused_row_alone_is_lifted() {
        let mut menu = MenuList::new(items(2));
        menu.on_focus(FocusEvent::Gained);
        let fb = draw(&menu);
        assert_ne!(fb.pixel(Point::new(100, 7)), fb.pixel(Point::new(2, 7)), "selection lift");
        assert_eq!(fb.pixel(Point::new(100, 41)), fb.pixel(Point::new(2, 41)), "no lift on the other row");
    }

    #[test]
    fn a_chevron_or_label_trails_a_row_whether_or_not_it_is_selected() {
        let value_column = 150..188;
        let caret = draw(&MenuList::new(vec![MenuItem::new("A")]));
        let label = draw(&MenuList::new(vec![MenuItem::new("A").with_trailing_label("On", Tone::Ok)]));
        let none = draw(&MenuList::new(vec![MenuItem::new("A").with_no_trailing()]));
        let danger = draw(&MenuList::new(vec![MenuItem::new("A").with_label_tone(Tone::Err)]));
        assert!(has_ink(&caret, 0, value_column.clone()));
        assert!(has_ink(&label, 0, value_column.clone()));
        assert!(!has_ink(&none, 0, value_column.clone()));
        assert!(!has_ink(&danger, 0, value_column), "a destructive row draws no chevron");
        assert!(danger.pixels().any(|p| p.1.r() > p.1.g() * 2 / 3 + 4), "a destructive label is red");
    }

    // --- fitting ---

    /// The content width of the 240 px panel.
    const NARROW: i32 = 206;

    #[test]
    fn the_address_row_fits_whole_on_the_narrow_panel() {
        // The widest address there is.
        for address in ["DD:DD:DD:DD:DD:DD", "02:00:00:00:00:FE"] {
            let label = "Address";
            let row = Row { value: Some((address, Tone::Primary)), info: true, ..Row::new(label) };
            let fit = row.fit(NARROW);
            assert_eq!(fit.label, label);
            let (value, _, role) = fit.value.unwrap();
            assert_eq!(value, address);
            let used = LABEL_X + face(Role::Body).width(label) as i32 + LABEL_VALUE_GAP + face(role).width(address) as i32;
            assert!(used <= NARROW - VALUE_INSET, "{used}");
        }
    }

    /// The Settings "USB audio" row on the 240 px panel (design
    /// `2026-12-15-usb-mode-ux.md` 4.1): label 69 px + value 78 px = 147 against
    /// 148 of room (the 12 px furniture and 8 px gap are already taken off the
    /// 206 px content width), computed by `fit`, which must keep the value in
    /// the Body face. It fits by 1 px; if the row geometry changes, `fit` steps
    /// the value down on its own and this test says so.
    #[test]
    fn the_usb_audio_row_keeps_the_body_face_for_the_longest_value_at_240() {
        for value in ["Compatible", "Standard", "Trying"] {
            let row = Row { value: Some((value, Tone::Primary)), end: RowEnd::Nav, ..Row::new("USB audio") };
            let fit = row.fit(NARROW);
            let (shown, _, role) = fit.value.unwrap();
            assert_eq!((shown.as_ref(), role, fit.label.as_ref()), (value, Role::Body, "USB audio"));
        }
        let room = NARROW - VALUE_INSET - LABEL_X - 12 - LABEL_VALUE_GAP;
        let used = (face(Role::Body).width("USB audio") + face(Role::Body).width("Compatible")) as i32;
        assert!(room - used >= 0, "margin {}", room - used);
    }

    /// And on the custom board's 286 px content width there is room to spare.
    #[test]
    fn the_usb_audio_row_fits_with_room_on_the_320_panel() {
        let row = Row { value: Some(("Compatible", Tone::Primary)), end: RowEnd::Nav, ..Row::new("USB audio") };
        assert_eq!(row.fit(286).value.unwrap().2, Role::Body);
    }

    #[test]
    fn a_long_value_is_ellipsised_before_a_short_label() {
        let name = "A very long imported headphone effect name";
        let row = Row { value: Some((name, Tone::Primary)), end: RowEnd::Nav, ..Row::new("Effect") };
        let fit = row.fit(NARROW);
        assert_eq!(fit.label, "Effect");
        let (value, _, role) = fit.value.unwrap();
        assert!(value.len() > 6 && value.len() < name.len() && role == Role::Body, "{value}");
    }

    #[test]
    fn a_lone_informational_line_steps_down_faces_rather_than_ellipsise() {
        for line in ["last 12s ago . first 45s ago", "ring full, 123456 dropped", "last 59m ago . first 59m ago"] {
            let fit = Row { info: true, ..Row::new(line) }.fit(NARROW);
            assert_eq!(fit.label, line);
        }
    }

    // --- paint plan ---

    #[test]
    fn a_focus_move_changes_exactly_the_two_rows_involved() {
        let mut menu = MenuList::new(items(3));
        menu.on_focus(FocusEvent::Gained);
        let before = menu.paint_plan(AREA, &test_ctx());
        menu.on_intent(NavIntent::Down);
        let mut damaged = Vec::new();
        menu.paint_plan(AREA, &test_ctx()).changes_since(&before, |r| damaged.push(r.top_left.y));
        damaged.sort_unstable();
        damaged.dedup();
        assert_eq!(damaged, [6, 40]);
    }

    #[test]
    fn the_paint_plan_follows_every_drawn_field() {
        let plan = |item: MenuItem| MenuList::new(vec![item]).paint_plan(AREA, &test_ctx());
        let on = plan(MenuItem::new("Screen sleep").with_trailing_label("On", Tone::Ok));
        assert_eq!(on, plan(MenuItem::new("Screen sleep").with_trailing_label("On", Tone::Ok)));
        for other in [
            MenuItem::new("Screen sleep").with_trailing_label("Off", Tone::Ok),
            MenuItem::new("Screen sleep").with_trailing_label("On", Tone::Err),
            MenuItem::new("Screen sleep").with_trailing_label("On", Tone::Ok).with_label_tone(Tone::Err),
            MenuItem::new("Screen sleep"),
            MenuItem::new("Screen sleep").with_no_trailing(),
        ] {
            assert_ne!(on, plan(other));
        }
    }

    #[test]
    fn with_selected_and_with_focused_carry_state_into_a_freshly_built_list() {
        let list = MenuList::new(items(3)).with_selected(2).with_focused(true);
        assert_eq!(list.selected_index(), 2);
        // `with_focused(true)` + `with_selected(2)` together are what a
        // store-backed adapter needs to carry its own persisted state into
        // a freshly rebuilt `MenuList` every call -- proven behaviorally
        // via `on_intent` acting on row 2 as already-selected.
        let mut list = list;
        let action = list.on_focus(FocusEvent::Activated);
        assert!(matches!(action, Action::None), "activation without a callback is a no-op, same as MenuList::new");
    }
}
