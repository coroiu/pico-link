//! The one hardware button of a headless board (BOOTSEL on a Pico 2 W):
//! gesture recognition, the action each gesture runs, and the LED feedback --
//! design `.planning/design/2026-12-14-bootsel-button.md` sections 3 to 5.
//!
//! The platform only delivers raw samples ([`App::button_sample`]); everything
//! that can be decided without hardware is decided here, so it is testable.

use super::events::Command;
use super::model::{ConnectOutcomeResult, DeviceAddr, PairedDevice};
use super::radio_actions::{cancel_scan, connect, disconnect, set_quality};
use super::screens::ldac_quality::LDAC_QUALITY_ADAPTIVE;
use super::voice::VoiceRequest;
use super::{truncate_device_name, App, ConnectInitiator};

/// Held this long, the press is a hold and fires while still held.
pub const LONG_PRESS_US: u64 = 1_000_000;
/// How long after a release a second press still makes a double press.
pub const DOUBLE_GAP_US: u64 = 350_000;

/// HID Consumer-page usages (`firmware/src/media_keys.h`).
pub const MEDIA_USAGE_PLAY_PAUSE: u16 = 0x00CD;
pub const MEDIA_USAGE_SCAN_NEXT: u16 = 0x00B5;

/// What a gesture does. The discriminants are the wire and flash values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ButtonAction {
    #[default]
    None = 0,
    PlayPause = 1,
    NextTrack = 2,
    VoiceToggle = 3,
    PairNew = 4,
    ConnectToggle = 5,
    NextDevice = 6,
    LdacQualityCycle = 7,
    // 8: reserved (was "Allow a phone"; never shipped as a default). It decodes
    // as `None`, so a stored or restored 8 loses the binding instead of the map.
}

impl ButtonAction {
    /// `None` for an id this build does not know.
    #[must_use]
    pub const fn try_from_wire(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::None,
            1 => Self::PlayPause,
            2 => Self::NextTrack,
            3 => Self::VoiceToggle,
            4 => Self::PairNew,
            5 => Self::ConnectToggle,
            6 => Self::NextDevice,
            7 => Self::LdacQualityCycle,
            8 => Self::None,
            _ => return None,
        })
    }

    #[must_use]
    pub const fn to_wire(self) -> u8 {
        self as u8
    }
}

/// The action assigned to each gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ButtonMap {
    pub single: ButtonAction,
    pub double: ButtonAction,
    pub hold: ButtonAction,
}

impl Default for ButtonMap {
    fn default() -> Self {
        Self { single: ButtonAction::VoiceToggle, double: ButtonAction::PlayPause, hold: ButtonAction::PairNew }
    }
}

impl ButtonMap {
    /// `[single, double, hold]` from flash: an unknown id is `None`, never a guess.
    #[must_use]
    pub fn from_wire(bytes: [u8; 3]) -> Self {
        let a = |v| ButtonAction::try_from_wire(v).unwrap_or_default();
        Self { single: a(bytes[0]), double: a(bytes[1]), hold: a(bytes[2]) }
    }

    /// Like [`Self::from_wire`] but refuses any unknown id (host and backup input).
    #[must_use]
    pub fn try_from_wire(bytes: [u8; 3]) -> Option<Self> {
        Some(Self {
            single: ButtonAction::try_from_wire(bytes[0])?,
            double: ButtonAction::try_from_wire(bytes[1])?,
            hold: ButtonAction::try_from_wire(bytes[2])?,
        })
    }

    #[must_use]
    pub const fn to_wire(self) -> [u8; 3] {
        [self.single.to_wire(), self.double.to_wire(), self.hold.to_wire()]
    }

