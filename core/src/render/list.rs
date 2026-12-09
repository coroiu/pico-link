//! A scrolling vertical list widget — the core content widget proving the
//! render core end-to-end (`VerticalMenu` is the salvaged concept,
//! reimplemented on `embedded-graphics` instead of the retired RGBA
//! rasterizer).
//!
//! [`ListItem`] is a display-only row shape, deliberately decoupled from
//! any application domain model — the widget layer shouldn't know about
//! whatever data a call site's list actually represents. A domain-specific
//! view maps its own model into `ListItem`s before handing them here.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use core::convert::Infallible;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::input::NavIntent;

use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::paint::Paint;
use super::paint_key::{PaintKey, PaintPlan};
use super::text::{face, Anchor, Icon, Role};
use super::theme::{self, ink};
use super::widget::{Action, FocusEvent, Verb, Widget};

/// Seed for [`VerticalList::paint_plan`]'s region keys -- only needs to
/// differ from other widgets' own seeds.
const LIST_PAINT_KEY_SEED: u64 = 11;

/// An opaque row-identity key, supplied by the call site — e.g. a
/// Bluetooth device's 6-byte address. `Copy`/allocation-free by design:
/// `core` is `no_std` + `alloc`, and identity needs to be cheap to carry
/// around and compare on every rebuild of a live-data-backed list, so this
/// is a fixed-size byte key rather than a `String`/`Vec`-backed one.
///
/// This is what lets [`VerticalList::with_selected_identity`] resolve a
/// row's *position* across a rebuild instead of trusting a caller-supplied
/// index, which is the actual bug this type exists to close — see that
/// method's doc comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListItemKey([u8; 8]);

impl ListItemKey {
    /// Builds a key from a raw 8-byte value. `const fn` so callers can
    /// define sentinel keys (e.g. a fixed row that isn't backed by any
    /// domain entity) as `const`s.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 8]) -> Self {
        Self(bytes)
    }

    /// Builds a key from a `u64` id, little-endian.
    #[must_use]
    pub const fn from_u64(id: u64) -> Self {
        Self(id.to_le_bytes())
    }

    /// Recovers the `u64` id a [`Self::from_u64`]-built key was constructed
    /// from. Meaningless for a key built any other way (e.g.
    /// [`Self::from`]'s device-address widening) -- callers only use this
    /// on keys they know came from `from_u64` in the first place (e.g. a
    /// settings picker's `on_pick`, which only ever sees keys it minted
    /// itself via `from_u64`).
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        u64::from_le_bytes(self.0)
    }
}

impl From<[u8; 6]> for ListItemKey {
    /// Widens a 6-byte Bluetooth device address into a key by
    /// zero-padding the top two bytes. Those two bytes are never `0xFF`
    /// for a real device address wrapped this way (a real address can be
    /// anything in its own 6 bytes, but this conversion always leaves
    /// bytes `[6]`/`[7]` at `0`), so a key built via
    /// [`ListItemKey::from_bytes`] with those two bytes non-zero (e.g.
    /// `[0xFF; 8]`, used by `pico_link_core::app` for its non-device
    /// "Scan" row) can never collide with a real device's key.
    fn from(addr: [u8; 6]) -> Self {
        let mut bytes = [0_u8; 8];
        bytes[..6].copy_from_slice(&addr);
        Self(bytes)
    }
}

/// A single displayable row. Display-only: no domain fields beyond an
/// optional identity key — just what a `VerticalList` needs to draw a row
/// and (if the caller supplies one) resolve its position by identity
/// rather than index across a rebuild.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub label: String,
    pub sublabel: Option<String>,
    /// Draws `sublabel` as a good status: a dot and the text, both in the
    /// OK colour (e.g. `Connected`).
    pub ok_status: bool,
    /// A 4-bar signal-strength glyph (`0..=4`) at the row's right edge,
    /// where it replaces the navigation chevron.
    pub signal_bars: Option<u8>,
    /// This row's stable identity, if the caller has one (e.g. a
    /// Bluetooth device address). `None` for rows with no natural
    /// identity (a static menu row, a transient placeholder) — such rows
    /// keep falling back to index-based selection carry-forward, see
    /// [`VerticalList::with_selected_identity`].
    pub key: Option<ListItemKey>,
    /// Overrides the list's default `Verb` (set on [`VerticalList::
    /// on_activate`]/[`VerticalList::on_activate_index`]) for this row
    /// specifically — e.g. Devices' paired-device rows say `open` while
    /// its "Pair new headphones" row says `pair` (design rule 4 §5(c)).
    /// `None` (the default) means "use the list's default verb".
    verb: Option<super::widget::Verb>,
    /// Forces this row's `Widget::activation()` to `None` regardless of
    /// `verb`/the list's default — for a row that is present in the list
    /// but is not actually activatable (e.g. the wizard scan list's
    /// "Showing N of M" backstop readout row). `true` (activatable) by
    /// default, so every existing caller is unaffected. See [`Self::inert`].
    activatable: bool,
}

impl ListItem {
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            sublabel: None,
            ok_status: false,
            signal_bars: None,
            key: None,
            verb: None,
            activatable: true,
        }
    }

    #[must_use]
    pub fn with_sublabel(mut self, sublabel: impl Into<String>) -> Self {
        self.sublabel = Some(sublabel.into());
        self
    }

    /// A sub-line drawn as a good status — see [`Self::ok_status`].
    #[must_use]
    pub fn with_ok_sublabel(mut self, sublabel: impl Into<String>) -> Self {
        self.sublabel = Some(sublabel.into());
        self.ok_status = true;
        self
    }

    /// Adds the signal glyph — see [`Self::signal_bars`]. A level above 4
    /// draws as 4.
    #[must_use]
    pub fn with_signal_bars(mut self, level: u8) -> Self {
        self.signal_bars = Some(level);
        self
    }

    /// Tags this row with a stable identity key — see [`ListItem::key`].
    #[must_use]
    pub fn with_key(mut self, key: ListItemKey) -> Self {
        self.key = Some(key);
        self
    }

    /// Overrides the list's default A-rail verb for this row specifically
    /// — see [`Self::verb`]'s doc comment.
    #[must_use]
    pub fn with_verb(mut self, verb: super::widget::Verb) -> Self {
        self.verb = Some(verb);
        self
    }

    /// This row's own A-rail verb override, if any (test accessor).
    #[cfg(test)]
    pub(crate) fn verb_override(&self) -> Option<super::widget::Verb> {
        self.verb
    }

    /// Marks this row as never activatable, regardless of the list's
    /// default verb or any per-row [`Self::with_verb`] override — see
    /// [`Self::activatable`]'s doc comment. A `VerticalList`'s rows are
    /// normally uniform in kind (unlike `FieldList`'s `Action`/`Readonly`
    /// split), so this exists only for the rare non-device backstop row
    /// mixed into an otherwise-activatable list.
    #[must_use]
    pub fn inert(mut self) -> Self {
        self.activatable = false;
        self
    }
}

