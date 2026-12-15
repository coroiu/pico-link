//! The USB AUDIO Settings entry (bead `pico-link-53wk.5`, design
//! `.planning/design/2026-12-15-usb-mode-ux.md` sec 4): the row's value, the
//! two-option picker, the "Switch to ...?" confirm, the "Restarting" message
//! and the "Back to ..." notice. All copy is the design's string table.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::convert::Infallible;

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use crate::input::NavIntent;
use crate::render::theme::Tone;
use crate::render::{Action, Canvas, ConfirmView, FocusEvent, ListItemKey, MessageView, PaintKey, RenderCtx, Screen, Verb, Widget};

use super::super::usb_class::UsbClassStatus;
use super::super::{Command, ModelHandle, ScreenId, SettingsPickerKind};
use super::picker::{build_picker_view_screen, PickerOption};

/// The row label, the picker and confirm titles, and the notice title.
pub(crate) const USB_AUDIO_TITLE: &str = "USB audio";
/// The picker note on the trial row, and the Settings row's value.
const TESTING: &str = "testing";
const CONFIRM_BODY: &str = "Pico Link restarts. It may show up as a new sound device.";
const RESTARTING: &str = "Restarting";

/// The Settings row's value: the active mode's name, `testing` while a trial
/// is pending, `None` (no row) until C has reported.
pub(crate) fn row_value(status: UsbClassStatus) -> Option<&'static str> {
    if !status.known() {
        None
    } else if status.trial != 0 {
        Some(TESTING)
    } else {
        Some(UsbClassStatus::class_name(status.active))
    }
}

/// Picker options: Full then Compatible, the check on the active class, the
/// trial row's note reading `testing` instead of its technical name.
fn options(status: UsbClassStatus) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let option = |class: u8| {
        let note = if status.trial == class { TESTING } else { UsbClassStatus::class_tech(class) };
        PickerOption {
            key: ListItemKey::from_u64(u64::from(class)),
            label: String::from(UsbClassStatus::class_name(class)),
            note: Some((String::from(note), Tone::Secondary)),
            selectable: true,
            locked: false,
        }
    };
    (vec![option(2), option(1)], Some(ListItemKey::from_u64(u64::from(status.active))))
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
        let class = u8::try_from(key.as_u64()).unwrap_or(0);
        if class == model_for_pick.borrow().usb_class.active || !matches!(class, 1 | 2) {
            return Action::None;
        }
        let commands = Rc::clone(&commands);
        Action::PushView(Box::new(move || build_confirm_screen(class, commands)))
    };
    build_picker_view_screen(ScreenId::SettingsPicker(SettingsPickerKind::UsbClass), USB_AUDIO_TITLE, projection, on_pick)
}

fn build_confirm_screen(class: u8, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    let view = ConfirmView::new(format!("Switch to {}?", UsbClassStatus::class_name(class)), CONFIRM_BODY, Verb::Restart, move || {
        commands.borrow_mut().push_back(Command::SetUsbClass { class });
        Action::PushView(Box::new(|| Screen::new(USB_AUDIO_TITLE, vec![Box::new(MessageView::new(RESTARTING))])))
    });
    Screen::new(USB_AUDIO_TITLE, vec![Box::new(view)])
}

/// The "Back to ..." notice's copy.
pub(crate) struct UsbNotice {
    headline: String,
    body: String,
}

impl UsbNotice {
    /// A trial of the other class reverted; `active` is the class now running.
    pub(crate) fn reverted(active: u8) -> Self {
        let back = UsbClassStatus::class_name(active);
        let failed = UsbClassStatus::class_name(UsbClassStatus::other(active));
        Self { headline: format!("Back to {back}"), body: format!("{failed} didn't start. Pico Link went back to {back}.") }
    }
}

/// A [`MessageView`] A or B dismisses. Dropping it (either button) acks the
/// one-shot result to C, so a notice never dismissed returns next boot.
struct NoticeView {
    message: MessageView,
    commands: Rc<RefCell<VecDeque<Command>>>,
}

impl Drop for NoticeView {
    fn drop(&mut self) {
        self.commands.borrow_mut().push_back(Command::AckUsbClassResult);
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
            FocusEvent::Activated => Action::PopView,
            _ => Action::None,
        }
    }

    fn on_intent(&mut self, _intent: NavIntent) -> Action {
        Action::None
    }
}

pub(crate) fn build_usb_notice_screen(notice: UsbNotice, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    let message = MessageView::new(notice.headline).with_subline(notice.body);
    Screen::new(USB_AUDIO_TITLE, vec![Box::new(NoticeView { message, commands })])
}
