//! The retained-mode `Widget` trait and the two return-value vocabularies
//! it uses: `Action` (what the navigation stack should do next) and
//! `FocusEvent` (what happened to a widget's focus state).
//!
//! Salvaged concepts, reimplemented cleanly on `embedded-graphics` (see
//! `.planning/decisions/2026-08-11-ui-framework-reuse-vs-rewrite.md`):
//! - `simple_gui::components::Component` -> [`Widget`]
//! - `simple_gui::components::ComponentAction` -> [`Action`]
//! - `simple_gui::components::FocusEvent` -> [`FocusEvent`] (unchanged
//!   shape; already formalized upstream in
//!   `.planning/decisions/2026-01-21-focus-management-system.md`)
//!
//! `Widget::render` takes a concrete `&mut Canvas` rather than a generic
//! `&mut impl DrawTarget`. This is deliberate:
//! `embedded_graphics::draw_target::DrawTarget` has generic methods
//! (`fill_contiguous`, `draw_iter`, ...), so it is not object-safe, and
//! `Box<dyn Widget>` (needed for a heterogeneous screen stack) requires every
//! trait method to be dyn-compatible. A widget that wants real clipping calls
//! [`Canvas::with_clip`] *inside* its own `render`, using the `area` it was
//! handed.

use alloc::boxed::Box;
use alloc::string::String;
use core::convert::Infallible;

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use crate::input::NavIntent;
use crate::panel::Button;
use crate::platform::OutputRequest;

use crate::platform::Instant;

use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::list::ListItemKey;
use super::paint_key::{PaintKey, PaintPlan};
use super::rail::ButtonLabel;
use super::screen::Screen;

/// High-level focus state transitions, decoupled from whatever transport
/// triggered them (joystick, button, keyboard, headless HTTP injection —
/// see `crate::input::NavIntent`). The `Navigator` fires these on a widget
/// when its focus state changes or when it is activated while focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusEvent {
    /// The widget gained focus (e.g. the user navigated to it).
    Gained,
    /// The widget lost focus (e.g. the user navigated away).
    Lost,
    /// The widget was activated while focused (joystick press, button A,
    /// Enter, headless `Select` intent).
    Activated,
}

/// What a widget wants the navigation stack to do in response to a
/// `FocusEvent` or `NavIntent`. Returned rather than mutating the stack
/// directly, so widgets never need a reference back to the `Navigator`
/// that owns them.
#[derive(Default)]
pub enum Action {
    /// Push a new screen. Boxed as `FnOnce` (not `Fn`): a push is a single
    /// one-shot construction, not a repeatable template.
    PushView(Box<dyn FnOnce() -> Screen>),
    /// Pop the current screen (e.g. "selection complete, return to the
    /// list that opened me").
    PopView,
    /// Semantic back-navigation, as distinct from `PopView`: a widget may
    /// want to signal "back" for reasons other than "I'm done" (e.g.
    /// cancelling an in-progress action). The `Navigator` currently treats
    /// both identically (pop the stack); kept as a separate variant per
    /// the frozen `Action` shape so the two intents don't have to be
    /// conflated if a future widget needs to distinguish them.
    Back,
    /// Emits an [`OutputRequest`] (e.g. "type this text") for the run
    /// loop to forward to `Platform::keyboard()` (see
    /// `.planning/decisions/2026-08-18-m2-ble-hid-output-seam.md`).
    /// **Not** a navigation-stack operation — `Navigator::apply_action`
    /// forwards it into its own pending-output buffer instead of pushing/
    /// popping anything; see `Navigator::take_output`.
    Emit(OutputRequest),
    /// No navigation-stack action.
    #[default]
    None,
}

/// A status-dot color a [`ChromeContribution`] can ask the chrome to paint
/// in the title bar — semantic (what the status *means*), not a raw
/// `Rgb565`, so the mapping to an actual colour lives in one place
/// ([`super::screen::Screen::render`]) instead of every widget picking its
/// own shade of green/red.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeStatus {
    /// Everything's fine (e.g. a store-backed widget's last background
    /// operation succeeded) — rendered in
    /// [`super::theme::Tone::Ok`].
    Success,
    /// Something's wrong (e.g. the last sync failed) — rendered in
    /// [`super::theme::Tone::Err`].
    Error,
    /// Neither good nor bad news yet (e.g. no sync has run, or it
    /// succeeded with no data) — rendered in a muted neutral color,
    /// not silently omitted, so "we have no status opinion" still reads as
    /// a deliberate state rather than a missing dot.
    Neutral,
}

