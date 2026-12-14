//! HD voice: the headset microphone over HFP (bead `pico-link-1q4u.9`,
//! designs `.planning/design/2026-12-07-hd-voice.md` and `-ux.md`).
//!
//! The firmware owns the truth: it reports [`VoiceState`] through
//! [`Event::VoiceStateChanged`] and acts on [`Command::SetVoiceMode`]. The
//! default is "this board has no voice", so a firmware that never reports
//! (Pimoroni) shows nothing at all. The one thing `core` decides itself is the
//! optimistic `Starting`/`Stopping` step on a button press, so a second press
//! cannot queue a second command.

use alloc::collections::VecDeque;
use core::cell::RefCell;
use core::time::Duration;

use crate::platform::Instant;

use super::{decay_peak, App, BtModel, Command, FaultKey, ModelHandle};

/// A B press this soon after a Back that landed on Home's status face is
/// swallowed, so mashing "back" never opens the microphone (UX section 4).
pub const VOICE_BACK_GUARD: Duration = Duration::from_millis(800);

/// The negotiated voice codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceCodec {
    Msbc,
    Cvsd,
}

impl VoiceCodec {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            VoiceCodec::Msbc => "mSBC",
            VoiceCodec::Cvsd => "CVSD",
        }
    }

    #[must_use]
    pub const fn quality_line(self) -> &'static str {
        match self {
            VoiceCodec::Msbc => "Voice 16 kHz",
            VoiceCodec::Cvsd => "Voice 8 kHz",
        }
    }
}

/// Why voice mode is not offered at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceUnavailable {
    /// This board has no voice path. The default.
    Board,
    /// The Bluetooth controller firmware has no SCO.
    ControllerNoSco,
    /// The connected headset has no usable HFP.
    Headset,
    /// No headset, or its HFP link is not up yet.
    NoHeadset,
}

/// Why voice mode ended on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceFailure {
    DidNotStart,
    LinkDropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceState {
    Unavailable(VoiceUnavailable),
    Off,
    Starting,
    On(VoiceCodec),
    Stopping,
    /// Off again after a failure; retrying is allowed.
    Failed(VoiceFailure),
}

impl Default for VoiceState {
    fn default() -> Self {
        VoiceState::Unavailable(VoiceUnavailable::Board)
    }
}

impl VoiceState {
    /// The microphone could be hearing the user. Stays true while stopping.
    #[must_use]
    pub const fn mic_live(self) -> bool {
        matches!(self, VoiceState::On(_) | VoiceState::Stopping)
    }

    /// This board has a voice path at all (the firmware has said something
    /// other than "no voice on this board").
    #[must_use]
    pub const fn board_has_voice(self) -> bool {
        !matches!(self, VoiceState::Unavailable(VoiceUnavailable::Board))
    }

    /// What a press of B would ask for; `None` while B is not offered.
    #[must_use]
    pub const fn toggle_target(self) -> Option<bool> {
        match self {
            VoiceState::Off | VoiceState::Failed(_) => Some(true),
            VoiceState::On(_) => Some(false),
            VoiceState::Unavailable(_) | VoiceState::Starting | VoiceState::Stopping => None,
        }
    }
}

impl VoiceState {
    /// `(state, detail)` as the telemetry page carries them: the same values
    /// as the C voice event payload. State `0` is "not offered".
    pub(crate) const fn wire(self) -> (u8, u8) {
        match self {
            VoiceState::Unavailable(VoiceUnavailable::Board) => (0, 0),
            VoiceState::Unavailable(VoiceUnavailable::ControllerNoSco) => (0, 1),
            VoiceState::Unavailable(VoiceUnavailable::Headset) => (0, 2),
            VoiceState::Unavailable(VoiceUnavailable::NoHeadset) => (0, 3),
            VoiceState::Off => (1, 0),
            VoiceState::Starting => (2, 0),
            VoiceState::On(VoiceCodec::Msbc) => (3, 0),
            VoiceState::On(VoiceCodec::Cvsd) => (3, 1),
            VoiceState::Stopping => (4, 0),
            VoiceState::Failed(VoiceFailure::DidNotStart) => (5, 0),
            VoiceState::Failed(VoiceFailure::LinkDropped) => (5, 1),
        }
    }
}

/// The headset microphone level, 0..=255 linear peak, with the same release
/// ballistic anchor the OUT meter uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicLevelSample {
    pub received_at: Instant,
    pub(crate) attack_peak: u8,
    pub(crate) attack_peak_at: Instant,
    /// The loudest sample in the current and previous half-second windows.
    window_peak: u8,
    previous_peak: u8,
    window_start: Instant,
}

const MIC_PEAK_WINDOW: Duration = Duration::from_millis(500);

impl MicLevelSample {
    /// The peak over the last half to whole second.
    #[must_use]
    pub fn recent_peak(self) -> u8 {
        self.window_peak.max(self.previous_peak)
    }