/// Row pitch (design `.planning/design/2026-12-08-field-impl.md` section 7,
/// two-line rows). All offsets below are the mock's.
pub const ROW_HEIGHT: u32 = 42;
/// Rows between the top of the list's area and its first row.
pub const LIST_TOP_PAD: u32 = 6;
/// Rows kept free under the list for its footer.
const FOOTER_RESERVE: u32 = 20;
/// The footer's baseline, up from the bottom of the area.
const FOOTER_LIFT: i32 = 10;
/// Left edge of the label, sub-line and footer.
const TEXT_X: i32 = 20;
const LABEL_BASELINE: i32 = 18;
const SUB_BASELINE: i32 = 32;
/// The signal glyph's left edge, in from the row's right edge.
const BARS_INSET: i32 = 40;
const BARS_TOP: i32 = 12;
/// The chevron's left edge, in from the row's right edge.
const CHEVRON_INSET: i32 = 22;
const CHEVRON_TOP: i32 = 14;
/// The scroll track's left edge, in from the row's right edge.
const TRACK_INSET: i32 = 5;

/// Reconciles a list's scroll-top **row index** against a newly resolved
/// selection — the "only scroll at the viewport edges" rule, replacing
/// the retired `scroll_offset_for_selection`/
/// `VerticalList::scroll_for_viewport` (see their old doc comments' git
/// history for why this file used to pin the selected row to the
/// viewport's bottom edge on every render — a `selected`-only pure
/// function had no way to know the list *hadn't* scrolled off past that
/// row, only where it currently is).
///
/// Index-based (rows, not pixels) so it's resolution-independent — the
/// caller multiplies by whatever its row height is (`ROW_HEIGHT` here, a
/// pixel-range variant for other views' per-field scrolling needs).
///
/// # Why this runs at render time, not in `on_intent`
///
/// `on_intent` only knows the selection *delta* (`NavIntent::Down`/
/// `Up`/`JumpBy`) — it has no idea how many rows the viewport can
/// currently show (`area.size.height` is a render-time input, passed to
/// `Widget::render`, never to `Widget::on_intent`). This function is
/// therefore called from `render`, fed whatever `top_index` was
/// persisted from the *previous* render — **not** a design smell to
/// "fix" by threading `visible_rows` through `on_intent` instead: the
/// rule below is an idempotent clamp (calling it twice in a row with
/// the same inputs returns the same `top`), so re-running it every
/// render is exactly as correct as running it once per intent would be,
/// just simpler (one call site, no risk of `on_intent` and `render`
/// disagreeing about `visible_rows` if the viewport is ever resized).
/// **Do not** move this into `on_intent` — that would reintroduce the
/// "no viewport dimensions available" problem this design sidesteps.
///
/// # The rule
///
/// - No items: top is always `0`.
/// - `prev_top` is first clamped to `max_top` (`item_count -
///   visible_rows`, floored at `0`) — handles the list having shrunk
///   since the last render (e.g. a deletion), so a stale `top` can't
///   leave blank space below the last row.
/// - If `selected` is above the current window (`selected < top`):
///   scroll up exactly enough to make it the *first* visible row.
/// - If `selected` is below the current window (`selected >= top +
///   visible_rows`): scroll down exactly enough to make it the *last*
///   visible row.
/// - Otherwise (`selected` is already somewhere inside `[top, top +
///   visible_rows)`): **`top` is left unchanged.** This is the actual
///   fix — the old pin-to-bottom formula recomputed a fresh scroll
///   position from `selected` alone on every call, so moving the
///   selection *up* while it was still fully visible re-pinned it to
///   the viewport's bottom edge anyway (repro: move down, then back up
///   one row — the row above was already on screen, yet the old code
///   scrolled the list to redraw it at the bottom).
#[must_use]
pub(crate) fn reconcile_top_index(prev_top: usize, selected: usize, visible_rows: usize, item_count: usize) -> usize {
    if item_count == 0 {
        return 0;
    }
    let visible_rows = visible_rows.max(1);
    let max_top = item_count.saturating_sub(visible_rows);
    let mut top = prev_top.min(max_top);

    if selected < top {
        top = selected;
    } else if selected >= top + visible_rows {
        top = selected - visible_rows + 1;
    }
    // else: selected is already visible within the current window --
    // leave `top` unchanged. THE FIX.

    top.min(max_top)
}

/// The 4-bar signal glyph with its box's top left at `at`: bars 3 px wide on
/// a 5 px pitch, 4 to 13 px tall, the unlit ones faint.
fn draw_bars(c: &mut Canvas<'_>, at: Point, level: u8) {
    for i in 0..4_u8 {
        let height = 4 + i32::from(i) * 3;
        let alpha = if i < level { ink::PRIMARY } else { ink::percent(22) };
        let bar = Rectangle::new(at + Point::new(i32::from(i) * 5, 13 - height), Size::new(3, height.unsigned_abs()));
        c.fill_rrect(bar, 0, Paint::Ink(ink::text(alpha)));
    }
}

/// Draws one row into its slot `row` (the content's width by [`ROW_HEIGHT`]).
fn draw_row(c: &mut Canvas<'_>, row: Rectangle, item: &ListItem, selected: bool) {
    let at = row.top_left;
    let right = at.x + row.size.width as i32;
    if selected {
        theme::draw_row_selection(c, row);
    }

    // The right-hand slot is reserved whether or not it is filled on this
    // frame, so focus never moves a label's truncation point.
    let slot_left = if item.signal_bars.is_some() { right - BARS_INSET - 8 } else { right - CHEVRON_INSET - 6 };
    let width = |x: i32| u32::try_from(slot_left - x).unwrap_or(0);

    let label = face(Role::Row);
    let x = at.x + TEXT_X;
    let alpha = if selected { ink::PRIMARY } else { ink::ROW };
    label.draw(c, &label.ellipsize(&item.label, width(x)), Point::new(x, at.y + LABEL_BASELINE), Anchor::LeftBaseline, ink::text(alpha));

    if let Some(sublabel) = item.sublabel.as_deref() {
        let sub = face(Role::Caption);
        let (x, colour) = if item.ok_status {
            let dot = Rectangle::new(Point::new(x + 1, at.y + 26), Size::new(5, 5));
            c.fill_rrect(dot, 40, Paint::Ink(ink::of(ink::OK, ink::PRIMARY)));
            (x + 11, ink::of(ink::OK, ink::percent(95)))
        } else {
            (x, ink::text(ink::HALF))
        };
        sub.draw(c, &sub.ellipsize(sublabel, width(x)), Point::new(x, at.y + SUB_BASELINE), Anchor::LeftBaseline, colour);
    }

    if let Some(level) = item.signal_bars {
        draw_bars(c, Point::new(right - BARS_INSET, at.y + BARS_TOP), level);
    } else if selected && item.activatable {
        let at = Point::new(right - CHEVRON_INSET, at.y + CHEVRON_TOP);
        c.icon(Icon::ChevronRight9, at, Anchor::LeftBaseline, ink::text(ink::SECONDARY));
    }
}