/// The A2DP/Bluetooth title-bar glyph's resolved presentation state (bead
/// `pico-link-88xs`, design `.planning/design/2026-09-08-link-state-vs-
/// discovery-axis.md` section 5). The glyph now has TWO independent
/// domain inputs -- [`crate::app::LinkState`] and
/// [`crate::app::BtModel::discovering`] -- so the contributing widget
/// (`home.rs`) resolves them down to this one presentation value, rather
/// than [`ChromeContribution::link`] carrying `LinkState` directly the way
/// it used to. This deliberately amends `link`'s own earlier doc-comment
/// ruling that reusing `LinkState` was enough, on that ruling's own stated
/// principle: independent axes of domain state must be able to read
/// differently on screen at once, and once there are two axes feeding one
/// glyph, the chrome should receive the resolved answer, not both inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkGlyph {
    /// A dim rune.
    Idle,
    /// A warning-coloured rune: either the
    /// link is mid-connect, or a GAP inquiry is currently running
    /// (regardless of link state).
    Busy,
    /// An accent rune: the A2DP
    /// link is up, whether or not a scan happens to be running
    /// concurrently (design section 1.1: a scan must never demote this).
    Live,
}

/// A title-bar volume reading, in the display's own 0..100 percent domain
/// (see [`crate::app::VolumeState::percent`] -- never the raw 0..127
/// AVRCP level, per design section 3). `muted` is carried separately from
/// `percent` rather than folded into it (e.g. as a sentinel) because it
/// changes the rendered *colour*, not just the text -- see
/// `super::status_bar::status_bar_key`'s doc comment for why a paint key must
/// fold it independently too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeChrome {
    pub percent: u8,
    pub muted: bool,
}

/// Colour tier of the title-bar battery gauge (design
/// `.planning/design/2026-12-07-headphone-battery-ux.md` section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryTier {
    /// 21..=100: grey.
    Normal,
    /// 11..=20: amber.
    Low,
    /// 0..=10: red.
    Critical,
}

/// The title-bar battery gauge, already reduced to what is DRAWN: a fill
/// width (0..=10 px) and a colour tier -- never the raw percent, so 83 -> 81
/// is the same key and costs no repaint (damage keys fold only what is
/// drawn).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryChrome {
    pub fill_px: u8,
    pub tier: BatteryTier,
}

impl BatteryChrome {
    /// Reduces a 0..=100 percent (clamped) to the drawn form: fill is
    /// `ceil(pct/10)`, so 1..=10% shows 1 px and only 0% is empty.
    #[must_use]
    pub fn from_percent(percent: u8) -> Self {
        let percent = percent.min(100);
        let tier = match percent {
            0..=10 => BatteryTier::Critical,
            11..=20 => BatteryTier::Low,
            _ => BatteryTier::Normal,
        };
        Self { fill_px: percent.div_ceil(10), tier }
    }
}