    /// `(window_peak, previous_peak, window_start)` after one more reading.
    fn next_window(last: Option<Self>, peak: u8, now: Instant) -> (u8, u8, Instant) {
        let Some(last) = last else { return (peak, 0, now) };
        let age = now.saturating_duration_since(last.window_start);
        if age < MIC_PEAK_WINDOW {
            (last.window_peak.max(peak), last.previous_peak, last.window_start)
        } else {
            (peak, if age < MIC_PEAK_WINDOW * 2 { last.window_peak } else { 0 }, now)
        }
    }
}

/// B on Home's status face. Applies the back-mash guard, then moves to
/// `Starting`/`Stopping` and queues the command. A swallowed press re-arms the
/// guard, so a run of mashed presses never gets through.
pub(crate) fn press_voice_button(model: &ModelHandle, commands: &RefCell<VecDeque<Command>>, now: Instant) {
    let mut model = model.borrow_mut();
    if model.connected_addr.is_none() {
        return;
    }
    let Some(on) = model.voice.toggle_target() else { return };
    if model.back_to_status_at.is_some_and(|at| now.saturating_duration_since(at) < VOICE_BACK_GUARD) {
        model.back_to_status_at = Some(now);
        return;
    }
    model.voice = if on { VoiceState::Starting } else { VoiceState::Stopping };
    commands.borrow_mut().push_back(Command::SetVoiceMode { on });
}

/// What a link drop leaves behind: board and controller facts survive, every
/// per-headset state is gone (voice never resumes on its own).
pub(in crate::app) fn clear_voice_on_link_down(model: &mut BtModel) {
    if !matches!(model.voice, VoiceState::Unavailable(VoiceUnavailable::Board | VoiceUnavailable::ControllerNoSco)) {
        model.voice = VoiceState::Unavailable(VoiceUnavailable::NoHeadset);
    }
    model.mic_level = None;
    model.mic_limiting = false;
}

/// What a host's explicit "voice on/off" request came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VoiceRequest {
    /// Queued, or already what was asked for.
    Accepted,
    /// A switch is in progress; nothing was queued.
    Busy,
    /// No connected headset that offers voice.
    Unavailable,
}

impl App {
    /// The web companion's switch. Sets an explicit state, never toggles, so
    /// a stale or repeated request cannot open the microphone by accident.
    /// Nothing here is stored: voice stays off after any disconnect.
    pub(crate) fn request_voice_mode(&mut self, on: bool) -> VoiceRequest {
        {
            let mut model = self.model.borrow_mut();
            let connected = model.connected_addr.is_some();
            match (model.voice, on) {
                (VoiceState::On(_) | VoiceState::Starting, true) if connected => return VoiceRequest::Accepted,
                (VoiceState::Off | VoiceState::Failed(_) | VoiceState::Unavailable(_) | VoiceState::Stopping, false) => {
                    return VoiceRequest::Accepted;
                }
                (VoiceState::Unavailable(_), true) => return VoiceRequest::Unavailable,
                (VoiceState::Starting, false) | (VoiceState::Stopping, true) => return VoiceRequest::Busy,
                _ if !connected => return VoiceRequest::Unavailable,
                _ => {}
            }
            model.voice = if on { VoiceState::Starting } else { VoiceState::Stopping };
        }
        self.commands.borrow_mut().push_back(Command::SetVoiceMode { on });
        self.mark_model_changed();
        VoiceRequest::Accepted
    }

    /// The microphone could be hearing the user: draws the MIC chip and keeps
    /// the display from blanking.
    #[must_use]
    pub fn mic_live(&self) -> bool {
        self.model.borrow().voice.mic_live()
    }

    pub(in crate::app) fn on_voice_state_changed(&mut self, state: VoiceState) {
        let now = Instant::from_micros(self.now_us);
        {
            let mut model = self.model.borrow_mut();
            if model.voice == state {
                return;
            }
            model.voice = state;
            if !state.mic_live() {
                model.mic_level = None;
                model.mic_limiting = false;
            }
            if let VoiceState::Failed(failure) = state {
                let key = match failure {
                    VoiceFailure::DidNotStart => FaultKey::MicStartFailed,
                    VoiceFailure::LinkDropped => FaultKey::MicLinkDropped,
                };
                let count = model.fault_log.entry(key).map_or(0, |e| e.count).saturating_add(1);
                model.fault_log.record(key, now, None, count);
            }
        }
        self.mark_model_changed();
    }

    /// Ignored unless the mic is live.
    pub(in crate::app) fn on_mic_level_changed(&mut self, peak: u8, limiting: bool) {
        let now = Instant::from_micros(self.now_us);
        {
            let mut model = self.model.borrow_mut();
            if !model.voice.mic_live() {
                return;
            }
            let (anchor, anchor_at) = model.mic_level.map_or((0, now), |s| (s.attack_peak, s.attack_peak_at));
            let (attack_peak, attack_peak_at) =
                if peak >= decay_peak(anchor, now.saturating_duration_since(anchor_at)) { (peak, now) } else { (anchor, anchor_at) };
            let (window_peak, previous_peak, window_start) = MicLevelSample::next_window(model.mic_level, peak, now);
            model.mic_level = Some(MicLevelSample { received_at: now, attack_peak, attack_peak_at, window_peak, previous_peak, window_start });
            model.mic_limiting = limiting;
        }
        self.mark_model_changed();
    }
}
