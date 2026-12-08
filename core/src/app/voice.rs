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

/// The headset microphone level, 0..=255 linear peak, with the same release
/// ballistic anchor the OUT meter uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicLevelSample {
    pub received_at: Instant,
    pub(crate) attack_peak: u8,
    pub(crate) attack_peak_at: Instant,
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

impl App {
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
            model.mic_level = Some(MicLevelSample { received_at: now, attack_peak, attack_peak_at });
            model.mic_limiting = limiting;
        }
        self.mark_model_changed();
    }
}