    const fn action(self, gesture: Gesture) -> ButtonAction {
        match gesture {
            Gesture::Single => self.single,
            Gesture::Double => self.double,
            Gesture::Long => self.hold,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Single,
    Double,
    Long,
}

#[derive(Debug, Clone, Copy, Default)]
enum PressState {
    /// No released sample seen yet: a button held through boot is ignored.
    #[default]
    Unarmed,
    Idle,
    Down { since_us: u64 },
    /// Released after a short press, waiting for a second one.
    Gap { released_us: u64 },
    /// The gesture already fired; ignore until release.
    Spent,
}

/// Turns raw samples into gestures.
#[derive(Debug, Clone, Copy, Default)]
pub struct Recognizer {
    state: PressState,
}

impl Recognizer {
    /// Feeds one sample. `double_mapped` false removes the double-press wait,
    /// so a single press fires on release.
    /// Forgets any press in progress: a press already down, or a single still
    /// waiting out the double gap, fires nothing (it must be released first).
    fn reset_unarmed(&mut self) {
        self.state = PressState::Unarmed;
    }

    /// The current press was used up elsewhere: its release fires nothing.
    fn set_spent(&mut self) {
        self.state = PressState::Spent;
    }

    pub fn sample(&mut self, pressed: bool, now_us: u64, double_mapped: bool) -> Option<Gesture> {
        match self.state {
            PressState::Unarmed | PressState::Spent => {
                if !pressed {
                    self.state = PressState::Idle;
                }
                None
            }
            PressState::Idle => {
                if pressed {
                    self.state = PressState::Down { since_us: now_us };
                }
                None
            }
            PressState::Down { since_us } => {
                if !pressed {
                    if double_mapped {
                        self.state = PressState::Gap { released_us: now_us };
                        None
                    } else {
                        self.state = PressState::Idle;
                        Some(Gesture::Single)
                    }
                } else if now_us.saturating_sub(since_us) >= LONG_PRESS_US {
                    self.state = PressState::Spent;
                    Some(Gesture::Long)
                } else {
                    None
                }
            }
            PressState::Gap { released_us } => {
                let expired = now_us.saturating_sub(released_us) >= DOUBLE_GAP_US;
                match (pressed, expired) {
                    (true, false) => {
                        self.state = PressState::Spent;
                        Some(Gesture::Double)
                    }
                    (true, true) => {
                        // A late sample: the first press was a single, this
                        // one starts over.
                        self.state = PressState::Down { since_us: now_us };
                        Some(Gesture::Single)
                    }
                    (false, true) => {
                        self.state = PressState::Idle;
                        Some(Gesture::Single)
                    }
                    (false, false) => None,
                }
            }
        }
    }
}

/// One-shot LED feedback ([`App::take_led_cue`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedCue {
    /// A gesture fired.
    Ack(Gesture),
    /// The action is unavailable.
    Reject,
    /// A new value, shown as that many inversions.
    Value(u8),
}

/// [`LedCue`] wire values; `0` is "nothing".
pub const LED_CUE_NONE: u8 = 0;
pub const LED_CUE_ACK_SINGLE: u8 = 1;
pub const LED_CUE_ACK_DOUBLE: u8 = 2;
pub const LED_CUE_ACK_HOLD: u8 = 3;
pub const LED_CUE_REJECT: u8 = 4;
/// Value cue `n` is `LED_CUE_VALUE_BASE | n`.
pub const LED_CUE_VALUE_BASE: u8 = 0x10;

impl LedCue {
    #[must_use]
    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Ack(Gesture::Single) => LED_CUE_ACK_SINGLE,
            Self::Ack(Gesture::Double) => LED_CUE_ACK_DOUBLE,
            Self::Ack(Gesture::Long) => LED_CUE_ACK_HOLD,
            Self::Reject => LED_CUE_REJECT,
            Self::Value(n) => LED_CUE_VALUE_BASE | n,
        }
    }
}

/// The steady pattern the LED should show under any one-shot cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LedBase {
    /// The board's ordinary link status.
    Status = 0,
    /// The button's pair flow is scanning or connecting.
    Pairing = 1,
    /// The headset microphone is live.
    Voice = 2,
    /// A phone is asking to pair and waits for the button (bead
    /// `pico-link-l838.22.3`): outranks every other base.
    PhoneAsking = 3,
}

/// How an action went.
enum Outcome {
    Done,
    /// Done, and the new value is worth showing.
    Value(u8),
    Unavailable,
}

impl Outcome {
    fn done_if(ok: bool) -> Self {
        if ok {
            Self::Done
        } else {
            Self::Unavailable
        }
    }
}

/// The button's state inside [`App`].
#[derive(Debug, Default)]
pub(crate) struct HwButton {
    recognizer: Recognizer,
    pub(super) map: ButtonMap,
    pub(super) map_save_pending: bool,
    pub(super) cue: Option<LedCue>,
    pub(super) pair_new: super::radio_actions::PairNew,
    pub(super) ask: PhoneAsk,
}

/// The button's part in a pending phone request (design 2026-12-17 section 3).
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct PhoneAsk {
    /// A release was seen since the request began: the next press-down is a new one.
    armed: bool,
    /// The request was answered (by the button or the modal); only once.
    pub(super) answered: bool,
}

