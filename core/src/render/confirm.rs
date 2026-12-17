//! [`ConfirmView`]: the destructive-action confirmation -- a lifted card with a
//! headline, a short body and two buttons, drawn as the Field mock `a_confirm`
//! (design `.planning/design/2026-12-08-field-impl.md` section 7).
//!
//! The two buttons are not a focus list. They mirror the hardware: A (and the
//! centre/knob press) does the destructive verb, B keeps. B needs no handling
//! here, because `Navigator` pops on `Back` and popping is what keeping means.
//! The confirmation is therefore the second deliberate press after the one
//! that opened it, and no movement intent does anything.
//!
//! A is armed only once the card has been drawn and has then been up for
//! [`ARM_DWELL`], so a double press, or two buttons in one input batch, cannot
//! confirm something nobody has seen. The clock is `App::tick`'s, which both
//! the firmware loop and `run.rs` drive. Waking the display restarts the
//! dwell.

#![allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use alloc::boxed::Box;
use alloc::string::String;
use core::cell::Cell;
use core::convert::Infallible;
use core::time::Duration;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::platform::Instant;

use super::backdrop::Lift;
use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::paint::Paint;
use super::paint_key::PaintKey;
use super::rail::ButtonLabel;
use super::text::{face, Anchor, Role};
use super::theme::ink;
use super::widget::{Action, ChromeContribution, FocusEvent, Verb, Widget};

/// Seed for [`ConfirmView::paint_key`].
const CONFIRM_PAINT_KEY_SEED: u64 = 11;

/// How long the card must have been on screen before A confirms.
pub(crate) const ARM_DWELL: Duration = Duration::from_millis(300);

/// What B reads on the rail, and the safe button on the card.
const KEEP_RAIL: &str = "keep";
const KEEP_BUTTON: &str = "Keep";

// The mock's coordinates, with `y` measured from the content's top (screen row
// 24 in the mock).
const CARD_X: i32 = 18;
const CARD_TOP: i32 = 28;
const CARD_HEIGHT: u32 = 140;
const HEADLINE_BASELINE: i32 = 62;
const BODY_BASELINE: i32 = 84;
const BODY_PITCH: i32 = 16;
// A headline too wide for one line takes two, and the body closes up under it.
const TALL_HEADLINE_BASELINE: i32 = 52;
const TALL_HEADLINE_PITCH: i32 = 18;
const TALL_BODY_BASELINE: i32 = 90;
const TALL_BODY_PITCH: i32 = 14;
const BODY_LINES: usize = 3;
const BUTTON_X: i32 = 34;
const BUTTON_TOP: i32 = 124;
const BUTTON_HEIGHT: u32 = 30;
const BUTTON_GAP: i32 = 8;
const BUTTON_BASELINE: i32 = 144;

/// Text width available inside the card on a content area `width` wide.
pub(crate) const fn text_width(width: u32) -> u32 {
    width.saturating_sub(2 * CARD_X as u32 + 12)
}

/// Turns whole seconds left into a countdown line.
pub type CountdownWords = fn(u64) -> String;

/// A destructive confirmation. See the module doc.
pub struct ConfirmView {
    headline: String,
    body: String,
    status_title: Option<String>,
    verb: Verb,
    confirm: Box<dyn Fn() -> Action>,
    /// Keep word on the rail (B) and on the card's safe button.
    keep_rail: &'static str,
    keep_button: &'static str,
    /// How long the card must be up before A confirms ([`ARM_DWELL`] unless set).
    arm_dwell: Duration,
    /// Draw the confirm button in the plain cream ink, not the danger red:
    /// nothing is lost by it (the phone-pairing Allow).
    plain_accent: bool,
    /// Draw the confirm button dim until it is armed.
    dim_until_armed: bool,
    /// A countdown line under the body: the deadline and the words for a whole
    /// number of seconds left.
    countdown: Option<(Instant, CountdownWords)>,
    /// Runs when B keeps (the navigator then pops).
    on_keep: Option<Box<dyn Fn()>>,
    /// When the card was first drawn.
    shown_at: Cell<Option<Instant>>,
    /// The time of the latest [`Widget::sync`], which precedes every dispatch.
    now: Instant,
}

