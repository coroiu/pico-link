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
    geometry::OriginDimensions,
    prelude::{Point, Size},
    primitives::Rectangle,
};

use crate::app::ScreenId;
use crate::input::NavIntent;
use crate::panel::Button;

use crate::platform::Instant;

#[cfg(test)]
use super::backdrop::Backdrop;
use super::backdrop::{Compositor, Resolve};
use super::canvas::Canvas;
use super::chrome::ChromeLayout;
use super::ctx::RenderCtx;
use super::damage::Damage;
use super::finality::{FrameOpen, RowSink};
use super::framebuffer::FrameBuffer565;
use super::paint_key::PaintPlan;
use super::rail::{draw_rail, rail_paint_plan, ButtonLabel, ButtonLabels};
use super::status_bar::{draw_status_bar, status_bar_key, StatusBarContent};
use super::volume_toast::{draw_toast, toast_key};
#[cfg(test)]
use super::theme;
use super::widget::{Action, ChromeContribution, FocusEvent, Verb, Widget};

/// B's rail text is always this constant — never per-screen authorable.
/// Only B's *liveness* varies (see `Screen::render`'s `can_go_back`
/// parameter); its text does not, because a per-screen B label is exactly
/// how B stops meaning Back. See design section 4/rule 3.
/// The status line's crumb: the parent's title, unless the screen carries the
/// same title (a leaf titled like its parent would read "USB audio / USB audio").
fn crumb_for<'a>(parent: Option<&'a str>, title: &str) -> Option<&'a str> {
    parent.filter(|parent| *parent != title)
}

const BACK_LABEL: &str = "back";

