//! A stand-in for the firmware's HD voice side, so the whole UX can be driven
//! with no hardware (`--voice <state>`): a connected headset, the requested
//! starting state, and answers to `Command::SetVoiceMode` after a short delay.

use std::time::Duration;

use pico_link_core::app::{
    Command, ConnectedCodec, StreamStatus, UsbFormat, Event, LinkState, PairedDevice, VoiceCodec, VoiceFailure, VoiceState, VoiceUnavailable,
};
use pico_link_core::platform::Instant;
use pico_link_core::App;

const ADDR: [u8; 6] = [0x94, 0xDB, 0x56, 0x00, 0x00, 0x01];
const SWITCH_TIME: Duration = Duration::from_millis(1200);

/// What `--voice` accepts.
pub const FAKE_VOICE_STATES: &str = "off|starting|on|cvsd|stopping|failed|dropped|unsupported|fails";

pub struct FakeVoice {
    state: VoiceState,
    codec: VoiceCodec,
    /// `fails`: every attempt to start ends in `Failed`.
    refuse: bool,
    pending: Option<(Instant, VoiceState)>,
    ticks: u32,
}

impl FakeVoice {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let codec = if name == "cvsd" { VoiceCodec::Cvsd } else { VoiceCodec::Msbc };
        let state = match name {
            "off" | "fails" => VoiceState::Off,
            "starting" => VoiceState::Starting,
            "on" | "cvsd" => VoiceState::On(codec),
            "stopping" => VoiceState::Stopping,
            "failed" => VoiceState::Failed(VoiceFailure::DidNotStart),
            "dropped" => VoiceState::Failed(VoiceFailure::LinkDropped),
            "unsupported" => VoiceState::Unavailable(VoiceUnavailable::Headset),
            _ => return None,
        };
        Some(Self { state, codec, refuse: name == "fails", pending: None, ticks: 0 })
    }

    /// Connects the fake headset and reports the starting state.
    pub fn seed(&self, app: &mut App) {
        app.handle_event(Event::PairedDeviceUpserted(PairedDevice {
            addr: ADDR,
            name: String::from("WH-1000XM4"),
            mru_seq: 1,
            codec_id: 0,
            codecs: 0,
            ldac_quality: 0,
            preset_id: 0,
            bonded: true,
        }));
        app.handle_event(Event::RemoteLinkUp { addr: ADDR });
        app.handle_event(Event::ConnectSucceeded { addr: ADDR, degraded: false, seq: 0 });
        app.handle_event(Event::LinkStateChanged(LinkState::Connected));
        app.handle_event(Event::CodecChanged(ConnectedCodec { addr: ADDR, word: String::from("LDAC"), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
        let usb_in = Some(UsbFormat { sample_rate_hz: 48_000, bits_per_sample: 16 });
        app.handle_event(Event::StreamStatusChanged(StreamStatus { usb_in, a2dp_streaming: true }));
        app.handle_event(Event::VoiceStateChanged(self.state));
    }

    /// Call once per frame: answers commands and feeds the meters.
    pub fn step(&mut self, app: &mut App, now: Instant) {
        while let Some(command) = app.poll_command() {
            if let Command::SetVoiceMode { on } = command {
                let (interim, result) = match (on, self.refuse) {
                    (true, false) => (VoiceState::Starting, VoiceState::On(self.codec)),
                    (true, true) => (VoiceState::Starting, VoiceState::Failed(VoiceFailure::DidNotStart)),
                    (false, _) => (VoiceState::Stopping, VoiceState::Off),
                };
                self.state = interim;
                app.handle_event(Event::VoiceStateChanged(interim));
                self.pending = Some((now + SWITCH_TIME, result));
            }
        }
        if let Some((due, state)) = self.pending {
            if now >= due {
                self.pending = None;
                self.state = state;
                app.handle_event(Event::VoiceStateChanged(state));
            }
        }
        // A gentle wobble so the meters visibly move.
        self.ticks = self.ticks.wrapping_add(1);
        let wobble = u8::try_from(self.ticks % 12).unwrap_or(0) * 8;
        app.handle_event(Event::LevelsChanged { peak_l: 90 + wobble, peak_r: 70 + wobble, rms_l: 40, rms_r: 40 });
        app.handle_event(Event::MicLevelChanged { peak: 20 + wobble, limiting: false });
    }
}