impl App {
    #[must_use]
    pub fn button_map(&self) -> ButtonMap {
        self.button.map
    }

    /// Seeds the map from the boot load; never marks a save.
    pub fn set_button_map(&mut self, map: ButtonMap) {
        self.button.map = map;
    }

    /// A host or restore change: applies it and asks for a save.
    pub(crate) fn request_button_map(&mut self, map: ButtonMap) {
        if map != self.button.map {
            self.button.map = map;
            self.button.map_save_pending = true;
            self.mark_model_changed();
        }
    }

    /// Drains the "persist" latch -- `Some` at most once per change.
    pub fn take_button_map_to_save(&mut self) -> Option<ButtonMap> {
        core::mem::take(&mut self.button.map_save_pending).then_some(self.button.map)
    }

    /// Drains the pending LED cue (the latest wins).
    pub fn take_led_cue(&mut self) -> Option<LedCue> {
        self.button.cue.take()
    }

    #[must_use]
    pub fn led_base(&self) -> LedBase {
        if self.phone_confirm_pending().is_some() && !self.button.ask.answered {
            LedBase::PhoneAsking
        } else if self.button.pair_new.active() {
            LedBase::Pairing
        } else if self.mic_live() {
            LedBase::Voice
        } else {
            LedBase::Status
        }
    }

    /// One raw sample of the button, about every 50 ms. `now_us` is the same
    /// clock [`App::tick`] takes. `usb_mounted` gates the media-key actions.
    pub fn button_sample(&mut self, pressed: bool, usb_mounted: bool, now_us: u64) {
        self.poll_pair_new(now_us);
        if let Some(gen) = self.phone_confirm_pending() {
            self.button_phone_sample(gen, pressed);
            return;
        }
        let double_mapped = self.button.map.double != ButtonAction::None;
        let Some(gesture) = self.button.recognizer.sample(pressed, now_us, double_mapped) else {
            return;
        };
        if self.cancel_pair_new() {
            self.button.cue = Some(LedCue::Ack(gesture));
            return;
        }
        let action = self.button.map.action(gesture);
        if action == ButtonAction::None {
            return;
        }
        self.button.cue = Some(match self.run_button_action(action, usb_mounted, now_us) {
            Outcome::Value(value) => LedCue::Value(value),
            Outcome::Done => LedCue::Ack(gesture),
            Outcome::Unavailable => LedCue::Reject,
        });
    }

    /// A phone request appeared (`new` != 0) or ended (`new` == 0). A new request
    /// drops any press in flight, so a click that began before it counts for
    /// nothing (design section 3 rule 1); one that ends unanswered (timeout, the
    /// phone gave up) is a Reject on the LED.
    pub(super) fn on_phone_request_change(&mut self, old: u8, new: u8) {
        if new != 0 {
            self.button.recognizer.reset_unarmed();
            self.button.ask = PhoneAsk::default();
        } else {
            if old != 0 && !self.button.ask.answered {
                self.button.cue = Some(LedCue::Reject);
            }
            self.button.ask = PhoneAsk::default();
        }
    }

    /// While a request is pending every sample goes here and none to gestures: the
    /// first press-down after a release accepts it, on the edge (no double-press
    /// wait, no long press). The press is consumed: the recogniser is left `Spent`
    /// so its release fires nothing, and no binding runs.
    fn button_phone_sample(&mut self, gen: u8, pressed: bool) {
        if !pressed {
            self.button.ask.armed = true;
            return;
        }
        if !self.button.ask.armed || self.button.ask.answered {
            return;
        }
        self.button.ask.answered = true;
        self.commands.borrow_mut().push_back(Command::PhoneConfirm { gen, accept: true });
        self.button.recognizer.set_spent();
        // Hold, not Single: a 100 ms inversion is the pattern's own flash width.
        self.button.cue = Some(LedCue::Ack(Gesture::Long));
    }