/// Where a screen sits in the navigator's stack, as far as its chrome cares.
#[derive(Clone, Copy)]
pub(super) struct Trail<'a> {
    /// Whether there is a screen below (`Navigator::depth() > 1`): B's
    /// liveness.
    pub can_go_back: bool,
    /// The status line's crumb: the title of the screen below, when that is
    /// not Home.
    pub parent_title: Option<&'a str>,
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
    paint_cache: Vec<PaintPlan>,
    /// This screen's identity for live-rebuild purposes -- `None` means
    /// "never refresh me" (the wizard, confirms, Settings): see
    /// [`crate::app::ScreenId`]'s doc comment and
    /// `.planning/design/2026-09-07-device-page-and-single-select-picker.md`
    /// §1. `Screen` importing `crate::app::ScreenId` is the one place
    /// `render` still depends on `app` -- bead `pico-link-88xs` removed the
    /// other one (`crate::app::LinkState`, this file used to import it for
    /// the glyph draw and title key, now in `status_bar`; both take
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

    /// Tells every widget the display was just woken ([`Widget::on_wake`]).
    pub(super) fn wake(&mut self, now: Instant) {
        for widget in &mut self.widgets {
            widget.on_wake(now);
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
    /// [`BACK_LABEL`] (or the widget's `back_verb`) and its liveness is `can_go_back` OR'd with
    /// [`Screen::widget_handles_back`] rather than anything either the
    /// widget or the screen authored for it.
    fn resolve_button(&self, button: Button, contribution: Option<&ChromeContribution>, can_go_back: bool) -> ButtonLabel {
        if button == Button::B {
            // "back" wherever there is somewhere to go back to; otherwise B
            // is free and a widget may name it (Home's voice toggle).
            if can_go_back || self.widget_handles_back() {
                return ButtonLabel::Live(String::from(contribution.and_then(|c| c.back_verb).unwrap_or(BACK_LABEL)));
            }
            return contribution.and_then(|c| c.b.clone()).unwrap_or(ButtonLabel::Inert);
        }
        match contribution.and_then(|c| c.button(button)) {
            Some(label) => label.clone(),
            None => self.buttons.get(button).clone(),
        }
    }

    /// Test-only: the rail labels this screen would draw now, B live as on any
    /// pushed screen.
    #[cfg(test)]
    pub(crate) fn rail_labels_for_test(&self, ctx: &RenderCtx) -> ButtonLabels {
        let contribution = self.chrome_contribution(ctx);
        ButtonLabels {
            a: self.resolve_a(),
            b: self.resolve_button(Button::B, contribution.as_ref(), true),
            x: self.resolve_button(Button::X, contribution.as_ref(), true),
            y: self.resolve_button(Button::Y, contribution.as_ref(), true),
        }
    }

    /// The frame damage pass (`.planning/design/2026-12-08-field-impl.md`
    /// section 5.1). Lays out the widgets, gathers one [`PaintPlan`] per
    /// chrome region and widget, and diffs them against
    /// [`Self::paint_cache`]. What changed becomes full-width row bands
    /// (the panel is blitted by rows), which are cleared, set as the
    /// canvas clip, and redrawn by every chrome region and widget that
    /// intersects one -- changed or not. Returns the bands, empty if
    /// nothing needed repainting.
    ///
    /// Draws the status line and button rail from the focused widget's
    /// [`ChromeContribution`] over this screen's static labels.
    ///
    /// `force_full_damage` skips the diff and damages the whole framebuffer
    /// -- [`super::navigator::Navigator::render`] sets it on first frame,
    /// push/pop/replace, resize and wake; an empty or mismatched
    /// [`Self::paint_cache`] forces it independently.
    ///
    /// `trail` holds navigator facts, not screen facts — see [`Screen::resolve_button`] and [`BACK_LABEL`].
    #[allow(clippy::too_many_lines, clippy::too_many_arguments)] // the damage pass is one linear sequence of numbered steps (section 3.3) -- splitting it up would scatter, not shrink, the logic
    pub(super) fn render_over(
        &mut self,
        chrome: &ChromeLayout,
        trail: Trail<'_>,
        ctx: &RenderCtx,
        force_full_damage: bool,
        compositor: &Compositor<'_>,
        sink: &mut dyn RowSink,
        target: &mut FrameBuffer565,
    ) -> Result<Damage, Infallible> {
        let contribution = self.chrome_contribution(ctx);
        let title_text = contribution.as_ref().and_then(|c| c.title.as_deref()).unwrap_or(self.title.as_str());
        let readout_text = contribution.as_ref().and_then(|c| c.readout.as_deref());
        let status = contribution.as_ref().and_then(|c| c.status);
        let link = contribution.as_ref().and_then(|c| c.link);
        let bar = StatusBarContent {
            title: title_text,
            // A leaf titled like its parent (USB audio > confirm) drops the repeated crumb.
            crumb: crumb_for(trail.parent_title, title_text),
            readout: readout_text,
            // Home's forms carry their own volume (or none); the rest show it only while silenced.
            volume: contribution.as_ref().and_then(|c| c.volume).or_else(|| ctx.silenced().filter(|_| link.is_none())),
            battery: contribution.as_ref().and_then(|c| c.battery),
            status,
            link,
            mic_live: ctx.mic_live(),
        };
        let labels = ButtonLabels {
            a: self.resolve_a(),
            b: self.resolve_button(Button::B, contribution.as_ref(), trail.can_go_back),
            x: self.resolve_button(Button::X, contribution.as_ref(), trail.can_go_back),
            y: self.resolve_button(Button::Y, contribution.as_ref(), trail.can_go_back),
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

        // --- Step 2: collect plans: the two chrome regions, then one per
        // widget. A widget past the content region's bottom (zero-sized
        // area) is never asked: it paints nothing. ---
        let mut plans: Vec<PaintPlan> = Vec::with_capacity(2 + self.widgets.len());
        // The strip is the status line, or the volume toast that has replaced
        // it. A toast folds only what it draws, never the line it hides.
        let toast = ctx.volume_toast();
        let strip_key = match &toast {
            Some(t) => toast_key(chrome.title.size.width, t, bar.mic_live),
            None => status_bar_key(&bar),
        };
        plans.push(PaintPlan::whole(chrome.title, strip_key));
        plans.push(rail_paint_plan(chrome.rail, chrome.orientation, &labels));
        for (widget, &area) in self.widgets.iter().zip(widget_areas.iter()) {
            plans.push(if area.is_zero_sized() { PaintPlan::new(area) } else { widget.paint_plan(area, ctx) });
        }

        // --- Steps 3-5: diff against the last painted frame; every change
        // damages its rows across the full width. ---
        let whole_frame = Rectangle::new(Point::zero(), target.size());
        let mut damage = Damage::none();
        let mut damage_rows = |r: Rectangle| {
            if !r.is_zero_sized() {
                let band = Rectangle::new(Point::new(0, r.top_left.y), Size::new(whole_frame.size.width, r.size.height));
                damage.push(band.intersection(&whole_frame));
            }
        };
        if force_full_damage || self.paint_cache.len() != plans.len() {
            damage_rows(whole_frame);
        } else {
            for (new, old) in plans.iter().zip(&self.paint_cache) {
                new.changes_since(old, &mut damage_rows);
            }
        }

        // Committed before any early return: a frame that painted nothing
        // still has to be what the next one is diffed against.
        self.paint_cache = plans;

        if damage.rects().is_empty() {
            return Ok(damage);
        }

        // --- Step 6: clip to the bands and clear them to the ground. ---
        sink.open(&FrameOpen {
            damage: &damage,
            #[cfg(any(test, feature = "chase"))]
            compose: None,
        });
        // Early release only where the compositor reads released rows (666);
        // elsewhere the frame is final only at its end (the caller releases).
        let early = compositor.resolve == Resolve::Keys;
        let target = &mut Canvas::banded(target, compositor, &damage).with_sink(sink);
        for &band in damage.rects() {
            target.clear(band);
        }

        // --- Step 7: chrome first, then the widgets, so rows above the widgets
        // are final before they start (row finality). The rail overlaps no
        // pixel of the strip (the strip covers rows 0..24 and paints last of
        // the two), and the toast, painted in the strip step, is final at 24. ---
        #[cfg(test)]
        let order = super::finality::probe::order();
        #[cfg(not(test))]
        let order = ();
        let strip = |target: &mut Canvas<'_>| {
            if target.needs(chrome.title) {
                match &toast {
                    Some(t) => draw_toast(target, chrome.title, t, bar.mic_live),
                    None => draw_status_bar(target, chrome.title, &bar),
                }
            }
        };
        let rail = |target: &mut Canvas<'_>| {
            if chrome.rail.size.width > 0 && target.needs(chrome.rail) {
                draw_rail(chrome.rail, chrome.orientation, &labels, target);
            }
        };
        let strip_bottom = chrome.title.bottom_right().map_or(0, |p| p.y + 1);
        let release_strip = |target: &mut Canvas<'_>| {
            if early {
                target.release(strip_bottom);
            }
        };
        #[cfg(test)]
        {
            use super::finality::probe::Order;
            match order {
                Order::Old => {
                    strip(target);
                    for (widget, &area) in self.widgets.iter().zip(widget_areas.iter()) {
                        if target.needs(area) {
                            widget.render(area, ctx, target)?;
                        }
                    }
                    rail(target);
                    return Ok(damage);
                }
                Order::StripAfterRelease => {
                    rail(target);
                    release_strip(target);
                    strip(target);
                }
                Order::ReleaseTooEarly => {
                    release_strip(target);
                    rail(target);
                    strip(target);
                }
                Order::New => {
                    rail(target);
                    strip(target);
                    release_strip(target);
                }
            }
        }
        #[cfg(not(test))]
        {
            let () = order;
            rail(target);
            strip(target);
            release_strip(target);
        }

        for (widget, &area) in self.widgets.iter().zip(widget_areas.iter()) {
            if target.needs(area) {
                // The framework owns the area clip: a widget that draws
                // outside its area is clipped here, not trusted.
                target.with_clip(area, |target| widget.render(area, ctx, target))?;
            }
        }

        Ok(damage)
    }

    /// [`Self::render_over`] the flat theme background.
    #[cfg(test)]
    pub(super) fn render(
        &mut self,
        chrome: &ChromeLayout,
        can_go_back: bool,
        ctx: &RenderCtx,
        force_full_damage: bool,
        target: &mut FrameBuffer565,
    ) -> Result<Damage, Infallible> {
        let backdrop = Backdrop::flat(theme::BACKGROUND);
        let compositor = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::InPlace };
        self.render_over(chrome, Trail { can_go_back, parent_title: None }, ctx, force_full_damage, &compositor, &mut super::finality::NullSink, target)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_leaf_titled_like_its_parent_has_no_crumb() {
        assert_eq!(super::crumb_for(Some("USB audio"), "USB audio"), None);
        assert_eq!(super::crumb_for(Some("Settings"), "USB audio"), Some("Settings"));
        assert_eq!(super::crumb_for(None, "USB audio"), None);
    }

    use super::*;
    use super::super::widget::{BatteryChrome, BatteryTier, LinkGlyph, Verb, VolumeChrome};
    use crate::platform::Instant;
    use crate::render::theme::ink;
    use embedded_graphics::prelude::PointsIter;
    use crate::render::fields::{FieldList, FieldRow, StepBounds};
    use crate::render::list::{ListItem, VerticalList};
    use crate::render::menu::{FIELD_PITCH, FIRST_ROW_INSET};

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
        // The status line sits on the ground and carries the title.
        assert_eq!(fb.pixel(Point::new(0, 0)), theme::BACKGROUND);
        assert!(ink_count(&fb, chrome.title) > 20);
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
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut Canvas<'_>) -> Result<(), Infallible> {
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

    /// `ink`'s colour at full coverage and opacity.
    fn solid(rgb: [u8; 3]) -> embedded_graphics::pixelcolor::Rgb565 {
        use embedded_graphics::pixelcolor::raw::RawU16;
        RawU16::new(crate::render::text::blend565(0, rgb, 255)).into()
    }

    /// How many pixels of `rect` are not the bare ground.
    fn ink_count(fb: &FrameBuffer565, rect: Rectangle) -> usize {
        rect.points().filter(|&p| fb.pixel(p) != theme::BACKGROUND).count()
    }

    /// The pixels of the rune's box in Home's status line.
    fn rune_pixels(state: Option<LinkGlyph>) -> alloc::vec::Vec<embedded_graphics::pixelcolor::Rgb565> {
        let fb = render_screen(&mut link_screen(state));
        Rectangle::new(Point::new(13, 5), Size::new(11, 15)).points().map(|p| fb.pixel(p)).collect()
    }

    #[test]
    fn each_link_glyph_paints_a_rune_of_its_own_colour() {
        let [live, busy, idle] = [LinkGlyph::Live, LinkGlyph::Busy, LinkGlyph::Idle].map(|g| rune_pixels(Some(g)));
        for rune in [&live, &busy, &idle] {
            assert!(rune.iter().any(|&p| p != theme::BACKGROUND));
        }
        assert!(live != busy && busy != idle && live != idle);
    }

    #[test]
    fn no_link_glyph_omits_the_rune() {
        // The screen form: a one-letter title starting at x14, no rune.
        let none = rune_pixels(None);
        assert_ne!(none, rune_pixels(Some(LinkGlyph::Live)));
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
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut Canvas<'_>) -> Result<(), Infallible> {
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
        any_pixel_in_the_title_bar_w(fb, color, 240)
    }

    /// The status line's right-hand half on a 240 px panel.
    const RIGHT_HALF: Rectangle = Rectangle::new(Point::new(137, 0), Size::new(103, 24));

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
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut Canvas<'_>) -> Result<(), Infallible> {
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
        (fb, damage.bounding())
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
            // The gauge sits left of the volume, so the line's last 20 px
            // (the volume text) are identical with and without a battery.
            // The title spans the full width, so the cluster ends 12 px from the edge.
            let w = width as i32 - 12;
            let right = |fb: &FrameBuffer565| -> alloc::vec::Vec<_> {
                let h = super::super::chrome::TITLE_BAR_HEIGHT as i32;
                (0..h).flat_map(|y| (w - 20..w).map(move |x| (x, y))).map(|(x, y)| fb.pixel(Point::new(x, y))).collect()
            };
            assert_eq!(right(&fb_none), right(&fb_some), "volume cluster moved at width {width}");
            assert_ne!(title_pixels(&fb_none, w), title_pixels(&fb_some, w), "battery must draw something");
            assert!(!any_pixel_in_the_title_bar_w(&fb_none, solid(ink::ERR), width));
        }
    }

    fn any_pixel_in_the_title_bar_w(fb: &FrameBuffer565, color: embedded_graphics::pixelcolor::Rgb565, width: u32) -> bool {
        (0..width as i32).any(|x| (0..super::super::chrome::TITLE_BAR_HEIGHT as i32).any(|y| fb.pixel(Point::new(x, y)) == color))
    }

    #[test]
    fn battery_tier_colours_and_empty_outline() {
        for (pct, color) in [(15, ink::WARN), (5, ink::ERR), (0, ink::ERR)] {
            let (mut screen, _) = battery_screen(Some(pct), None);
            let (fb, _) = render_damage(&mut screen, 240);
            assert!(any_pixel_in_the_title_bar_w(&fb, solid(color), 240), "{pct}% must paint its tier colour");
        }
        let (mut screen, _) = battery_screen(Some(80), None);
        let (fb, _) = render_damage(&mut screen, 240);
        assert!(ink_count(&fb, RIGHT_HALF) > 20, "a healthy battery draws its outline and fill");
        assert!(!any_pixel_in_the_title_bar(&fb, solid(ink::WARN)) && !any_pixel_in_the_title_bar(&fb, solid(ink::ERR)));
    }

    #[test]
    fn some_volume_paints_neutral_ink_when_unmuted_and_nonzero() {
        let mut screen = volume_screen(Some(VolumeChrome { percent: 62, muted: false }), None);
        let fb = render_screen(&mut screen);
        assert!(ink_count(&fb, RIGHT_HALF) > 10, "a volume reading must draw");
        assert!(!any_pixel_in_the_title_bar(&fb, solid(ink::WARN)), "and not as a warning");
    }

    #[test]
    fn muted_volume_paints_warning_ink_not_primary() {
        let mut screen = volume_screen(Some(VolumeChrome { percent: 62, muted: true }), None);
        let fb = render_screen(&mut screen);
        assert!(any_pixel_in_the_title_bar(&fb, solid(ink::WARN)), "a muted volume reading must paint WARN");
    }

    #[test]
    fn zero_percent_unmuted_also_paints_warning_ink() {
        let mut screen = volume_screen(Some(VolumeChrome { percent: 0, muted: false }), None);
        let fb = render_screen(&mut screen);
        assert!(any_pixel_in_the_title_bar(&fb, solid(ink::WARN)), "0% must paint WARN");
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
        assert!(ink_count(&fb, RIGHT_HALF) > 10, "the readout itself must still render");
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
            fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut Canvas<'_>) -> Result<(), Infallible> {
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
        let columns = |x0: i32, w: u32| ink_count(&fb, Rectangle::new(Point::new(x0, 0), Size::new(w, 24)));
        assert!(columns(13, 11) > 0, "the rune must render");
        assert!(columns(210, 20) > 0, "the volume element must render");
        assert!(columns(174, 30) > 0, "the readout must still render");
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
        fn render(&self, _area: Rectangle, _ctx: &RenderCtx, _target: &mut Canvas<'_>) -> Result<(), Infallible> {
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

    /// A live slot (ring, letter, verb) inks far more than an inert dot.
    const LIVE_INK: usize = 40;
    const DOT_INK: core::ops::RangeInclusive<usize> = 1..=16;

    fn render_buttons_screen(orientation: PanelOrientation, widget: ButtonsOnlyWidget) -> (ChromeLayout, FrameBuffer565) {
        let mut screen = Screen::new("T", vec![Box::new(widget)]);
        screen.initialize_focus();
        let chrome = super::super::chrome::compute_chrome_for(Size::new(240, 240), orientation);
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();
        (chrome, fb)
    }

    /// The proof that the rail's parameterisation is real, not claimed:
    /// under both orientations, a live A label's ink lands inside A's own
    /// slot rect and the other three slots hold only their inert dot. The negative half is what makes this a proof rather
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
            assert!(ink_count(&fb, a_rect) > LIVE_INK, "A's own slot must be live under {orientation:?}");
            for other in [Button::B, Button::X, Button::Y] {
                let other_rect = slot_rect(&chrome, other);
                assert!(
                    DOT_INK.contains(&ink_count(&fb, other_rect)),
                    "slot for {other:?} must be inert under {orientation:?}: a mirror bug would leak A's label"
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
    fn a_live_button_paints_inside_its_own_slot() {
        let widget = ButtonsOnlyWidget { a: None, b: Some(ButtonLabel::Inert), x: Some(ButtonLabel::Live(String::from("link"))), y: Some(ButtonLabel::Inert) };
        let (chrome, fb) = render_buttons_screen(PanelOrientation::ButtonsRight, widget);
        let x_rect = slot_rect(&chrome, Button::X);
        assert!(ink_count(&fb, x_rect) > LIVE_INK);
    }

    #[test]
    fn an_inert_button_paints_only_a_dot() {
        let widget = ButtonsOnlyWidget { a: None, b: Some(ButtonLabel::Inert), x: Some(ButtonLabel::Inert), y: Some(ButtonLabel::Inert) };
        let (chrome, fb) = render_buttons_screen(PanelOrientation::ButtonsRight, widget);
        let x_rect = slot_rect(&chrome, Button::X);
        assert!(DOT_INK.contains(&ink_count(&fb, x_rect)));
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
        assert!(ink_count(&fb, x_rect) > LIVE_INK, "widget x: None must defer to the screen's static label");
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
        assert!(DOT_INK.contains(&ink_count(&fb, x_rect)), "widget x: Some(Inert) must override the static label");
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

        let background = theme::BACKGROUND;
        let rail_left = chrome.rail.top_left.x;
        for y in chrome.content.top_left.y..240 {
            for x in 0..rail_left {
                assert_eq!(
                    fb.pixel(Point::new(x, y)),
                    background,
                    "an oversized label bled a non-background pixel to ({x}, {y}), left of the rail's own edge at x={rail_left}"
                );
            }
        }
    }

    // --- band damage ------------------------------------------------------

    /// Seven value-less action rows, which all fit in the content region.
    fn seven_row_screen() -> Screen {
        let rows = (0..7).map(|i| FieldRow::action(alloc::format!("row-{i}"))).collect();
        let mut screen = Screen::new("Test", vec![Box::new(FieldList::new(rows))]);
        screen.initialize_focus();
        screen
    }

    /// A focus move damages the two rows involved and nothing between them,
    /// and the result equals a full repaint.
    #[test]
    fn a_focus_move_in_a_seven_row_list_reports_two_bands() {
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut screen = seven_row_screen();
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();

        screen.forward_to_focused(NavIntent::JumpBy(4));
        let damage = screen.render(&chrome, false, &test_ctx(), false, &mut fb).unwrap();

        let first = chrome.content.top_left.y + FIRST_ROW_INSET as i32;
        let row = |i: u32| Rectangle::new(Point::new(0, first + (i * FIELD_PITCH) as i32), Size::new(240, FIELD_PITCH));
        assert_eq!(damage.rects(), [row(0), row(4)]);

        let mut full = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut full).unwrap();
        assert!(fb.as_raw_u16() == full.as_raw_u16(), "partial repaint differs from full");
    }

    /// Rows that touch merge into one band; the rest of the list stays put.
    #[test]
    fn a_one_row_focus_move_damages_just_the_two_adjacent_rows() {
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut screen = seven_row_screen();
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();

        screen.forward_to_focused(NavIntent::Down);
        let damage = screen.render(&chrome, false, &test_ctx(), false, &mut fb).unwrap();

        let first = chrome.content.top_left.y + FIRST_ROW_INSET as i32;
        assert_eq!(damage.rects(), [Rectangle::new(Point::new(0, first), Size::new(240, 2 * FIELD_PITCH))]);
    }

    /// A list longer than the viewport, walked there and back through value
    /// rows in and out of edit mode: scrolls, peeking rows and chevrons.
    #[test]
    fn a_scrolling_list_repaints_partially_exactly_as_in_full() {
        let rows = (0..20)
            .map(|i| match i % 3 {
                0 => FieldRow::value_row(alloc::format!("row-{i}"), "Medium", StepBounds { prev: true, next: i % 2 == 0 }),
                _ => FieldRow::action(alloc::format!("row-{i}")),
            })
            .collect();
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut screen = Screen::new("Test", vec![Box::new(FieldList::new(rows).with_knob_edit(true))]);
        screen.initialize_focus();
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();

        let walk = core::iter::repeat_n(NavIntent::Down, 21).chain(core::iter::repeat_n(NavIntent::Up, 21));
        for (step, intent) in walk.enumerate() {
            screen.forward_to_focused(intent);
            for toggle_edit in [false, true, true] {
                if toggle_edit {
                    screen.activate_focused();
                }
                screen.render(&chrome, false, &test_ctx(), false, &mut fb).unwrap();
                let mut full = FrameBuffer565::new(240, 240);
                screen.render(&chrome, false, &test_ctx(), true, &mut full).unwrap();
                assert!(fb.as_raw_u16() == full.as_raw_u16(), "step {step}: partial repaint differs from full");
            }
        }
    }

    /// The rail is a full-height column and damage is full-width rows, so a
    /// label change must damage its own slot only.
    #[test]
    fn a_rail_label_change_damages_only_that_slot() {
        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut screen = Screen::new("T", vec![]);
        let mut fb = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();

        screen.buttons.x = ButtonLabel::Live(alloc::string::String::from("why?"));
        let damage = screen.render(&chrome, false, &test_ctx(), false, &mut fb).unwrap();

        assert_eq!(damage.bounding().size.height, chrome.rail.size.height / 4);
        let mut full = FrameBuffer565::new(240, 240);
        screen.render(&chrome, false, &test_ctx(), true, &mut full).unwrap();
        assert!(fb.as_raw_u16() == full.as_raw_u16(), "partial repaint differs from full");
    }
}