/// Everything `draw_row` reads. `key`/`verb` are not pixels.
fn row_key(item: &ListItem, selected: bool) -> PaintKey {
    PaintKey::of(LIST_PAINT_KEY_SEED)
        .fold_str(&item.label)
        .fold_opt_str(item.sublabel.as_deref())
        .fold(u64::from(item.ok_status))
        .fold(item.signal_bars.map_or(0, |level| u64::from(level) + 1))
        .fold(u64::from(item.activatable))
        .fold(u64::from(selected))
}

/// Where a frame's rows land: the first row shown and how many fit.
#[derive(Clone, Copy)]
struct Layout {
    area: Rectangle,
    top: usize,
    visible: usize,
}

impl Layout {
    /// The slot of the `n`th visible row.
    fn slot(&self, n: usize) -> Rectangle {
        let y = self.area.top_left.y + (LIST_TOP_PAD + n as u32 * ROW_HEIGHT) as i32;
        Rectangle::new(Point::new(self.area.top_left.x, y), Size::new(self.area.size.width, ROW_HEIGHT))
    }

    /// The scroll track beside the rows.
    fn track(&self) -> Rectangle {
        let x = self.area.top_left.x + self.area.size.width as i32 - TRACK_INSET;
        let height = (self.visible as u32 * ROW_HEIGHT).saturating_sub(2);
        Rectangle::new(Point::new(x, self.slot(0).top_left.y), Size::new(2, height))
    }
}

/// Callback invoked with the selected item on activation. Named as a type
/// alias purely to keep `VerticalList`'s field type readable.
type OnActivate = Box<dyn Fn(&ListItem) -> Action>;

/// Callback invoked with the selected row's **index** on activation. See
/// [`VerticalList::on_activate_index`]'s doc comment for why this exists
/// alongside [`OnActivate`].
type OnActivateIndex = Box<dyn Fn(usize) -> Action>;

/// Callback invoked with the selected row's **identity key** on activation.
/// See [`VerticalList::on_activate_key`]'s doc comment for why this exists
/// alongside [`OnActivate`]/[`OnActivateIndex`].
type OnActivateKey = Box<dyn Fn(ListItemKey) -> Action>;

/// A focusable, scrollable vertical list of [`ListItem`]s. Moves its
/// internal selection in response to `NavIntent::{Up,Down,JumpBy}` via
/// `Widget::on_intent`, auto-scrolling to keep the selection visible (only
/// at the viewport edges — see [`reconcile_top_index`]); fires its
/// `on_activate`/`on_activate_index` callback (if any) when activated
/// while focused.
pub struct VerticalList {
    items: Vec<ListItem>,
    selected: usize,
    /// The row index currently scrolled to the top of the viewport.
    /// `Cell`, not a plain field: `Widget::render` takes `&self` but still
    /// needs to persist this across calls (see [`reconcile_top_index`]'s
    /// doc comment on why the reconciliation runs in `render`, not
    /// `on_intent`).
    top_index: Cell<usize>,
    focused: bool,
    on_activate: Option<OnActivate>,
    on_activate_index: Option<OnActivateIndex>,
    /// A live-model-backed alternative to [`Self::on_activate`]/
    /// [`Self::on_activate_index`] -- invoked with the selected row's
    /// [`ListItemKey`] rather than its `ListItem`/index, for a long-lived
    /// list (bead `pico-link-bgnd` M2) whose callback resolves that key
    /// back to a live domain entity at *press time* instead of closing over
    /// a snapshot captured when the list was last rebuilt. See
    /// `crate::app::screens::devices::build_devices_screen`'s
    /// `on_activate_key` callback for the pattern.
    on_activate_key: Option<OnActivateKey>,
    /// The A-rail verb reported for a selected row that has no per-row
    /// [`ListItem::with_verb`] override -- set alongside whichever
    /// activation callback is registered (design rule 4 §5(c): "you
    /// cannot install a handler without naming it"). `None` iff no
    /// callback is registered, which is also when [`Widget::activation`]
    /// must report `None` (an unactivatable list has no verb to report).
    default_verb: Option<Verb>,
    /// A hint under the rows, longest form first; see [`Self::with_footer`].
    footer: Option<[String; 2]>,
}

impl VerticalList {
    #[must_use]
    pub fn new(items: Vec<ListItem>) -> Self {
        Self {
            items,
            selected: 0,
            top_index: Cell::new(0),
            focused: false,
            on_activate: None,
            on_activate_index: None,
            on_activate_key: None,
            default_verb: None,
            footer: None,
        }
    }

    /// Registers a callback invoked with the selected `ListItem` when the
    /// list is activated (joystick press, button A / `NavIntent::Select`)
    /// while focused, and the A-rail verb to show while this list is
    /// focused (overridable per row via [`ListItem::with_verb`]) —
    /// design rule 4 §5(c): the builder that installs a handler must also
    /// name what A does, so the two can never drift apart. Typically used
    /// to return `Action::PushView(...)`.
    #[must_use]
    pub fn on_activate(mut self, verb: Verb, callback: impl Fn(&ListItem) -> Action + 'static) -> Self {
        self.default_verb = Some(verb);
        self.on_activate = Some(Box::new(callback));
        self
    }

    /// Registers a callback invoked with the selected row's **index** (not
    /// its `ListItem`) when the list is activated while focused.
    ///
    /// An index-keyed alternative to [`Self::on_activate`], for callers
    /// with a fixed, known-shape menu (e.g. a home screen's static rows)
    /// that need to dispatch on *which row* was activated. The point of
    /// adding this
    /// rather than reusing `on_activate` is what it *prevents*: matching
    /// against `ListItem::label` (arbitrary, human-facing display text) to
    /// decide what a row does is fragile — a copy tweak to a row's wording
    /// would silently break its activation behavior with no compiler
    /// error. An index into a caller-known, fixed row order has no such
    /// failure mode.
    ///
    /// Takes precedence over `on_activate` if both happen to be set —
    /// activation only ever fires one callback, never both.
    #[must_use]
    pub fn on_activate_index(mut self, verb: Verb, callback: impl Fn(usize) -> Action + 'static) -> Self {
        self.default_verb = Some(verb);
        self.on_activate_index = Some(Box::new(callback));
        self
    }

