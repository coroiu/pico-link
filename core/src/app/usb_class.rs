//! The USB audio class state the device screen shows (bead `pico-link-53wk.5`,
//! design `.planning/design/2026-12-15-usb-mode-ux.md` sec 4). C owns the
//! record (`PL:S:12`) and its trial/commit/revert machine; core only mirrors
//! what C pushes in [`super::Event::UsbClassStatus`] and asks for a switch or
//! an ack through [`super::Command`].

use alloc::rc::Rc;

use super::screens::usb_audio::{build_usb_notice_screen, UsbNotice};
use super::App;

/// The one-shot trial result: the last trial went back to the committed class.
pub const USB_RESULT_REVERTED: u8 = 2;

/// What C last reported. Every field is `0` (unknown / none) until it reports;
/// classes are `1` (UAC1, "Compatible") or `2` (UAC2, "Full").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsbClassStatus {
    /// The class this boot enumerated as.
    pub active: u8,
    /// The persisted, host-confirmed class.
    pub committed: u8,
    /// The class being trialled, `0` = no trial pending.
    pub trial: u8,
    /// `0` none, `1` committed, `2` reverted. One-shot: C clears it on an ack.
    pub last_result: u8,
}

impl UsbClassStatus {
    /// Normalises a wire quadruple: classes outside `1|2` read as unknown.
    #[must_use]
    pub fn from_wire(active: u8, committed: u8, trial: u8, last_result: u8) -> Self {
        let class = |v: u8| if matches!(v, 1 | 2) { v } else { 0 };
        Self { active: class(active), committed: class(committed), trial: class(trial), last_result }
    }

    /// The row and screens are only offered once C has reported a class.
    #[must_use]
    pub fn known(&self) -> bool {
        self.active != 0
    }

    /// The user-facing name of a class (`""` for an unknown one).
    #[must_use]
    pub const fn class_name(class: u8) -> &'static str {
        match class {
            1 => "Compatible",
            2 => "Full",
            _ => "",
        }
    }

    /// The technical name shown as secondary text.
    #[must_use]
    pub const fn class_tech(class: u8) -> &'static str {
        match class {
            1 => "UAC1",
            2 => "UAC2",
            _ => "",
        }
    }

    /// The other class.
    #[must_use]
    pub const fn other(class: u8) -> u8 {
        match class {
            1 => 2,
            2 => 1,
            _ => 0,
        }
    }
}

impl App {
    /// Folds C's [`super::Event::UsbClassStatus`]. A reverted one-shot result
    /// pushes the "Back to ..." notice once; it stays unacked in C until the
    /// notice is dismissed, so a notice never dismissed comes back next boot.
    pub fn set_usb_class_status(&mut self, status: UsbClassStatus) {
        self.model.borrow_mut().usb_class = status;
        if status.last_result != USB_RESULT_REVERTED {
            self.usb_notice_shown = false;
        } else if !self.usb_notice_shown && status.known() {
            self.usb_notice_shown = true;
            let notice = UsbNotice::reverted(status.active);
            let commands = Rc::clone(&self.commands);
            self.navigator.push(build_usb_notice_screen(notice, commands));
        }
        self.mark_model_changed();
    }
}