impl ConfirmView {
    /// `verb` names the destructive action on the rail and, capitalised, on
    /// the card's button; `confirm` runs when it is pressed.
    #[must_use]
    pub fn new(headline: impl Into<String>, body: impl Into<String>, verb: Verb, confirm: impl Fn() -> Action + 'static) -> Self {
        Self { headline: headline.into(), body: body.into(), status_title: None, verb, confirm: Box::new(confirm), keep_rail: KEEP_RAIL, keep_button: KEEP_BUTTON, arm_dwell: ARM_DWELL, plain_accent: false, dim_until_armed: false, countdown: None, on_keep: None, shown_at: Cell::new(None), now: Instant::from_micros(0) }
    }

    /// Names the safe button: `rail` on the rail (B), `button` on the card.
    #[must_use]
    pub fn with_keep_words(mut self, rail: &'static str, button: &'static str) -> Self {
        self.keep_rail = rail;
        self.keep_button = button;
        self
    }

    /// Replaces the arm dwell.
    #[must_use]
    pub fn with_arm_dwell(mut self, dwell: Duration) -> Self {
        self.arm_dwell = dwell;
        self
    }

    /// Draws the confirm button in plain ink, not danger red, and dim until armed.
    #[must_use]
    pub fn with_plain_dim_confirm(mut self) -> Self {
        self.plain_accent = true;
        self.dim_until_armed = true;
        self
    }

    /// A third line counting down to `deadline`; `words` turns the whole
    /// seconds left (rounded up) into its text. The body then wraps to 2 lines.
    #[must_use]
    pub fn with_countdown(mut self, deadline: Instant, words: CountdownWords) -> Self {
        self.countdown = Some((deadline, words));
        self
    }

    /// Runs `f` when B keeps the card, before it pops.
    #[must_use]
    pub fn on_keep(mut self, f: impl Fn() + 'static) -> Self {
        self.on_keep = Some(Box::new(f));
        self
    }

    fn seconds_left(&self, now: Instant) -> Option<u64> {
        self.countdown.as_ref().map(|(deadline, _)| deadline.saturating_duration_since(now).as_micros().div_ceil(1_000_000) as u64)
    }

    fn armed_at(&self, now: Instant) -> bool {
        self.shown_at.get().is_some_and(|shown| now.saturating_duration_since(shown) >= self.arm_dwell)
    }

    /// Shows `title` in the status line in place of the screen's own title.
    #[must_use]
    pub fn with_status_title(mut self, title: impl Into<String>) -> Self {
        self.status_title = Some(title.into());
        self
    }

    fn armed(&self) -> bool {
        self.armed_at(self.now)
    }

    fn button_word(&self) -> String {
        let mut chars = self.verb.as_str().chars();
        chars.next().map(|first| first.to_ascii_uppercase()).into_iter().chain(chars).collect()
    }
}

impl Widget for ConfirmView {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        constraints
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn activation(&self) -> Option<Verb> {
        Some(self.verb)
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        match event {
            FocusEvent::Activated if self.armed() => (self.confirm)(),
            _ => Action::None,
        }
    }

    fn sync(&mut self, ctx: &RenderCtx) {
        self.now = ctx.now();
    }

    fn on_intent(&mut self, intent: crate::input::NavIntent) -> Action {
        if intent == crate::input::NavIntent::Back {
            if let Some(f) = &self.on_keep {
                f();
            }
        }
        Action::None
    }

    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        let now = ctx.now();
        let to_arm = match self.shown_at.get() {
            Some(shown) if self.dim_until_armed && !self.armed_at(now) => Some(self.arm_dwell.saturating_sub(now.saturating_duration_since(shown))),
            _ => None,
        };
        let to_second = self.countdown.as_ref().map(|(deadline, _)| {
            let micros = deadline.saturating_duration_since(now).as_micros() as u64;
            // Time until the whole-second count changes (>= 1 us so it always advances).
            Duration::from_micros(if micros == 0 { 1_000_000 } else { (micros - 1) % 1_000_000 + 1 })
        });
        match (to_arm, to_second) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn on_wake(&mut self, now: Instant) {
        // A card never drawn stays unarmed until it is.
        if self.shown_at.get().is_some() {
            self.shown_at.set(Some(now));
        }
    }

    fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
        Some(ChromeContribution {
            title: self.status_title.clone(),
            back_verb: Some(self.keep_rail),
            x: Some(ButtonLabel::Inert),
            y: Some(ButtonLabel::Inert),
            ..ChromeContribution::default()
        })
    }

    fn paint_key(&self, _ctx: &RenderCtx) -> PaintKey {
        let now = _ctx.now();
        PaintKey::of(CONFIRM_PAINT_KEY_SEED)
            .fold_str(&self.headline)
            .fold_str(&self.body)
            .fold_str(self.verb.as_str())
            .fold(self.seconds_left(now).unwrap_or(u64::MAX))
            .fold(u64::from(self.dim_until_armed && self.armed_at(now)))
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        if self.shown_at.get().is_none() {
            self.shown_at.set(Some(ctx.now()));
        }
        target.with_clip(area, |c| {
            let Point { x: left, y: top } = area.top_left;
            let width = area.size.width as i32;
            let center_x = left + width / 2;

            let card = Rectangle::new(
                Point::new(left + CARD_X, top + CARD_TOP),
                Size::new((width - 2 * CARD_X).max(0) as u32, CARD_HEIGHT),
            );
            c.fill_rrect(card, 12 * 16, Paint::Lift(Lift::Dialog));
            c.stroke_rrect(card, 12 * 16, 16, ink::text(ink::HAIRLINE));

            let fits = text_width(area.size.width);
            let heading = face(Role::Heading);
            let headline = heading.wrap(&self.headline, fits, 2);
            let (first, pitch, body_first, body_pitch) = if headline.len() > 1 {
                (TALL_HEADLINE_BASELINE, TALL_HEADLINE_PITCH, TALL_BODY_BASELINE, TALL_BODY_PITCH)
            } else {
                (HEADLINE_BASELINE, 0, BODY_BASELINE, BODY_PITCH)
            };
            for (i, line) in headline.iter().enumerate() {
                let at = Point::new(center_x, top + first + i as i32 * pitch);
                heading.draw(c, line, at, Anchor::CenterBaseline, ink::text(ink::PRIMARY));
            }

            let small = face(Role::Small);
            for (i, line) in small.wrap(&self.body, fits, if self.countdown.is_some() { BODY_LINES - 1 } else { BODY_LINES }).iter().enumerate() {
                let at = Point::new(center_x, top + body_first + i as i32 * body_pitch);
                small.draw(c, line, at, Anchor::CenterBaseline, ink::text(ink::SECONDARY));
            }

            if let Some(((_, words), secs)) = self.countdown.as_ref().zip(self.seconds_left(ctx.now())) {
                let at = Point::new(center_x, top + body_first + 2 * body_pitch);
                small.draw(c, &words(secs), at, Anchor::CenterBaseline, ink::text(ink::HINT));
            }

            let button_width = ((width - 2 * BUTTON_X - BUTTON_GAP) / 2).max(0);
            let button = |x: i32| Rectangle::new(Point::new(x, top + BUTTON_TOP), Size::new(button_width as u32, BUTTON_HEIGHT));
            let keep_x = left + BUTTON_X;
            let confirm_x = keep_x + button_width + BUTTON_GAP;
            c.fill_rrect(button(keep_x), 8 * 16, Paint::Lift(Lift::Selected));
            let armed = self.armed_at(ctx.now());
            let dim = self.dim_until_armed && !armed;
            let (fill, label) = match (self.plain_accent, dim) {
                (false, _) => (ink::of(ink::ERR, ink::percent(90)), ink::of(ink::ON_ERR, ink::PRIMARY)),
                (true, false) => (ink::of(ink::INK, ink::percent(90)), ink::of(ink::ON_ERR, ink::PRIMARY)),
                (true, true) => (ink::of(ink::INK, ink::TERTIARY), ink::of(ink::ON_ERR, ink::HALF)),
            };
            c.fill_rrect(button(confirm_x), 8 * 16, Paint::Ink(fill));

            let strong = face(Role::MetaStrong);
            let label_at = |x: i32| Point::new(x + button_width / 2, top + BUTTON_BASELINE);
            strong.draw(c, self.keep_button, label_at(keep_x), Anchor::CenterBaseline, ink::text(ink::VOLUME));
            let word = self.button_word();
            strong.draw(c, &word, label_at(confirm_x), Anchor::CenterBaseline, label);
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloc::rc::Rc;
    use core::cell::Cell;

    use super::*;
    use crate::input::NavIntent;
    use crate::render::FrameBuffer565;

    fn view(count: &Rc<Cell<u32>>) -> ConfirmView {
        let count = Rc::clone(count);
        ConfirmView::new("Forget Cans?", "Gone.", Verb::Forget, move || {
            count.set(count.get() + 1);
            Action::PopView
        })
    }

    fn at(micros: u64) -> RenderCtx {
        RenderCtx::at(Instant::from_micros(micros))
    }

    fn draw(view: &ConfirmView, micros: u64) {
        let mut fb = FrameBuffer565::new(206, 216);
        let area = Rectangle::new(Point::zero(), Size::new(206, 216));
        Canvas::flat(&mut fb, |c| view.render(area, &at(micros), c)).unwrap();
    }

    #[test]
    fn activation_is_ignored_until_the_card_has_been_up_for_the_dwell() {
        let count = Rc::new(Cell::new(0));
        let mut view = view(&count);
        let press = |view: &mut ConfirmView, micros| {
            view.sync(&at(micros));
            view.on_focus(FocusEvent::Activated)
        };
        // Never drawn: no amount of waiting arms it.
        press(&mut view, 10_000_000);
        draw(&view, 10_000_000);
        press(&mut view, 10_299_999);
        // A later repaint does not restart the dwell.
        draw(&view, 10_299_999);
        assert_eq!(count.get(), 0);
        assert!(matches!(press(&mut view, 10_300_000), Action::PopView));
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn only_activation_confirms() {
        let count = Rc::new(Cell::new(0));
        let mut view = view(&count);
        view.on_focus(FocusEvent::Gained);
        draw(&view, 0);
        view.sync(&at(1_000_000));
        for intent in [NavIntent::Up, NavIntent::Down, NavIntent::Left, NavIntent::Right, NavIntent::Back, NavIntent::ShortcutX, NavIntent::ShortcutY] {
            assert!(matches!(view.on_intent(intent), Action::None));
        }
        view.on_focus(FocusEvent::Lost);
        assert_eq!(count.get(), 0);
        assert!(matches!(view.on_focus(FocusEvent::Activated), Action::PopView));
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn a_long_unbroken_name_stays_inside_the_card() {
        // Content widths of the 240x240 and 320x240 panels.
        for width in [206, 286] {
            let render = |headline: &str| {
                let view = ConfirmView::new(headline, "Gone.", Verb::Forget, || Action::None);
                let mut fb = FrameBuffer565::new(width, 216);
                let area = Rectangle::new(Point::zero(), Size::new(width, 216));
                Canvas::flat(&mut fb, |c| view.render(area, &at(0), c)).unwrap();
                fb
            };
            let empty = render("");
            let long = render("Forget WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW?");
            let inside = CARD_X + 6..width as i32 - CARD_X - 6;
            for (a, b) in empty.pixels().zip(long.pixels()) {
                assert!(a.1 == b.1 || inside.contains(&a.0.x), "{width}: headline drew at {:?}", a.0);
            }
        }
    }

    #[test]
    fn the_rail_names_the_verb_and_keep() {
        let view = view(&Rc::new(Cell::new(0)));
        let contribution = view.chrome_contribution(&at(0)).unwrap();
        assert_eq!(view.activation().map(Verb::as_str), Some("forget"));
        assert_eq!(contribution.back_verb, Some("keep"));
        assert_eq!(view.button_word(), "Forget");
    }
}