    /// Registers a callback invoked with the selected row's **identity
    /// key** (not its index or `ListItem`) when the list is activated while
    /// focused.
    ///
    /// The live-widgets counterpart to [`Self::on_activate_index`] (bead
    /// `pico-link-bgnd` M2): a long-lived list that is updated in place via
    /// [`Self::set_items`] rather than rebuilt can have its selected row's
    /// *index* mean a different device by the time a press is actually
    /// handled (the list's own selection index is a UI-thread concept that
    /// can drift from a domain index the instant the model reorders without
    /// a fresh render in between -- keys don't drift, because they are
    /// domain identity, not position). A callback registered here should
    /// resolve the key back to a live entity by reading the caller's own
    /// model handle at the moment it actually runs, not from a value
    /// captured when this list was constructed -- see
    /// `crate::app::screens::devices::build_devices_screen`'s callback for
    /// the pattern.
    ///
    /// Takes precedence over both [`Self::on_activate`] and
    /// [`Self::on_activate_index`] if more than one happens to be set --
    /// activation only ever fires one callback, never more than one.
    #[must_use]
    pub fn on_activate_key(mut self, verb: Verb, callback: impl Fn(ListItemKey) -> Action + 'static) -> Self {
        self.default_verb = Some(verb);
        self.on_activate_key = Some(Box::new(callback));
        self
    }

    /// Replaces this list's rows **in place**, preserving the current
    /// selection by [`ListItemKey`] identity with an index-based fallback --
    /// exactly [`Self::with_selected_identity`]'s rule, moved into a setter
    /// so a long-lived list (bead `pico-link-bgnd` M2) can be updated on a
    /// live model change instead of being reconstructed from scratch. The
    /// scroll-top row (`self.top_index`) is left untouched: [`Widget::
    /// render`]'s own `reconcile_top_index` call clamps it to the new item
    /// count/viewport on the very next render, the same way a fresh
    /// [`Self::with_scroll_top`] value is only ever a hint that gets
    /// reconciled there, so there is nothing for this method to fix up
    /// itself.
    pub fn set_items(&mut self, items: Vec<ListItem>) {
        let prev_key = self.selected_key();
        let prev_index = self.selected;
        self.items = items;
        self.selected = prev_key
            .and_then(|key| self.items.iter().position(|item| item.key == Some(key)))
            .unwrap_or_else(|| prev_index.min(self.items.len().saturating_sub(1)));
    }

    /// Sets the initially selected row, clamped to the item list's bounds.
    ///
    /// Used by store-backed widgets (e.g. a list view backed by live
    /// application data) that rebuild a fresh `VerticalList` from live
    /// data on every render call
    /// but need to carry forward the persistent selection they track
    /// themselves — `VerticalList::new` alone always starts at `0`.
    #[must_use]
    pub fn with_selected(mut self, selected: usize) -> Self {
        self.selected = selected.min(self.items.len().saturating_sub(1));
        self
    }

    /// Sets the initially selected row by **identity**, with an
    /// index-based fallback — the fix for the defect `with_selected`
    /// (index-only) has: a store-backed list rebuilt from live data on
    /// every model change (the devices screen driven by Bluetooth
    /// inquiry results, e.g.) can grow, shrink, or reorder between builds,
    /// and a plain index into the *new* list no longer points at the row
    /// the user was actually looking at.
    ///
    /// `prev_key` is the outgoing widget's [`Self::selected_key`] (`None`
    /// if it had no keyed row selected, e.g. the very first build).
    /// `prev_index` is the outgoing widget's plain [`Self::selected_index`],
    /// used only as the fallback below.
    ///
    /// # The rule
    ///
    /// - If `prev_key` is `Some` and some row in the freshly built `items`
    ///   carries that same key: select **that row**, wherever it now sits.
    ///   This is the actual point of this method — inserting or removing
    ///   *other* rows around the selected one must never move the
    ///   selection, and a rebuild (e.g. a late name arriving for an
    ///   existing device, replacing that row's label in place) that keeps
    ///   the same key at the same index is naturally a no-op here too.
    /// - Otherwise — `prev_key` is `None` (first build, or the caller has
    ///   no identity for this list), or the key it names is no longer
    ///   present (the previously selected row was removed / timed out) —
    ///   fall back to **clamping `prev_index` to the new list's bounds**
    ///   (`prev_index.min(items.len().saturating_sub(1))`). This is a
    ///   deliberate "clamp to the nearest surviving position" rule, not a
    ///   reset to row `0`: if the selected row was near the bottom of a
    ///   long list and vanished, landing back at row 0 would be just as
    ///   disorienting as an unrelated selection jump, so the fallback
    ///   keeps the cursor at roughly the same *place* in the list instead.
    #[must_use]
    pub fn with_selected_identity(mut self, prev_key: Option<ListItemKey>, prev_index: usize) -> Self {
        self.selected = prev_key
            .and_then(|key| self.items.iter().position(|item| item.key == Some(key)))
            .unwrap_or_else(|| prev_index.min(self.items.len().saturating_sub(1)));
        self
    }

    /// The currently selected row's identity key, if it has one — the
    /// `prev_key` a caller reads back before rebuilding this widget from
    /// scratch, to pass into the replacement's
    /// [`Self::with_selected_identity`]. `None` if the list is empty or
    /// the selected row was never tagged with [`ListItem::with_key`].
    #[must_use]
    pub fn selected_key(&self) -> Option<ListItemKey> {
        self.items.get(self.selected).and_then(|item| item.key)
    }

    /// Sets the initial focus-highlight state. Same rationale as
    /// `with_selected`: a caller that rebuilds this widget fresh per render
    /// still needs to carry forward focus state it tracks itself.
    #[must_use]
    pub fn with_focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Sets the initial scroll-top row index — the scroll-position
    /// counterpart to [`Self::with_selected`]/[`Self::with_selected_identity`].
    /// A caller that rebuilds a fresh `VerticalList` from live data on
    /// every render call reads back the outgoing widget's
    /// [`Widget::scroll_top`] and carries it forward here, so an
    /// unrelated model event doesn't snap a scrolled list back to the
    /// top (see `Widget::scroll_top`'s doc comment for the failure mode
    /// this closes). `render`'s own `reconcile_top_index` call still
    /// clamps this to the current item count/viewport on the very next
    /// render, so an out-of-range value here is harmless.
    #[must_use]
    pub fn with_scroll_top(self, top: usize) -> Self {
        self.top_index.set(top);
        self
    }

    /// A muted line under the rows: `full` where it fits, else `short`.
    #[must_use]
    pub fn with_footer(mut self, full: impl Into<String>, short: impl Into<String>) -> Self {
        self.footer = Some([full.into(), short.into()]);
        self
    }

