//! The USB audio class state the device screen shows (bead `pico-link-53wk.5`,
//! design `.planning/design/2026-12-15-usb-mode-ux.md` sec 4). C owns the
//! record (`PL:S:12`) and its trial/commit/revert machine; core only mirrors
//! what C pushes in [`super::Event::UsbClassStatus`] and asks for a switch or
//! an ack through [`super::Command`].

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use core::cell::Cell;

use super::screens::usb_audio::{build_usb_notice_screen, UsbNotice};
use super::App;

/// The one-shot trial result: the last trial went back to the committed class.
pub const USB_RESULT_REVERTED: u8 = 2;

/// GET_INFO `usb_hires` byte bits (bead `pico-link-f1rf.16.8`).
const HIRES_SUPPORTED: u8 = 1 << 0;
const HIRES_ON: u8 = 1 << 1;
const HIRES_OFFERED: u8 = 1 << 2;
const HIRES_PENDING: u8 = 1 << 3;
const HIRES_LAST_REVERT: u8 = 1 << 4;

/// The 96 kHz USB toggle as C last reported it (bead `pico-link-f1rf.16.8`,
/// design `2026-12-17-hires-as-setting.md`): all `false` until C reports, and
/// `supported` stays `false` on an image built without `PL_HIRES_USB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsbHires {
    /// This image has the toggle (`PL_HIRES_USB`).
    pub supported: bool,
    /// The committed toggle.
    pub on: bool,
    /// This boot's descriptors offer 96 kHz to the host.
    pub offered: bool,
    /// A toggle change rides the pending trial.
    pub pending: bool,
    /// The last revert's candidate differed from committed in the 96 kHz axis (the
    /// notice names 96 kHz); one-shot like `last_result`.
    pub last_revert: bool,
}

impl UsbHires {
    /// Decodes the wire byte.
    #[must_use]
    pub const fn from_wire(byte: u8) -> Self {
        Self {
            supported: byte & HIRES_SUPPORTED != 0,
            on: byte & HIRES_ON != 0,
            offered: byte & HIRES_OFFERED != 0,
            pending: byte & HIRES_PENDING != 0,
            last_revert: byte & HIRES_LAST_REVERT != 0,
        }
    }
}

/// What C last reported. Every field is `0` (unknown / none) until it reports;
/// classes are `1` (UAC1, "Compatible") or `2` (UAC2, "Standard"). 96 kHz is a
/// separate toggle ([`UsbHires`]), not a class: the v0.19/v0.20 "Hi-res" class 3
/// is gone (bead `pico-link-f1rf.16.8`).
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
    /// Bit N set = this image accepts class N (`PL_UC_MODES_SUPPORTED`). The
    /// row is offered only when at least two modes are supported.
    pub modes_supported: u8,
    /// The class whose trial last went back (one-shot context for `last_result`
    /// = reverted; `0` = unknown, e.g. the notice survived a power cycle).
    /// RAM-only in C, so it names the failed mode only in the boot that reverted.
    pub last_trial: u8,
    /// The 96 kHz toggle state (GET_INFO `usb_hires`).
    pub hires: UsbHires,
}

impl UsbClassStatus {
    /// Normalises the wire fields: `committed` and `trial` outside `1..=3` read
    /// as none (3 is only ever a stale value from older firmware; the modes mask
    /// no longer offers it). A non-zero `active` is kept even when it is a class
    /// this image does not know (a future one), so it can be named neutrally.
    #[must_use]
    pub fn from_wire(active: u8, committed: u8, trial: u8, last_result: u8, modes_supported: u8, last_trial: u8, hires: u8) -> Self {
        let class = |v: u8| if matches!(v, 1..=3) { v } else { 0 };
        Self { active, committed: class(committed), trial: class(trial), last_result, modes_supported, last_trial: class(last_trial), hires: UsbHires::from_wire(hires) }
    }

    /// The row and screens are only offered once C has reported a class.
    #[must_use]
    pub fn known(&self) -> bool {
        self.active != 0
    }

    /// Whether this image accepts `class` (`1..=3`): its bit in the mask C
    /// reported. `3` (Hi-res) is set only by a firmware built with `PL_HIRES_USB`.
    #[must_use]
    pub fn supports(&self, class: u8) -> bool {
        matches!(class, 1..=3) && self.modes_supported & (1 << class) != 0
    }

    /// The row and picker exist only when there is a real choice: C has
    /// reported and at least two modes are supported.
    #[must_use]
    pub fn offered(&self) -> bool {
        self.known() && u8::from(self.supports(1)) + u8::from(self.supports(2)) >= 2
    }

    /// The user-facing name of a class; a class this image does not know is
    /// named `Mode N`, as the web card does.
    #[must_use]
    pub fn class_name(class: u8) -> String {
        match class {
            1 => String::from("Compatible"),
            2 => String::from("Standard"),
            3 => String::from("Hi-res"),
            n => format!("Mode {n}"),
        }
    }

    /// The short plain meaning of a mode (same words as the web card). The UAC
    /// names appear only in the USB audio info page.
    #[must_use]
    pub const fn class_meaning(class: u8) -> &'static str {
        match class {
            1 => "For game consoles and older devices",
            2 => "For computers",
            3 => "For 96 kHz music",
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
    /// pushes the "Back to ..." notice once. `usb_notice_shown` stays set while
    /// the notice is up and after an A/B dismissal (which acks to C); it is
    /// cleared when C's result clears, which re-arms the next revert. A notice
    /// that is dropped without a dismissal (the stack was truncated under it)
    /// clears it too, with no ack, so the notice returns on the next report.
    pub fn set_usb_class_status(&mut self, status: UsbClassStatus) {
        self.model.borrow_mut().usb_class = status;
        if status.last_result != USB_RESULT_REVERTED {
            self.usb_notice_shown.set(false);
        } else if !self.usb_notice_shown.get() && status.known() && matches!(status.active, 1..=3) {
            self.usb_notice_shown.set(true);
            let notice = UsbNotice::reverted(status.active, status.last_trial, status.hires.last_revert);
            let commands = Rc::clone(&self.commands);
            let shown: Rc<Cell<bool>> = Rc::clone(&self.usb_notice_shown);
            self.navigator.push(build_usb_notice_screen(notice, commands, shown));
        }
        self.mark_model_changed();
    }
}