/// What a focused widget wants the chrome (title bar + button rail) to
/// show on its behalf, for the current frame. Returned fresh from
/// [`Widget::chrome_contribution`] on every render rather than pushed/
/// cached, so a store-backed widget that reads its live state every frame
/// always reports whatever the current frame's true state actually is.
///
/// Each field is independently optional: a widget can override just the
/// button labels and leave the title/readout/status to their screen-level
/// defaults ([`super::screen::Screen::render`] falls back to the screen's
/// static `title`/button labels for a `None`, and simply omits the
/// readout/status dot when those are `None`). This is the seam a
/// detail-view (or any other content) widget uses to supply its own live
/// title and button labels without `Screen`/`chrome.rs` needing to know
/// anything list-specific or detail-specific.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChromeContribution {
    /// Overrides the screen's static title, if set (e.g. a detail view
    /// showing its own item's name instead of the screen's static
    /// title).
    pub title: Option<String>,
    /// A right-aligned position readout (e.g. `"2 / 5"`), if this widget
    /// has a meaningful position/count to report.
    pub readout: Option<String>,
    /// The title-bar volume readout, if this widget has a live volume
    /// reading to show (design
    /// `.planning/design/2026-09-07-volume-on-display.md` section 2/3) --
    /// deliberately a separate field from `readout` rather than sharing
    /// it, per that design's section 9.3: a list screen's position readout
    /// and Home's volume percent are independent axes that must be able to
    /// coexist on any screen that wants both. `None` omits the element
    /// entirely and consumes zero width (section 6, the `None` rule) --
    /// never a `--` placeholder. Text and colour are the chrome's to
    /// derive from `percent`/`muted` (see `Screen::render`), not this
    /// widget's, matching the `status`/`link` fields' own division below.
    pub volume: Option<VolumeChrome>,
    /// The headphone battery gauge (bead `pico-link-6cd0.5`), drawn
    /// inboard (left) of the volume with a 10 px gap. `None` draws nothing
    /// and reserves no width.
    pub battery: Option<BatteryChrome>,
    /// Overrides the screen's static B-button rail label, if set. **B's
    /// text is always the constant "back"** — only `Navigator` (via
    /// `Screen::render`'s `can_go_back` parameter) decides B's
    /// *liveness*; nothing here or on `Screen` should author B's text.
    pub b: Option<ButtonLabel>,
    /// A more exact word for "back" where B also does something on the way
    /// out. Changes the text only, never whether B is live.
    pub back_verb: Option<&'static str>,
    /// Overrides the screen's static X-button rail label, if set.
    pub x: Option<ButtonLabel>,
    /// Overrides the screen's static Y-button rail label, if set.
    pub y: Option<ButtonLabel>,
    /// A status-dot color to paint in the title bar, if this widget has an
    /// app-wide status worth surfacing there.
    pub status: Option<ChromeStatus>,
    /// The A2DP/Bluetooth link's connection state, if this widget has one
    /// worth surfacing — rendered as a Bluetooth glyph immediately left
    /// of the `status` dot (see `super::screen::Screen::render`). A
    /// separate field rather than folding into `status`, per design
    /// review: link connectivity and general app status are independent
    /// axes of "state" that must be able to read differently on screen at
    /// the same time (e.g. synced *and* disconnected). `None` omits the
    /// glyph entirely — see `Screen::render`'s handling. Bead
    /// `pico-link-88xs`: [`LinkGlyph`] (the RESOLVED presentation value),
    /// not [`crate::app::LinkState`] directly — see that type's doc
    /// comment for why this field changed shape.
    pub link: Option<LinkGlyph>,
    /// Whether the focused widget's codec link is currently in the
    /// design's fallback state (`.planning/design/2026-08-28-on-device-ui.md`
    /// section 6.2, link 3 of the five-link fallback chain: the X-rail
    /// label switches from "link" to "why?" under fallback). This widget
    /// carries no button-label text itself — the rail
    /// (`pico-link-znb.5`/E2, which gives `ChromeContribution` its own
    /// a/b/x/y label fields) reads this bit to decide which label to
    /// show. Defaults to `false`.
    pub fallback: bool,
}

impl ChromeContribution {
    /// Looks up this contribution's override for `button`, if any, by
    /// logical identity — the accessor the rail iterates through in
    /// physical [`crate::panel::PanelOrientation::slot_order`] to resolve
    /// each slot.
    ///
    /// **Never called for `Button::A`** — A has no field on this struct at
    /// all (design rule 4, `.planning/design/2026-09-02-a-button-label-
    /// rule.md`): its liveness and label come from [`Widget::activation`]
    /// alone, read directly by `Screen::activate_focused`/
    /// `Screen::resolve_a`, never through a `ChromeContribution`. Always
    /// returns `None` for `Button::A`; kept as a match arm rather than a
    /// panic so a caller that (incorrectly) asks doesn't crash, just gets
    /// "no opinion".
    ///
    /// For B/X/Y: returns `None` when this contribution has no opinion
    /// (defer to the screen's static label) — that is a distinct third
    /// state from `Some(&ButtonLabel::Inert)` (actively dead on this
    /// widget's watch). See the field doc comments above: flattening this
    /// to `Option<String>` would lose that distinction.
    #[must_use]
    pub fn button(&self, button: Button) -> Option<&ButtonLabel> {
        match button {
            Button::A => None,
            Button::B => self.b.as_ref(),
            Button::X => self.x.as_ref(),
            Button::Y => self.y.as_ref(),
        }
    }
}

