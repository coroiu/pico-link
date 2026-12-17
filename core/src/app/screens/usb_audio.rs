//! The USB AUDIO Settings entry (bead `pico-link-53wk.5`, design
//! `.planning/design/2026-12-15-usb-mode-ux.md` sec 4): the row's value, the
//! two-option picker with the 96 kHz row under it, the "Switch to ...?" confirm, the "Restarting" message
//! the "Back to ..." notice and the 96 kHz confirm. All copy is the design's string table.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::convert::Infallible;

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use crate::input::NavIntent;
use crate::render::theme::Tone;
use crate::render::{Action, Canvas, ConfirmView, FocusEvent, HelpRef, ListItemKey, MessageView, PaintKey, RenderCtx, Screen, Verb, Widget};

use super::super::usb_class::UsbClassStatus;
use super::super::{Command, ModelHandle, ScreenId, SettingsPickerKind};
use super::help;
use super::picker::{build_picker_view_screen_with, PickerExtras, PickerOption};

/// The row label, the picker and confirm titles, and the notice title.
pub(crate) const USB_AUDIO_TITLE: &str = "USB audio";
/// The Hide setting's row label, info page title and confirm headline stem.
pub(crate) const HIDE_TITLE: &str = "Hide USB audio";
/// The hide confirm's body: when it hides and what the computer may do. The copy-editor's longer lines wrap
/// to 4 lines at 240 px (measured), so this shorter wording stands; it keeps "disconnect" and the speaker fact.
pub(crate) const HIDE_CONFIRM_BODY: &str = "Hides 30 s after headphones disconnect. Apps may use speakers.";

/// The picker note on the trial row, and the Settings row's value.
pub(crate) const TESTING: &str = "Trying";
const RESTARTING: &str = "Restarting";
/// The revert notice's headline: it names no mode, so it reads without having picked one.
const NOTICE_HEADLINE: &str = "Switch didn't work";

/// The Settings row's value: the active mode's name, `Trying` while a switch
/// is not yet kept, `None` (no row) until C has reported.
pub(crate) fn row_value(status: UsbClassStatus) -> Option<String> {
    if !status.offered() {
        None
    } else if status.trial != 0 {
        Some(String::from(TESTING))
    } else {
        Some(UsbClassStatus::class_name(status.active))
    }
}

/// The 96 kHz row's value: `Trying` while a change is pending, else the committed state.
pub(crate) fn toggle_value(status: UsbClassStatus) -> &'static str {
    if status.hires.pending {
        TESTING
    } else if status.hires.on {
        "On"
    } else {
        "Off"
    }
}

/// The state a pick of the 96 kHz row asks for: the opposite of the committed state, or
/// the committed state itself while a change is pending (confirming cancels the trial,
/// like picking the committed class).
fn toggle_target(status: UsbClassStatus) -> bool {
    status.hires.on == status.hires.pending
}

/// Picker options: Standard, Compatible, then the 96 kHz row (only when the image has it;
/// `On` / `Off`, `Trying` while a change rides the trial), the check on the active class,
/// the trial row's note reading `Trying`. What each row is for sits under the rows, for the
/// focused one (see [`help::usb_mode_note`]).
fn options(status: UsbClassStatus) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let option = |class: u8| {
        PickerOption {
            key: ListItemKey::from_u64(u64::from(class)),
            label: UsbClassStatus::class_name(class),
            note: (status.trial == class).then(|| (String::from(TESTING), Tone::Secondary)),
            selectable: true,
            locked: false,
        }
    };
    let mut rows: Vec<PickerOption> = [2, 1].into_iter().filter(|c| status.supports(*c)).map(option).collect();
    if status.hires.supported {
        rows.push(PickerOption {
            key: ListItemKey::from_u64(help::KEY_TOGGLE),
            label: String::from(help::TOGGLE_LABEL),
            note: Some((String::from(toggle_value(status)), Tone::Secondary)),
            selectable: true,
            locked: false,
        });
    }
    (rows, Some(ListItemKey::from_u64(u64::from(status.active))))
}

/// The picker. Picking the checked row does nothing; any other row pushes the
/// confirm (also when it is the committed row during a trial: confirming
/// cancels the trial).
pub(crate) fn build_usb_audio_picker_screen(model: &ModelHandle, commands: &Rc<RefCell<VecDeque<Command>>>) -> Screen {
    let model_for_projection = Rc::clone(model);
    let projection = move || options(model_for_projection.borrow().usb_class);
    let model_for_pick = Rc::clone(model);
    let commands = Rc::clone(commands);
    let on_pick = move |key: ListItemKey| {
        if key.as_u64() == help::KEY_TOGGLE {
            let on = toggle_target(model_for_pick.borrow().usb_class);
            let commands = Rc::clone(&commands);
            return Action::PushView(Box::new(move || build_toggle_confirm_screen(on, commands)));
        }
        let class = u8::try_from(key.as_u64()).unwrap_or(0);
        if class == model_for_pick.borrow().usb_class.active || !model_for_pick.borrow().usb_class.supports(class) {
            return Action::None;
        }
        let commands = Rc::clone(&commands);
        Action::PushView(Box::new(move || build_confirm_screen(class, commands)))
    };
    let model_for_help = Rc::clone(model);
    let help_lookup: crate::render::DynHelpLookup = Rc::new(move |key| {
        let page = if model_for_help.borrow().usb_class.hires.supported { &help::USB_AUDIO_96K } else { &help::USB_AUDIO };
        Some(HelpRef::at_option(page, key))
    });
    let extras = PickerExtras {
        help: None,
        help_dyn: Some(help_lookup),
        footer: Some(|key| help::usb_mode_note(key.as_u64())),
    };
    build_picker_view_screen_with(ScreenId::SettingsPicker(SettingsPickerKind::UsbClass), USB_AUDIO_TITLE, None, extras, projection, on_pick)
}