    #[must_use]
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    #[must_use]
    pub fn is_focused(&self) -> bool {
        self.focused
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

impl VerticalList {
    /// The footer form that fits `area`.
    fn footer_text(&self, area: Rectangle) -> Option<&str> {
        let [full, short] = self.footer.as_ref()?;
        let room = area.size.width.saturating_sub(TEXT_X as u32 + 4);
        Some(if face(Role::Caption).width(full) <= room { full } else { short })
    }

    /// Resolves the scroll position for `area` ("only scroll at the viewport
    /// edges", see [`reconcile_top_index`]). Idempotent, so the paint plan
    /// and the render that follows it agree.
    fn layout(&self, area: Rectangle) -> Layout {
        let reserve = LIST_TOP_PAD + if self.footer.is_some() { FOOTER_RESERVE } else { 0 };
        let visible = (area.size.height.saturating_sub(reserve) / ROW_HEIGHT).max(1) as usize;
        let top = reconcile_top_index(self.top_index.get(), self.selected, visible, self.items.len());
        self.top_index.set(top);
        Layout { area, top, visible }
    }

    /// [`Widget::render`], on a canvas already clipped to `area`. Each slot
    /// is final once its row and its piece of the scroll track are drawn, so
    /// it is released there; the footer is below the last slot.
    fn render_clipped(&self, area: Rectangle, c: &mut Canvas<'_>) {
        #[cfg(test)]
        if !super::finality::probe::slot_release() {
            return self.render_clipped_legacy(area, c);
        }
        let layout = self.layout(area);
        let scroll = (self.items.len() > layout.visible).then(|| {
            let track = layout.track();
            let length = track.size.height;
            let thumb = (length * layout.visible as u32 / self.items.len() as u32).max(8).min(length);
            let hidden = (self.items.len() - layout.visible) as u32;
            (track, (length - thumb) * layout.top as u32 / hidden, thumb)
        });
        for (n, (index, item)) in self.items.iter().enumerate().skip(layout.top).take(layout.visible).enumerate() {
            let slot = layout.slot(n);
            if c.needs(slot) {
                c.with_clip(slot, |c| {
                    draw_row(c, slot, item, self.focused && index == self.selected);
                    if let Some((track, thumb_top, thumb)) = scroll {
                        theme::draw_scroll_indicator(c, track, thumb_top, thumb);
                    }
                });
            }
            c.release(slot.top_left.y + slot.size.height as i32);
        }

        if let Some(text) = self.footer_text(area) {
            let at = Point::new(area.top_left.x + TEXT_X, area.top_left.y + area.size.height as i32 - FOOTER_LIFT);
            face(Role::Caption).draw(c, text, at, Anchor::LeftBaseline, ink::text(ink::HINT));
        } else {
            // Nothing is drawn below the last slot.
            c.release(area.top_left.y + area.size.height as i32);
        }
    }

    /// The paint order before per-slot release, kept to prove the new one
    /// changes no pixel.
    #[cfg(test)]
    fn render_clipped_legacy(&self, area: Rectangle, c: &mut Canvas<'_>) {
        let layout = self.layout(area);
        for (n, (index, item)) in self.items.iter().enumerate().skip(layout.top).take(layout.visible).enumerate() {
            let slot = layout.slot(n);
            if c.needs(slot) {
                draw_row(c, slot, item, self.focused && index == self.selected);
            }
        }

        if self.items.len() > layout.visible {
            let track = layout.track();
            let length = track.size.height;
            let thumb = (length * layout.visible as u32 / self.items.len() as u32).max(8).min(length);
            let hidden = (self.items.len() - layout.visible) as u32;
            theme::draw_scroll_indicator(c, track, (length - thumb) * layout.top as u32 / hidden, thumb);
        }

        if let Some(text) = self.footer_text(area) {
            let at = Point::new(area.top_left.x + TEXT_X, area.top_left.y + area.size.height as i32 - FOOTER_LIFT);
            face(Role::Caption).draw(c, text, at, Anchor::LeftBaseline, ink::text(ink::HINT));
        }
    }
}

impl Widget for VerticalList {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        // A list fills whatever vertical space its screen gives it; it
        // manages overflow itself via scrolling, not by requesting more
        // height than is on offer.
        constraints
    }

    fn is_focusable(&self) -> bool {
        !self.items.is_empty()
    }

    /// The selected row's verb (per-row [`ListItem::with_verb`] override,
    /// else the list's own [`Self::on_activate`]/[`Self::on_activate_index`]
    /// default), or `None` if either no activation callback was ever
    /// registered or the selected row was explicitly marked
    /// [`ListItem::inert`] -- design rule 4.
    fn activation(&self) -> Option<Verb> {
        if self.on_activate.is_none() && self.on_activate_index.is_none() && self.on_activate_key.is_none() {
            return None;
        }
        let item = self.items.get(self.selected)?;
        if !item.activatable {
            return None;
        }
        item.verb.or(self.default_verb)
    }

    fn selected_index(&self) -> Option<usize> {
        Some(self.selected)
    }

    fn selected_key(&self) -> Option<ListItemKey> {
        VerticalList::selected_key(self)
    }

    fn scroll_top(&self) -> Option<usize> {
        Some(self.top_index.get())
    }

    /// One region per row slot, one for the scroll indicator and one for the
    /// strip under the rows (the footer), so a focus move repaints two rows.
    /// `VerticalList` draws nothing time-driven, so `_ctx` is unused.
    fn paint_plan(&self, area: Rectangle, _ctx: &RenderCtx) -> PaintPlan {
        let layout = self.layout(area);
        let mut plan = PaintPlan::new(area).with_identity(layout.visible as u64);
        let blank = PaintKey::of(LIST_PAINT_KEY_SEED);
        let width = area.size.width;
        plan.push(Rectangle::new(area.top_left, Size::new(width, LIST_TOP_PAD)), blank);
        for n in 0..layout.visible {
            let index = layout.top + n;
            let key = self.items.get(index).map_or(blank, |item| row_key(item, self.focused && index == self.selected));
            plan.push(layout.slot(n), key);
        }
        let scrolls = self.items.len() > layout.visible;
        let scroll_key = if scrolls { blank.fold(layout.top as u64).fold(self.items.len() as u64) } else { blank };
        plan.push(layout.track(), scroll_key);
        let rows_end = LIST_TOP_PAD + layout.visible as u32 * ROW_HEIGHT;
        let rest = Rectangle::new(
            area.top_left + Point::new(0, rows_end as i32),
            Size::new(width, area.size.height.saturating_sub(rows_end)),
        );
        plan.push(rest, blank.fold_opt_str(self.footer_text(area)));
        plan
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
                if let Some(callback) = &self.on_activate_key {
                    return match self.items.get(self.selected).and_then(|item| item.key) {
                        Some(key) => callback(key),
                        // Every real row this widget draws is expected to
                        // carry a key when `on_activate_key` is in use (see
                        // its own doc comment) -- a keyless selected row is
                        // not reachable in practice, but `Action::None` is
                        // the harmless fallback rather than a panic.
                        None => Action::None,
                    };
                }
                if let Some(callback) = &self.on_activate_index {
                    return callback(self.selected);
                }
                if let (Some(callback), Some(item)) =
                    (&self.on_activate, self.items.get(self.selected))
                {
                    callback(item)
                } else {
                    Action::None
                }
            }
        }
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
        target.with_clip(area, |clipped| self.render_clipped(area, clipped));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::render::FrameBuffer565;
    use super::*;
    use crate::platform::Instant;