/// The fixed vocabulary for the A button's rail word — see
/// `.planning/design/2026-09-02-a-button-label-rule.md` §4. Every word is
/// <= 6 chars, the measured budget for a 34px rail slot in
/// the rail's `Rail` face. Returned by [`Widget::activation`], which is also what
/// gates whether A does anything at all — see that method's doc comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    /// Pushes a deeper screen about the focused row. Nothing changes.
    Open,
    /// Commits the focused row's choice on this screen.
    Select,
    /// Begins pairing with the focused device.
    Pair,
    /// (Re)starts discovery. Used where the screen has no focused row.
    Scan,
    /// Enters edit mode on a value row (knob-only devices).
    Edit,
    /// Leaves edit mode.
    Done,
    /// Confirms removing a remembered device (a [`super::ConfirmView`]).
    Forget,
    /// Confirms deleting an effect (a [`super::ConfirmView`]).
    Delete,
    /// Confirms a switch that restarts Pico Link (the USB audio mode's
    /// [`super::ConfirmView`], bead `pico-link-53wk.5`).
    Restart,
    /// Confirms turning a setting on that has a side effect worth reading about
    /// first (a [`super::ConfirmView`], bead `pico-link-dag6.6`).
    TurnOn,
    /// Lets a phone that is asking to pair in (the phone-pairing
    /// [`super::ConfirmView`], bead `pico-link-l838.22.5`).
    Allow,
    /// The one sanctioned escape hatch, with exactly one use today: Home's
    /// status face shows `devs` (design section 4's rail table, inside
    /// the already-declared Home exception — this adds zero new Home
    /// exceptions). `grep -rn 'Verb::Exception' core/` audits every
    /// exception in the app in one command. **Adding a second is a UX
    /// decision, not an implementation one** — bring it to Uma. Must be
    /// <= 6 chars.
    Exception(&'static str),
}

impl Verb {
    /// The literal rail text this verb renders as — always <= 6
    /// characters (the measured budget; see this type's doc comment).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Verb::Open => "open",
            Verb::Select => "select",
            Verb::Pair => "pair",
            Verb::Scan => "scan",
            Verb::Edit => "edit",
            Verb::Done => "done",
            Verb::Forget => "forget",
            Verb::Delete => "delete",
            Verb::Restart => "restart",
            Verb::TurnOn => "turn on",
            Verb::Allow => "allow",
            Verb::Exception(word) => word,
        }
    }
}

const _: () = assert!(Verb::Open.as_str().len() <= 6);
const _: () = assert!(Verb::Select.as_str().len() <= 6);
const _: () = assert!(Verb::Pair.as_str().len() <= 6);
const _: () = assert!(Verb::Scan.as_str().len() <= 6);
const _: () = assert!(Verb::Edit.as_str().len() <= 6);
const _: () = assert!(Verb::Done.as_str().len() <= 6);
const _: () = assert!(Verb::Forget.as_str().len() <= 6);
const _: () = assert!(Verb::Delete.as_str().len() <= 6);
const _: () = assert!(Verb::Restart.as_str().len() <= 7);
const _: () = assert!(Verb::TurnOn.as_str().len() <= 7);
const _: () = assert!(Verb::Allow.as_str().len() <= 6);

/// A retained-mode UI element. Implementors own their own state (selection
/// index, scroll offset, ...) and are told their assigned screen-space
/// `area` at render/measure time — nothing in a `Widget` impl should assume
/// or hardcode a specific display resolution.
pub trait Widget {
    /// Reports how much space this widget wants, given the space on offer.
    /// Screens use this to stack widgets vertically in the content region
    /// (see `Screen::render`); a widget is free to request less than
    /// `constraints` (e.g. a single-line label) or all of it (e.g. a list
    /// that should fill the remaining content area).
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size;

