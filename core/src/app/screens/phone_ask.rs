//! The phone-pairing screens of a screen board (bead `pico-link-l838.22.5`, design
//! `.planning/design/2026-12-17-phone-pairing-ux.md` sections 1-2): the Allow/Ignore modal
//! pushed when a phone asks to pair, the 1.5 s "Phone allowed" flash, and the Phone
//! control info page's row title.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use core::cell::Cell;
use core::time::Duration;

use core::convert::Infallible;

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use crate::platform::Instant;
use crate::render::{Action, Canvas, ConfirmView, FocusEvent, MessageView, PaintKey, RenderCtx, Screen, Verb, Widget};

use super::super::ScreenId;

/// The modal's status title and the Settings row's label: the same words, so the
/// user finds the switch that stops these.
pub(crate) const PHONE_CONTROL_TITLE: &str = "Phone control";
const HEADLINE: &str = "Allow a new phone?";
const BODY: &str = "A phone is asking to pair. Allow or Ignore?";
const BODY_REPLACES: &str = "A phone is asking to pair. Allowing it removes the phone used longest ago.";
const ALLOWED: &str = "Phone allowed";
const ALLOWED_REPLACED: &str = "Phone allowed. The phone used longest ago was removed.";

/// How long the held confirm lives on C's side: the countdown's length.
pub(crate) const ASK_WINDOW: Duration = Duration::from_secs(30);
/// A longer dwell than a normal confirm: this card arrives unbidden, mid-gesture.
pub(crate) const ASK_ARM_DWELL: Duration = Duration::from_millis(1000);
/// How long "Phone allowed" stays up.
pub(crate) const ALLOWED_HOLD: Duration = Duration::from_millis(1500);

fn countdown_words(seconds: u64) -> String {
    format!("Allow within {seconds} s")
}

/// The modal for request `gen`, first seen at `now`. A (armed) or the joystick press
/// sets `answer` to `Some(true)` and pops; B sets `Some(false)` and the navigator pops.
/// `App::handle_input` turns the answer into the command.
/// `replaces`: every phone slot is taken, so allowing removes the phone used longest ago
/// (bead `pico-link-l838.22.18`); the body says so before the choice is made.
pub(crate) fn build_phone_ask_screen(gen: u8, now: Instant, answer: &Rc<Cell<Option<bool>>>, replaces: bool) -> Screen {
    let on_allow = Rc::clone(answer);
    let on_ignore = Rc::clone(answer);
    let view = ConfirmView::new(HEADLINE, if replaces { BODY_REPLACES } else { BODY }, Verb::Allow, move || {
        on_allow.set(Some(true));
        Action::PopView
    })
    .with_status_title(PHONE_CONTROL_TITLE)
    .with_keep_words("ignore", "Ignore")
    .with_arm_dwell(ASK_ARM_DWELL)
    .with_plain_dim_confirm()
    .with_countdown(now + ASK_WINDOW, countdown_words)
    .on_keep(move || on_ignore.set(Some(false)));
    Screen::new(PHONE_CONTROL_TITLE, vec![Box::new(view)]).with_id(ScreenId::PhoneAsk(gen))
}

/// [`MessageView`] that A dismisses (so does B, by the navigator) and that declares when it
/// is due to go: `App::tick` pops it once `deadline` passes.
struct AllowedView {
    message: MessageView,
    deadline: Instant,
}

impl Widget for AllowedView {
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
        self.message.measure(constraints, ctx)
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        self.message.render(area, ctx, target)
    }

    fn paint_key(&self, ctx: &RenderCtx) -> PaintKey {
        self.message.paint_key(ctx)
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn activation(&self) -> Option<Verb> {
        Some(Verb::Done)
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        if event == FocusEvent::Activated {
            Action::PopView
        } else {
            Action::None
        }
    }

    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        Some(self.deadline.saturating_duration_since(ctx.now()).max(Duration::from_micros(1)))
    }
}

/// The flash after Allow, due at `now + ALLOWED_HOLD`. Any press dismisses it and does
/// nothing else.
pub(crate) fn build_phone_allowed_screen(now: Instant, replaced: bool) -> Screen {
    let view = AllowedView { message: MessageView::new(if replaced { ALLOWED_REPLACED } else { ALLOWED }), deadline: now + ALLOWED_HOLD };
    Screen::new(PHONE_CONTROL_TITLE, vec![Box::new(view)]).with_id(ScreenId::PhoneAllowed)
}