    fn test_ctx() -> RenderCtx {
        RenderCtx::at(Instant::from_micros(0))
    }

    fn items(n: usize) -> Vec<ListItem> {
        (0..n).map(|i| ListItem::new(format!("item-{i}"))).collect()
    }

    #[test]
    fn empty_list_is_not_focusable() {
        let list = VerticalList::new(vec![]);
        assert!(!list.is_focusable());
    }

    #[test]
    fn non_empty_list_is_focusable() {
        let list = VerticalList::new(items(3));
        assert!(list.is_focusable());
    }

    #[test]
    fn next_and_prev_move_selection_and_clamp_at_the_ends() {
        let mut list = VerticalList::new(items(3));
        assert_eq!(list.selected_index(), 0);

        list.on_intent(NavIntent::Up); // clamp below zero
        assert_eq!(list.selected_index(), 0);

        list.on_intent(NavIntent::Down);
        assert_eq!(list.selected_index(), 1);
        list.on_intent(NavIntent::Down);
        assert_eq!(list.selected_index(), 2);
        list.on_intent(NavIntent::Down); // clamp at the end
        assert_eq!(list.selected_index(), 2);

        list.on_intent(NavIntent::Up);
        assert_eq!(list.selected_index(), 1);
    }

    #[test]
    fn next_n_jumps_and_clamps() {
        let mut list = VerticalList::new(items(10));
        list.on_intent(NavIntent::JumpBy(4));
        assert_eq!(list.selected_index(), 4);
        list.on_intent(NavIntent::JumpBy(20));
        assert_eq!(list.selected_index(), 9);
    }

    #[test]
    fn intent_on_empty_list_does_not_panic() {
        let mut list = VerticalList::new(vec![]);
        let action = list.on_intent(NavIntent::Down);
        assert!(matches!(action, Action::None));
    }

    #[test]
    fn activate_without_callback_is_a_noop() {
        let mut list = VerticalList::new(items(2));
        let action = list.on_focus(FocusEvent::Activated);
        assert!(matches!(action, Action::None));
    }

    #[test]
    fn activate_with_callback_invokes_it_with_the_selected_item() {
        let mut list = VerticalList::new(items(3)).on_activate(Verb::Open, |item| {
            assert_eq!(item.label, "item-1");
            Action::PopView
        });
        list.on_intent(NavIntent::Down); // select index 1
        let action = list.on_focus(FocusEvent::Activated);
        assert!(matches!(action, Action::PopView));
    }

    #[test]
    fn on_activate_index_receives_the_selected_rows_index_not_its_label() {
        // The index-activation seam: activation routes on the
        // row's *position*, not a string match against its label -- proven
        // here by using labels ("item-0"/"item-1"/"item-2") that carry no
        // hint of index 1 being special, only the callback's own assertion
        // on the numeric index does.
        let mut list = VerticalList::new(items(3)).on_activate_index(Verb::Open, |index| {
            assert_eq!(index, 1, "the callback must receive the selected row's index");
            Action::PopView
        });
        list.on_intent(NavIntent::Down); // select index 1
        let action = list.on_focus(FocusEvent::Activated);
        assert!(matches!(action, Action::PopView));
    }

    #[test]
    fn on_activate_index_takes_precedence_when_both_callbacks_are_registered() {
        let mut list = VerticalList::new(items(3))
            .on_activate(Verb::Open, |_item| Action::PopView)
            .on_activate_index(Verb::Open, |index| {
                assert_eq!(index, 0);
                Action::Back
            });
        let action = list.on_focus(FocusEvent::Activated);
        assert!(matches!(action, Action::Back), "on_activate_index must win when both callbacks are set");
    }

    // --- paint_plan ---

    fn plan_of(list: &VerticalList) -> PaintPlan {
        list.paint_plan(Rectangle::new(Point::new(0, 24), Size::new(286, 216)), &test_ctx())
    }

    fn damaged(old: &PaintPlan, new: &PaintPlan) -> Vec<Rectangle> {
        let mut rects = Vec::new();
        new.changes_since(old, |r| rects.push(r));
        rects
    }

    #[test]
    fn a_focus_move_damages_exactly_the_two_rows_involved() {
        let mut list = VerticalList::new(items(4)).with_focused(true);
        let before = plan_of(&list);
        assert!(damaged(&before, &plan_of(&list)).is_empty());
        list.on_intent(NavIntent::Down);
        let slot = |n: i32| Rectangle::new(Point::new(0, 30 + n * 42), Size::new(286, 42));
        assert_eq!(damaged(&before, &plan_of(&list)), vec![slot(0), slot(1)]);
    }

    #[test]
    fn the_plan_sees_what_a_row_draws_and_not_its_key_or_verb() {
        let a = VerticalList::new(vec![ListItem::new("Cans").with_signal_bars(1)]);
        let b = VerticalList::new(vec![ListItem::new("Cans").with_signal_bars(2)]);
        assert_ne!(plan_of(&a), plan_of(&b));
        let a = VerticalList::new(vec![ListItem::new("Cans").with_sublabel("Connected")]);
        let b = VerticalList::new(vec![ListItem::new("Cans").with_ok_sublabel("Connected")]);
        assert_ne!(plan_of(&a), plan_of(&b));
        let a = VerticalList::new(vec![ListItem::new("Cans").with_key(ListItemKey::from_u64(1))]);
        let b = VerticalList::new(vec![ListItem::new("Cans").with_key(ListItemKey::from_u64(2))]);
        assert_eq!(plan_of(&a), plan_of(&b));
    }

    #[test]
    fn a_footer_costs_one_visible_row() {
        let area = Rectangle::new(Point::new(0, 24), Size::new(286, 216));
        let list = VerticalList::new(items(9));
        assert_eq!(list.layout(area).visible, 5);
        assert_eq!(list.with_footer("full", "short").layout(area).visible, 4);
    }

    #[test]
    fn gained_and_lost_toggle_is_focused() {
        let mut list = VerticalList::new(items(1));
        assert!(!list.is_focused());
        list.on_focus(FocusEvent::Gained);
        assert!(list.is_focused());
        list.on_focus(FocusEvent::Lost);
        assert!(!list.is_focused());
    }