    /// Draws into `target`, constrained to `area`. Implementations that
    /// need to guard against overdraw (text overflow, an oversized row)
    /// should draw inside [`Canvas::with_clip`] over `area` (or a
    /// sub-rectangle of it) — this is the *real*
    /// clipping mechanism the old character-skip marquee code is retired
    /// in favor of.
    ///
    /// # Errors
    ///
    /// Returns `Infallible`'s uninhabited variant in practice: the core's
    /// `DrawTarget` ([`Canvas`]) can never fail to draw. The `Result`
    /// return exists only to match `Drawable`/`DrawTarget`'s signature so
    /// widget impls can use `?` freely when calling into embedded-graphics
    /// primitives.
    fn render(
        &self,
        area: Rectangle,
        ctx: &RenderCtx,
        target: &mut Canvas<'_>,
    ) -> Result<(), Infallible>;

    /// A cheap, total summary of everything that affects this widget's
    /// pixels this frame -- see [`PaintKey`]'s doc comment for the full
    /// contract, the SKIP-not-CLIP framing, and the time trap that must be
    /// respected by any override.
    ///
    /// The key of the default [`Self::paint_plan`]. Defaults to
    /// [`PaintKey::ALWAYS`], which compares unequal to everything (including
    /// another `ALWAYS`): the widget is repainted every frame.
    ///
    /// **Mechanical review rule** (see [`PaintKey`]'s doc comment): every
    /// widget that overrides [`Self::redraw_after`] must fold time into
    /// its key, and no widget that does not override `redraw_after` should
    /// fold time into it.
    fn paint_key(&self, _ctx: &RenderCtx) -> PaintKey {
        PaintKey::ALWAYS
    }