    fn run_button_action(&mut self, action: ButtonAction, usb_mounted: bool, now_us: u64) -> Outcome {
        match action {
            ButtonAction::None => Outcome::Done,
            ButtonAction::PlayPause => self.button_media_key(MEDIA_USAGE_PLAY_PAUSE, usb_mounted),
            ButtonAction::NextTrack => self.button_media_key(MEDIA_USAGE_SCAN_NEXT, usb_mounted),
            ButtonAction::VoiceToggle => {
                let target = {
                    let model = self.model.borrow();
                    model.connected_addr.and(model.voice.toggle_target())
                };
                Outcome::done_if(target.is_some_and(|on| self.request_voice_mode(on) == VoiceRequest::Accepted))
            }
            ButtonAction::PairNew => Outcome::done_if(self.start_pair_new(now_us)),
            ButtonAction::ConnectToggle => self.button_connect_toggle(),
            ButtonAction::NextDevice => self.button_next_device(),
            ButtonAction::LdacQualityCycle => self.button_cycle_ldac_quality(),
        }
    }

    fn button_media_key(&mut self, usage: u16, usb_mounted: bool) -> Outcome {
        if usb_mounted {
            self.commands.borrow_mut().push_back(Command::HostMediaKey { usage });
        }
        Outcome::done_if(usb_mounted)
    }

    fn button_connect_toggle(&mut self) -> Outcome {
        if self.wizard_open() {
            return Outcome::Unavailable;
        }
        if self.model.borrow().connected_addr.is_some() {
            self.auto_reconnect.clear();
            disconnect(&self.commands);
            return Outcome::Done;
        }
        // Most recently used, keyless records excluded (they cannot be paged).
        let target = self.model.borrow().paired.iter().filter(|d| d.bonded).max_by_key(|d| d.mru_seq).cloned();
        self.button_connect(target)
    }

    /// The next bonded device after the current one in stored order, wrapping.
    /// Stored order, not most-recently-used: an MRU list reorders on every
    /// connect, so stepping through it would only ever swap the top two.
    fn button_next_device(&mut self) -> Outcome {
        if self.wizard_open() {
            return Outcome::Unavailable;
        }
        let target = {
            let model = self.model.borrow();
            let bonded: alloc::vec::Vec<&PairedDevice> = model.paired.iter().filter(|d| d.bonded).collect();
            if bonded.len() < 2 {
                return Outcome::Unavailable;
            }
            // "Current" is where the last choice pointed, so a press during a
            // connect, or after a failed one, moves on.
            let failed = model.last_outcome.filter(|o| o.result == ConnectOutcomeResult::Failed).map(|o| o.addr);
            let current: Option<DeviceAddr> = model
                .attempt
                .map(|a| a.addr)
                .or(failed)
                .or(model.connected_addr)
                .or_else(|| bonded.iter().max_by_key(|d| d.mru_seq).map(|d| d.addr));
            let at = bonded.iter().position(|d| Some(d.addr) == current);
            let first = at.map_or(0, |i| i + 1);
            (0..bonded.len()).map(|i| bonded[(first + i) % bonded.len()]).find(|d| Some(d.addr) != model.connected_addr).cloned()
        };
        self.button_connect(target)
    }

    fn button_connect(&mut self, target: Option<PairedDevice>) -> Outcome {
        let Some(target) = target else {
            return Outcome::Unavailable;
        };
        self.auto_reconnect.clear();
        if self.model.borrow().discovering {
            cancel_scan(&self.commands);
        }
        connect(&self.model, &self.commands, target.addr, truncate_device_name(&target.name), ConnectInitiator::Device);
        self.mark_model_changed();
        Outcome::Done
    }

    /// Adaptive -> 990 -> 660 -> 330 -> Adaptive for the connected LDAC device.
    /// The value cue is 1 for Adaptive, then 2, 3, 4.
    fn button_cycle_ldac_quality(&mut self) -> Outcome {
        let found = {
            let model = self.model.borrow();
            let ldac = model.connected_codec.as_ref().is_some_and(|c| c.word == "LDAC");
            model.paired.iter().find(|d| ldac && Some(d.addr) == model.connected_addr).map(|d| (d.addr, d.ldac_quality))
        };
        let Some((addr, current)) = found else {
            return Outcome::Unavailable;
        };
        // Stored 0 (never chosen) plays as 990, so it steps to 660.
        let next = match current {
            LDAC_QUALITY_ADAPTIVE => 1,
            0 | 1 => 2,
            2 => 3,
            _ => LDAC_QUALITY_ADAPTIVE,
        };
        set_quality(&self.commands, addr, next);
        Outcome::Value(if next == LDAC_QUALITY_ADAPTIVE { 1 } else { next + 1 })
    }
}

#[cfg(test)]
#[path = "hw_button_tests.rs"]
mod tests;