    #[test]
    fn scroll_for_viewport_keeps_the_selection_visible() {
        // Follows the "only scroll at the viewport edges" rule:
        // `VerticalList` now persists `top_index` across `render` calls
        // instead of recomputing a fresh scroll position from `selected`
        // alone every time (the retired `scroll_offset_for_selection`'s
        // pin-to-bottom behavior).
        let mut list = VerticalList::new(items(10));
        let visible_rows = 3;
        let viewport_height = LIST_TOP_PAD + visible_rows as u32 * ROW_HEIGHT; // fits 3 rows
        let area = Rectangle::new(Point::new(0, 0), Size::new(240, viewport_height));
        let mut fb = FrameBuffer565::new(240, viewport_height);

        // Selection within the first screenful: no scroll needed.
        Canvas::flat(&mut fb, |c| list.render(area, &test_ctx(), c)).unwrap();
        assert_eq!(list.top_index.get(), 0);

        // Selecting row 4 (0-indexed) means rows 0-3 no longer all fit;
        // top should advance just enough to make row 4 the last visible
        // row (top=2: rows 2,3,4 visible), not "selected's own bottom
        // pinned to the viewport bottom" (the old, buggy rule).
        for _ in 0..4 {
            list.on_intent(NavIntent::Down);
        }
        Canvas::flat(&mut fb, |c| list.render(area, &test_ctx(), c)).unwrap();
        assert_eq!(list.top_index.get(), 2);

        // The selected row's own top and bottom must both land inside
        // the visible window.
        let scroll = list.top_index.get() as u32 * ROW_HEIGHT;
        let selected_top = 4 * ROW_HEIGHT;
        let selected_bottom = selected_top + ROW_HEIGHT;
        assert!(selected_top >= scroll);
        assert!(selected_bottom <= scroll + viewport_height - LIST_TOP_PAD);
    }

    #[test]
    fn moving_up_while_still_visible_does_not_re_pin_to_the_viewport_edge() {
        // The original repro, exercised through the actual widget (not
        // just `reconcile_top_index` directly, below): move down enough
        // to scroll, then back up ONE row that was already visible --
        // the list must not scroll again.
        let mut list = VerticalList::new(items(10));
        let visible_rows = 3;
        let viewport_height = LIST_TOP_PAD + visible_rows as u32 * ROW_HEIGHT;
        let area = Rectangle::new(Point::new(0, 0), Size::new(240, viewport_height));
        let mut fb = FrameBuffer565::new(240, viewport_height);

        for _ in 0..4 {
            list.on_intent(NavIntent::Down);
        }
        Canvas::flat(&mut fb, |c| list.render(area, &test_ctx(), c)).unwrap(); // selected=4, top settles at 2
        let top_after_scrolling_down = list.top_index.get();
        assert_eq!(top_after_scrolling_down, 2);

        list.on_intent(NavIntent::Up); // selected=3, still within [2, 5)
        Canvas::flat(&mut fb, |c| list.render(area, &test_ctx(), c)).unwrap();
        assert_eq!(
            list.top_index.get(),
            top_after_scrolling_down,
            "moving up into an already-visible row must not scroll the list"
        );
    }

    mod reconcile_top_index_tests {
        use super::super::reconcile_top_index;

        // Design-spec traces, each checked independently
        // against the pure function rather than through the widget, so
        // the exact rule is pinned down unambiguously.

        #[test]
        fn a_big_jump_scrolls_down_just_enough_to_reveal_the_new_selection() {
            // JumpBy(20) from top=0, visible_rows=3, 10 items clamps
            // selection to the last item (9), and top should land at 7
            // (rows 7,8,9 visible -- 9 is the new last visible row).
            assert_eq!(reconcile_top_index(0, 9, 3, 10), 7);
        }

        #[test]
        fn moving_above_the_window_scrolls_up_to_make_it_the_first_row() {
            // Continuing from top=7: selecting row 6 (above the current
            // [7, 10) window) scrolls up so it becomes the top row.
            assert_eq!(reconcile_top_index(7, 6, 3, 10), 6);
        }

        #[test]
        fn moving_within_the_current_window_leaves_top_unchanged() {
            // THE FIX: with top=6 (window [6, 9)), selecting 6, 7, or 8
            // must never change top -- this is exactly what the old
            // pin-to-bottom formula got wrong (it would re-pin on every
            // move regardless of whether the row was already visible).
            assert_eq!(reconcile_top_index(6, 6, 3, 10), 6);
            assert_eq!(reconcile_top_index(6, 7, 3, 10), 6);
            assert_eq!(reconcile_top_index(6, 8, 3, 10), 6);
        }

        #[test]
        fn a_shrinking_list_clamps_top_so_there_is_no_blank_space_below_the_last_row() {
            // The list shrank to 4 items (visible_rows still 3) while top
            // was still 6 from a longer list -- max_top is now 4-3=1, so
            // top must clamp down to 1, not leave rows 6.. rendering
            // nothing while the viewport has unused space.
            assert_eq!(reconcile_top_index(6, 3, 3, 4), 1);
        }

        #[test]
        fn zero_items_always_reports_top_zero() {
            assert_eq!(reconcile_top_index(5, 0, 3, 0), 0);
        }

        #[test]
        fn visible_rows_of_zero_is_treated_as_one_not_a_division_by_zero() {
            // `visible_rows.max(1)` in the implementation -- a
            // zero-height viewport must not panic or produce a
            // nonsensical max_top.
            assert_eq!(reconcile_top_index(0, 0, 0, 5), 0);
        }

        #[test]
        fn regression_47g_moving_below_the_window_then_back_up_one_row_leaves_top_unchanged() {
            // The exact bug originally reported, reproduced against the
            // pure function directly (the widget-level equivalent is
            // `moving_up_while_still_visible_does_not_re_pin_to_the_
            // viewport_edge` above): the selection moves down far enough
            // that the window has to scroll (top advances from 0 to 2 as
            // selected goes 0->4, one `Down` at a time, mirroring what
            // `VerticalList::render` actually does on every frame), then
            // Up moves the selection back up ONE row that is still
            // inside that window -- top must stay exactly where it was,
            // not recompute a fresh position from the new `selected`
            // alone (the retired `scroll_offset_for_selection`'s bug:
            // it would have put top back at 1, not 2, because it never
            // looked at where the window currently was).
            let visible_rows = 3;
            let item_count = 10;

            let mut top = 0;
            for selected in 0..=4 {
                top = reconcile_top_index(top, selected, visible_rows, item_count);
            }
            assert_eq!(top, 2, "sanity check: the window should have scrolled to keep row 4 visible");

            let top_before_prev = top;
            let top_after_prev = reconcile_top_index(top, 3, visible_rows, item_count);
            assert_eq!(
                top_after_prev, top_before_prev,
                "moving back into an already-visible row must not scroll the list"
            );
        }
    }