/// The confirm body: the target mode's volume behaviour, in the info page's
/// words, then what the restart may do.
pub(crate) fn confirm_body(class: u8) -> String {
    let volume = if class == 1 { help::VOLUME_ONE_WAY } else { help::VOLUME_BOTH_WAYS };
    format!("{volume} A new device may appear.")
}

/// The 96 kHz confirm's body for the state it asks for.
pub(crate) const fn toggle_confirm_body(on: bool) -> &'static str {
    if on {
        help::TOGGLE_CONFIRM_ON_BODY
    } else {
        help::TOGGLE_CONFIRM_OFF_BODY
    }
}

fn build_toggle_confirm_screen(on: bool, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    let headline = if on { help::TOGGLE_CONFIRM_ON_HEADLINE } else { help::TOGGLE_CONFIRM_OFF_HEADLINE };
    let view = ConfirmView::new(headline, toggle_confirm_body(on), Verb::Restart, move || {
        commands.borrow_mut().push_back(Command::SetUsbHires { on });
        Action::PushView(Box::new(|| Screen::new(USB_AUDIO_TITLE, vec![Box::new(MessageView::new(RESTARTING))])))
    });
    Screen::new(USB_AUDIO_TITLE, vec![Box::new(view)])
}

fn build_confirm_screen(class: u8, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    let view = ConfirmView::new(format!("Switch to {}?", UsbClassStatus::class_name(class)), confirm_body(class), Verb::Restart, move || {
        commands.borrow_mut().push_back(Command::SetUsbClass { class });
        Action::PushView(Box::new(|| Screen::new(USB_AUDIO_TITLE, vec![Box::new(MessageView::new(RESTARTING))])))
    });
    Screen::new(USB_AUDIO_TITLE, vec![Box::new(view)])
}

/// Sets "Hide USB audio" and stages its apply-and-persist.
pub(crate) fn set_hide(model: &ModelHandle, on: bool) {
    let mut m = model.borrow_mut();
    m.usb_hide = on;
    m.usb_hide_save_pending = true;
}

/// The "Hide USB audio?" confirm, shown only when turning the setting On.
pub(crate) fn build_hide_confirm_screen(model: &ModelHandle) -> Screen {
    let model = Rc::clone(model);
    let view = ConfirmView::new("Hide USB audio?", HIDE_CONFIRM_BODY, Verb::TurnOn, move || {
        set_hide(&model, true);
        Action::PopView
    });
    Screen::new(HIDE_TITLE, vec![Box::new(view)])
}

/// The revert notice's copy.
pub(crate) struct UsbNotice {
    headline: String,
    body: String,
}

impl UsbNotice {
    #[cfg(test)]
    pub(crate) fn body_for_test(&self) -> &str {
        &self.body
    }

    /// A trial reverted; `active` is the class now running and `last_trial` the
    /// class that failed (`0` = C does not know; with two modes the failed one is the
    /// other). `toggle` = the 96 kHz setting was the change (GET_INFO `usb_hires` bit 4):
    /// the notice names it, and the class is not blamed.
    pub(crate) fn reverted(active: u8, last_trial: u8, toggle: bool) -> Self {
        let now = UsbClassStatus::class_name(active);
        let body = if toggle {
            String::from(help::TOGGLE_REVERT_BODY)
        } else if matches!(last_trial, 1..=2) && last_trial != active {
            format!("{} didn't work after two tries. Pico Link is on {now} again.", UsbClassStatus::class_name(last_trial))
        } else {
            format!("{} didn't work after two tries. Pico Link is on {now} again.", UsbClassStatus::class_name(UsbClassStatus::other(active)))
        };
        Self { headline: String::from(NOTICE_HEADLINE), body }
    }
}

/// A [`MessageView`] A or B dismisses. Only those two paths ack the one-shot
/// result to C (A in `on_focus`, B in `on_intent`, which the navigator offers
/// first). Dropping it any other way (the stack was pruned or truncated under
/// it) does NOT ack: it clears the shown flag so the notice returns on the
/// next report, and C keeps the result for next boot.
struct NoticeView {
    message: MessageView,
    commands: Rc<RefCell<VecDeque<Command>>>,
    shown: Rc<Cell<bool>>,
    acked: bool,
}

impl NoticeView {
    /// Acks once per notice; the shown flag stays set until C clears the result.
    fn ack(&mut self) {
        if !self.acked {
            self.acked = true;
            self.commands.borrow_mut().push_back(Command::AckUsbClassResult);
        }
    }
}

impl Drop for NoticeView {
    fn drop(&mut self) {
        if !self.acked {
            self.shown.set(false);
        }
    }
}

impl Widget for NoticeView {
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
        match event {
            FocusEvent::Activated => {
                self.ack();
                Action::PopView
            }
            _ => Action::None,
        }
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        if intent == NavIntent::Back {
            self.ack();
        }
        Action::None
    }
}

pub(crate) fn build_usb_notice_screen(notice: UsbNotice, commands: Rc<RefCell<VecDeque<Command>>>, shown: Rc<Cell<bool>>) -> Screen {
    let message = MessageView::new(notice.headline).with_subline(notice.body);
    Screen::new(USB_AUDIO_TITLE, vec![Box::new(NoticeView { message, commands, shown, acked: false })])
}