    /// What this widget will paint into `area` this frame, as keyed
    /// regions -- see [`PaintPlan`] for the covering rule. `Screen` diffs it
    /// against the plan of the last painted frame (never the widget itself,
    /// which may have been rebuilt since) and repaints the rows of the
    /// regions that changed.
    ///
    /// Defaults to one region keyed by [`Self::paint_key`]. Override it to
    /// narrow the damage; [`Self::paint_key`] is then unused.
    ///
    /// `render` is called with the canvas clipped to the damaged rows, which
    /// span the full panel width: everything this widget draws in those rows
    /// must be drawn again, changed or not. Use [`Canvas::needs`] to skip.
    ///
    /// **A widget that wraps other widgets must forward this** (a switch
    /// folds which child shows into [`PaintPlan::with_identity`]; a stack
    /// uses [`PaintPlan::append`]).
    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        PaintPlan::whole(area, self.paint_key(ctx))
    }

    /// The display has just been woken by input, at `now`. For widgets whose
    /// input handling depends on how long they have been looked at. A wrapper
    /// must forward it.
    fn on_wake(&mut self, _now: Instant) {}

    /// Whether this widget can receive focus. Defaults to `false` (e.g.
    /// static labels, dividers).
    fn is_focusable(&self) -> bool {
        false
    }

    /// Called by the `Navigator` when this widget's focus state changes,
    /// or when it is activated while focused. Only meaningful if
    /// `is_focusable()` is `true`.
    fn on_focus(&mut self, _event: FocusEvent) -> Action {
        Action::None
    }

    /// Called by the `Navigator` with `Up`/`Down`/`JumpBy` (and, for
    /// widgets that care about the horizontal axis, `Left`/`Right`) while
    /// this widget is focused, giving it a chance to react internally
    /// (e.g. a list moving its selected row) before/alongside the
    /// `Navigator`'s own top-level focus cycling — see
    /// `Navigator::dispatch` for the exact interleaving and its known
    /// limitation for multi-widget screens.
    fn on_intent(&mut self, _intent: NavIntent) -> Action {
        Action::None
    }

    /// This widget's contribution to the chrome (title bar + button rail) for
    /// the current frame, if any. Only ever consulted for the *focused*
    /// widget on a screen (see `Screen::chrome_contribution`) — an
    /// unfocused widget has no business overriding chrome that isn't
    /// "its" right now. Defaults to `None` (no override): static labels,
    /// dividers, and any widget with nothing dynamic to report don't need
    /// to implement this.
    fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
        None
    }

    /// The word this widget's A button should show, and — identically —
    /// whether A does anything at all. `None` (the default) means BOTH "A
    /// is dim" and "activating me is a guaranteed no-op": the two cannot
    /// disagree, because `Screen` reads this same method for both purposes
    /// (see `Screen::activate_focused` and `Screen::resolve_a`). See
    /// `.planning/design/2026-09-02-a-button-label-rule.md` (rule 4) for
    /// the design of record this closes.
    ///
    /// **A widget that wraps another widget must forward this** — exactly
    /// like `redraw_after`/`scroll_top`/`selected_key` (pico-link-vxc,
    /// D2). Unlike those, forgetting is loud: A visibly stops working
    /// instead of silently drifting stale.
    ///
    /// The verb must not depend on time — only on this widget's own state
    /// and its selected row. Chrome is NOT covered by `Screen::
    /// redraw_after`'s fold (see that method's doc comment, D3), so a
    /// time-varying verb would go stale under the `pl_ui_dirty()` blit
    /// gate.
    fn activation(&self) -> Option<Verb> {
        None
    }

    /// Whether this widget wants B to be treated as live even when the
    /// navigator has nowhere to pop to (stack depth 1) — e.g. Home's menu
    /// face, which uses B to fold back to the status face rather than a
    /// navigator pop. Defaults to `false`: B's ordinary liveness (`stack
    /// depth > 1`) already covers every widget that doesn't have an
    /// internal "back" of its own. See `Screen::resolve_button`'s B arm.
    ///
    /// Unlike `activation`, forgetting this the other way (returning
    /// `true` when there's nothing to fold back to) is caught by design
    /// review, not the compiler — see pico-link-4a2, where Home's status
    /// face rendered a live B that did nothing.
    fn handles_back(&self) -> bool {
        false
    }

    /// How much longer, from `ctx.now()`, this widget's next render call
    /// could produce different pixels purely from the passage of time
    /// (e.g. an elapsed-time readout, a spinner) — **not** from a
    /// model/focus/input change, which already goes through the normal
    /// `mark_dirty` path. `None` (the default) means "nothing about my
    /// appearance depends on time"; static labels, lists, and every widget
    /// with no time-varying content don't need to implement this.
    ///
    /// This is what lets [`App::tick`] (`crate::app::App::tick`) schedule a
    /// redraw for a purely time-driven appearance change without either of
    /// the two hacks this seam exists to retire: marking the app dirty on
    /// every tick (which would defeat `Screen::render`'s flush-skip and
    /// full-frame-blit a static screen every frame — see the frame-scoped
    /// clock ADR's "hacks to retire" section) or leaving such a widget
    /// permanently frozen between input events.
    ///
    /// See [`Screen::redraw_after`] for how a screen combines its widgets'
    /// answers, and `.planning/decisions/2026-08-31-render-ctx-frame-
    /// scoped-clock.md` for the full design.
    ///
    /// A returned `Some(Duration::ZERO)` (or any other sub-frame duration)
    /// is not an error, but it is not honoured literally either: the
    /// caller (`crate::app::App::render`) floors it at a small minimum
    /// before adding it to `ctx.now()`, so it cannot come due on the very
    /// next tick with no time elapsed — which would otherwise re-dirty the
    /// app forever and reinstate the always-dirty behaviour the ADR above
    /// forbids. See `pico_link_core::app::MIN_REDRAW_DELAY`'s doc comment
    /// (pico-link-6wz). No production widget relies on this today; treat
    /// it as a guard, not a feature to depend on for a near-instant redraw.
    ///
    /// **A widget that wraps other widgets must forward this** -- see
    /// `HomeView`, `DevicesListView` and `PairingWizardView` for the `min`-
    /// over-children pattern (pico-link-vxc, D2 fix); the default `None`
    /// here would otherwise silently swallow a child's time-driven request
    /// under the FFI dirty gate (`pl_ui_dirty`), freezing the screen.
    ///
    /// **Not covered by this fold: the chrome/button rail** (pico-link-vxc,
    /// D3, noted not fixed). `Screen::redraw_after` only folds over
    /// `self.widgets`; chrome is rendered separately from the focused
    /// widget's `chrome_contribution` and has no clock of its own today. If
    /// the rail ever grows time-driven content (a blinking or timing-out
    /// label), it will need its own hook into the gate -- do not assume
    /// `Screen::redraw_after` already covers it.
    fn redraw_after(&self, _ctx: &RenderCtx) -> Option<core::time::Duration> {
        None
    }

    /// This widget's own internal selection/cursor index, if it has one
    /// (e.g. `VerticalList`'s selected row). `None` for widgets with no
    /// such concept (static labels, dividers).
    ///
    /// Read-only test/diagnostic introspection -- the rebuild-era reason
    /// this existed (a caller rebuilding a screen's widgets from scratch on
    /// every model change reading back the *old* widget's selection to
    /// carry it into the replacement) no longer applies now that
    /// interactive widgets on a long-lived screen are updated in place via
    /// `set_items`/`set_rows` rather than rebuilt (bead `pico-link-bgnd`,
    /// `.planning/design/2026-09-24-live-widgets-retire-refresh-stack.md`).
    fn selected_index(&self) -> Option<usize> {
        None
    }

    /// This widget's own currently selected row's identity key, if it has
    /// one — see [`super::list::ListItem::key`] / [`ListItemKey`].
    /// `None` for widgets with no keyed-identity concept (the default),
    /// or when the currently selected row was never tagged with a key.
    ///
    /// Read-only test/diagnostic introspection, one level more robust than
    /// [`Self::selected_index`] -- see that method's doc comment for why
    /// the original rebuild-carry-forward reason no longer applies. When it
    /// still mattered (a rebuilt replacement's `VerticalList::
    /// with_selected_identity`/`FieldList::with_selected_identity` call, or
    /// today's in-place `set_items`/`set_rows`), the identity key is what
    /// survives a reorder/insert/remove of *other* rows that a plain
    /// index-based carry-forward would get wrong.
    fn selected_key(&self) -> Option<ListItemKey> {
        None
    }

    /// Projects live state (a model handle, a shared clock, ...) into this
    /// widget's own plain fields, once per frame, before `render`/
    /// `on_intent`/`measure`/the paint-key methods are consulted -- see
    /// `Navigator::sync_top`'s doc comment and
    /// `.planning/design/2026-09-24-live-widgets-retire-refresh-stack.md`
    /// (bead `pico-link-bgnd`) for the full design this seam implements.
    /// Defaults to a no-op for widgets with no live state to project (static
    /// labels, dividers, generic list/field widgets driven entirely by
    /// their owning view's `set_items`/`set_rows` calls).
    ///
    /// **A widget that wraps other widgets must forward this to its
    /// children** -- same rule, same hazard, as `redraw_after`/
    /// `scroll_top`/`activation` above.
    fn sync(&mut self, _ctx: &RenderCtx) {}

    /// This widget's scroll-top row index, if it scrolls. `None` for
    /// widgets with no scrolling concept (the default): static labels,
    /// `MenuList` (deliberately never scrolls — see `menu::MenuList`'s
    /// doc comment), and any widget short enough to fit its viewport.
    ///
    /// Exists for the same reason [`Self::selected_index`]/
    /// [`Self::selected_key`] do: a caller that rebuilds a screen from
    /// live model state on every event must carry the user's *viewport*
    /// forward, not just their cursor — otherwise a scrolled list snaps
    /// back to `top_index == 0` on the next unrelated event and
    /// `list::reconcile_top_index` re-lands the selected row at the
    /// viewport's bottom edge. Latent on today's Devices screen (4 rows
    /// fit, nothing scrolls in practice); not latent on a longer list
    /// rebuilt on every live event — see
    /// `.planning/design/2026-09-02-field-list-widget-ruling.md` §4.7.
    ///
    /// **A widget that wraps another scrolling widget must forward
    /// this** — same failure mode as [`Self::redraw_after`]'s "a wrapper
    /// that doesn't forward silently looks like `None` instead of
    /// forgotten" hazard (pico-link-vxc, D2).
    fn scroll_top(&self) -> Option<usize> {
        None
    }
}