    #[test]
    fn render_does_not_panic_for_a_small_viewport_with_more_rows_than_fit() {
        let list = VerticalList::new(items(50));
        let mut fb = FrameBuffer565::new(64, 40);
        let area = Rectangle::new(Point::new(0, 0), Size::new(64, 40));
        Canvas::flat(&mut fb, |c| list.render(area, &test_ctx(), c)).unwrap();
    }

    // --- the signal glyph ---

    /// One focused-less row on black, and the brightness at the foot of each
    /// of its four signal bars.
    fn bar_brightness(level: u8) -> [u8; 4] {
        use embedded_graphics::prelude::RgbColor;
        let list = VerticalList::new(vec![ListItem::new("Cans").with_sublabel("Headphones").with_signal_bars(level)]);
        let area = Rectangle::new(Point::new(0, 0), Size::new(286, LIST_TOP_PAD + ROW_HEIGHT));
        let mut fb = FrameBuffer565::new(286, LIST_TOP_PAD + ROW_HEIGHT);
        Canvas::flat(&mut fb, |c| list.render(area, &test_ctx(), c)).unwrap();
        let foot = LIST_TOP_PAD as i32 + BARS_TOP + 12;
        core::array::from_fn(|i| fb.pixel(Point::new(286 - BARS_INSET + 5 * i as i32 + 1, foot)).g())
    }

    #[test]
    fn signal_bars_light_the_level_and_leave_the_rest_faint_but_present() {
        let [a, b, c, d] = bar_brightness(2);
        assert!(a == b && b > c && c == d && d > 0, "{:?}", [a, b, c, d]);
        let none = bar_brightness(0);
        assert!(none.iter().all(|&v| v == c), "no signal still shows four faint bars: {none:?}");
        assert!(bar_brightness(200).iter().all(|&v| v == a));
    }

    // --- pico-link-znb.4: stable identity across rebuilds ---
    //
    // `VerticalList` is rebuilt from scratch on every model change (see
    // `pico_link_core::app::build_devices_screen`); these tests exercise
    // `with_selected_identity`/`selected_key` directly against the widget,
    // independent of the `App`-level device model, to pin down the exact
    // resolution rule the design's phase-2 stable-ordering requirement
    // depends on.

    fn keyed_item(key: u64, label: &str) -> ListItem {
        ListItem::new(label).with_key(ListItemKey::from_u64(key))
    }

    #[test]
    fn selection_follows_its_keyed_row_when_other_rows_are_inserted_around_it() {
        // First build: A, B, C -- select A (index 0).
        let list = VerticalList::new(vec![keyed_item(1, "A"), keyed_item(2, "B"), keyed_item(3, "C")]);
        assert_eq!(list.selected_key(), Some(ListItemKey::from_u64(1)));

        // Rebuild with two more rows inserted -- one *before* A, one
        // between A and B -- simulating discovery results arriving that
        // sort/land around the previously selected device. A must still
        // be the selection, now at index 1, not index 0.
        let rebuilt = VerticalList::new(vec![
            keyed_item(4, "D"), // inserted before A
            keyed_item(1, "A"),
            keyed_item(5, "E"), // inserted between A and B
            keyed_item(2, "B"),
            keyed_item(3, "C"),
        ])
        .with_selected_identity(list.selected_key(), list.selected_index());

        assert_eq!(rebuilt.selected_index(), 1, "selection must follow A to its new index");
        assert_eq!(rebuilt.selected_key(), Some(ListItemKey::from_u64(1)));
    }

    #[test]
    fn a_relabeled_row_with_the_same_key_keeps_the_selection_and_does_not_duplicate() {
        // A late name arriving for an already-listed row: same key, new
        // label, same position -- selection must resolve to it unchanged,
        // and the rebuilt list must still have exactly as many rows (no
        // second row appended for the "same" entity under a new label).
        let list = VerticalList::new(vec![keyed_item(1, "(unknown device)"), keyed_item(2, "B")]);
        assert_eq!(list.selected_index(), 0);

        let rebuilt = VerticalList::new(vec![keyed_item(1, "Sony WH-1000XM5"), keyed_item(2, "B")])
            .with_selected_identity(list.selected_key(), list.selected_index());

        assert_eq!(rebuilt.selected_index(), 0, "the relabeled row must keep the selection");
        assert_eq!(rebuilt.items.len(), 2, "a relabel must update in place, not append a second row");
        assert_eq!(rebuilt.items[0].label, "Sony WH-1000XM5");
    }

    #[test]
    fn the_selected_rows_key_disappearing_clamps_to_the_nearest_surviving_position_not_row_zero() {
        // Five rows, selection on the last one (index 4, key 5) -- the
        // "removed/timed out while selected" case. The rebuilt list drops
        // that row (down to 3 rows) and gains no replacement for it, so
        // no row in the new list carries key 5 -- the fallback must clamp
        // `prev_index` (4) to the new list's bounds (index 2, the new
        // last row), NOT reset to row 0.
        let list = VerticalList::new(vec![
            keyed_item(1, "A"),
            keyed_item(2, "B"),
            keyed_item(3, "C"),
            keyed_item(4, "D"),
            keyed_item(5, "E"),
        ]);
        let mut list = list;
        for _ in 0..4 {
            list.on_intent(NavIntent::Down);
        }
        assert_eq!(list.selected_key(), Some(ListItemKey::from_u64(5)));

        let rebuilt = VerticalList::new(vec![keyed_item(1, "A"), keyed_item(2, "B"), keyed_item(3, "C")])
            .with_selected_identity(list.selected_key(), list.selected_index());

        assert_eq!(
            rebuilt.selected_index(),
            2,
            "a vanished selection must clamp to the nearest surviving row, not jump back to row 0"
        );
    }

    #[test]
    fn with_selected_identity_falls_back_to_the_index_when_no_key_is_given() {
        // A caller with no identity concept for this list (e.g. `None`
        // for both the first build and any rebuild) behaves exactly like
        // the retired `with_selected`: plain index clamping.
        let rebuilt = VerticalList::new(items(3)).with_selected_identity(None, 5);
        assert_eq!(rebuilt.selected_index(), 2, "out-of-range prev_index must clamp to the last row");
    }

    #[test]
    fn selected_key_is_none_for_an_empty_list_or_an_unkeyed_row() {
        assert_eq!(VerticalList::new(vec![]).selected_key(), None);
        assert_eq!(VerticalList::new(items(3)).selected_key(), None, "plain ListItem::new rows carry no key");
    }
}
