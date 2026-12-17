use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::app::events::{ConnectFailureReason, Event, StoreStatus};
use crate::app::model::{DeviceEntry, LinkState, PairedDevice};
use crate::app::test_support::open_wizard;
use crate::app::{ConnectedCodec, VoiceCodec, VoiceState, VoiceUnavailable};

const A: DeviceAddr = [1, 2, 3, 4, 5, 6];
const B: DeviceAddr = [2, 2, 2, 2, 2, 2];
const C: DeviceAddr = [3, 3, 3, 3, 3, 3];
const NEW: DeviceAddr = [9, 9, 9, 9, 9, 9];
const HEADPHONES: u32 = 0x24_04_04;
const PHONE: u32 = 0x5A_02_0C;
const MS: u64 = 1_000;

fn codec(word: &str) -> ConnectedCodec {
    ConnectedCodec { addr: A, word: String::from(word), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }
}

/// Drives the sampler at 20 Hz, like the firmware.
struct Rig {
    app: App,
    now: u64,
}

impl Rig {
    fn new() -> Self {
        let mut app = App::new(240, 240);
        app.tick(0);
        app.handle_event(Event::StoreLoaded { status: StoreStatus::FirstBoot });
        let mut rig = Self { app, now: 0 };
        rig.hold(false, 100);
        rig
    }

    fn with_paired(addrs: &[DeviceAddr]) -> Self {
        let mut rig = Self::new();
        for (i, &addr) in addrs.iter().enumerate() {
            rig.upsert(addr, u32::try_from(addrs.len() - i).unwrap());
        }
        rig
    }

    fn upsert(&mut self, addr: DeviceAddr, mru_seq: u32) {
        let ldac_quality = self.app.model().paired.iter().find(|d| d.addr == addr).map_or(0, |d| d.ldac_quality);
        self.app.handle_event(Event::PairedDeviceUpserted(PairedDevice {
            addr,
            name: String::from("H"),
            mru_seq,
            codec_id: 0,
            codecs: 0,
            ldac_quality,
            preset_id: 0,
            bonded: true,
        }));
    }

    fn hold(&mut self, pressed: bool, ms: u64) {
        let end = self.now + ms * MS;
        while self.now < end {
            self.now += 50 * MS;
            self.app.tick(self.now);
            self.app.button_sample(pressed, true, self.now);
        }
    }

    fn single(&mut self) {
        self.hold(true, 100);
        self.hold(false, 500);
    }

    fn double(&mut self) {
        self.hold(true, 100);
        self.hold(false, 100);
        self.hold(true, 100);
        self.hold(false, 100);
    }

    fn long(&mut self) {
        self.hold(true, 1100);
        self.hold(false, 100);
    }

    fn commands(&mut self) -> Vec<Command> {
        core::iter::from_fn(|| self.app.poll_command()).collect()
    }

    fn cue(&mut self) -> Option<LedCue> {
        self.app.take_led_cue()
    }

    fn map(&mut self, single: ButtonAction) {
        self.app.set_button_map(ButtonMap { single, ..ButtonMap::default() });
    }

    /// A headset-initiated link to `addr`.
    fn connected(&mut self, addr: DeviceAddr) {
        self.app.handle_event(Event::LinkStateChanged(LinkState::Connected));
        self.app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: 0 });
        self.commands();
    }

    fn discover(&mut self, addr: DeviceAddr, rssi: i8, class_of_device: u32) {
        self.app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::from("N"), rssi, class_of_device }));
    }

    fn scanning(&mut self, on: bool) {
        self.app.handle_event(Event::DiscoveryStateChanged { scanning: on });
    }

    /// Hold, and let C report the inquiry running.
    fn start_pairing(&mut self) {
        self.long();
        assert_eq!(self.commands(), vec![Command::StartScan]);
        assert_eq!(self.cue(), Some(LedCue::Ack(Gesture::Long)));
        self.scanning(true);
        assert_eq!(self.app.led_base(), LedBase::Pairing);
    }

    fn connect_seq(commands: &[Command], to: DeviceAddr) -> u16 {
        match commands {
            [Command::Connect { addr, seq, .. }] if *addr == to => *seq,
            other => panic!("expected one Connect to {to:?}, got {other:?}"),
        }
    }
}

// --- Gestures (design section 3) ---

fn gestures(double_mapped: bool, samples: &[(bool, u64)]) -> Vec<(u64, Gesture)> {
    let mut r = Recognizer::default();
    samples.iter().filter_map(|&(p, ms)| r.sample(p, ms * MS, double_mapped).map(|g| (ms, g))).collect()
}

#[test]
fn single_waits_out_the_double_gap() {
    let got = gestures(true, &[(false, 0), (true, 50), (false, 150), (false, 450), (false, 500)]);
    assert_eq!(got, vec![(500, Gesture::Single)]);
}

#[test]
fn single_fires_on_release_when_double_is_unmapped() {
    let got = gestures(false, &[(false, 0), (true, 50), (false, 150), (false, 600)]);
    assert_eq!(got, vec![(150, Gesture::Single)]);
}

#[test]
fn double_fires_at_the_second_down_and_ignores_its_length() {
    let got = gestures(true, &[(false, 0), (true, 50), (false, 150), (true, 350), (true, 2000), (false, 2050), (false, 3000)]);
    assert_eq!(got, vec![(350, Gesture::Double)]);
}

#[test]
fn long_fires_at_the_threshold_while_held_and_release_is_silent() {
    let got = gestures(true, &[(false, 0), (true, 50), (true, 1000), (true, 1050), (true, 3000), (false, 3050), (false, 4000)]);
    assert_eq!(got, vec![(1050, Gesture::Long)]);
}

#[test]
fn a_button_held_through_boot_is_ignored_until_released() {
    let got = gestures(false, &[(true, 0), (true, 5000), (false, 5050), (true, 5100), (false, 5200)]);
    assert_eq!(got, vec![(5200, Gesture::Single)]);
}

#[test]
fn a_press_after_an_unsampled_gap_is_two_presses_not_a_double() {
    let got = gestures(true, &[(false, 0), (true, 50), (false, 100), (true, 1500), (false, 1550), (false, 2000)]);
    assert_eq!(got, vec![(1500, Gesture::Single), (2000, Gesture::Single)]);
}

// --- Mapping and wire (sections 4 and 7) ---

#[test]
fn defaults_and_wire_ids() {
    assert_eq!(ButtonMap::default().to_wire(), [3, 1, 4]);
    for id in 0..=7 {
        assert_eq!(ButtonAction::try_from_wire(id).map(ButtonAction::to_wire), Some(id));
    }
    // 8 is reserved (was "Allow a phone"): it decodes as None in both decoders.
    assert_eq!(ButtonAction::try_from_wire(8), Some(ButtonAction::None));
    assert_eq!(ButtonMap::from_wire([8, 1, 4]).to_wire(), [0, 1, 4]);
    assert_eq!(ButtonMap::try_from_wire([8, 1, 4]).map(ButtonMap::to_wire), Some([0, 1, 4]));
    assert_eq!(ButtonMap::from_wire([9, 7, 255]).to_wire(), [0, 7, 0]);
    assert_eq!(ButtonMap::try_from_wire([1, 9, 1]), None);
}

#[test]
fn led_cue_wire_values() {
    assert_eq!(LedCue::Ack(Gesture::Single).to_wire(), 1);
    assert_eq!(LedCue::Ack(Gesture::Double).to_wire(), 2);
    assert_eq!(LedCue::Ack(Gesture::Long).to_wire(), 3);
    assert_eq!(LedCue::Reject.to_wire(), 4);
    assert_eq!(LedCue::Value(4).to_wire(), 0x14);
}

#[test]
fn an_unmapped_gesture_does_nothing() {
    let mut rig = Rig::new();
    rig.map(ButtonAction::None);
    rig.single();
    assert_eq!(rig.commands(), vec![]);
    assert_eq!(rig.cue(), None);
}

#[test]
fn media_keys_need_a_mounted_host() {
    let mut rig = Rig::new();
    rig.map(ButtonAction::PlayPause);
    rig.single();
    assert_eq!(rig.commands(), vec![Command::HostMediaKey { usage: MEDIA_USAGE_PLAY_PAUSE }]);
    assert_eq!(rig.cue(), Some(LedCue::Ack(Gesture::Single)));

    rig.map(ButtonAction::NextTrack);
    rig.single();
    assert_eq!(rig.commands(), vec![Command::HostMediaKey { usage: MEDIA_USAGE_SCAN_NEXT }]);

    rig.cue();
    for (pressed, ms) in [(true, 1), (false, 2), (false, 5)] {
        rig.app.button_sample(pressed, false, rig.now + ms * 200 * MS);
    }
    assert_eq!(rig.commands(), vec![]);
    assert_eq!(rig.cue(), Some(LedCue::Reject));
}

#[test]
fn voice_toggles_like_the_screen_button_and_rejects_when_it_cannot() {
    let mut rig = Rig::with_paired(&[A]);
    rig.single();
    assert_eq!(rig.cue(), Some(LedCue::Reject), "no voice on this board");

    rig.connected(A);
    rig.app.handle_event(Event::VoiceStateChanged(VoiceState::Off));
    rig.single();
    assert_eq!(rig.commands(), vec![Command::SetVoiceMode { on: true }]);
    assert_eq!(rig.cue(), Some(LedCue::Ack(Gesture::Single)));
    rig.single();
    assert_eq!(rig.commands(), vec![], "a switch is in progress");
    assert_eq!(rig.cue(), Some(LedCue::Reject));

    rig.app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
    assert_eq!(rig.app.led_base(), LedBase::Voice);
    rig.single();
    assert_eq!(rig.commands(), vec![Command::SetVoiceMode { on: false }]);

    rig.app.handle_event(Event::VoiceStateChanged(VoiceState::Unavailable(VoiceUnavailable::Headset)));
    rig.single();
    assert_eq!(rig.cue(), Some(LedCue::Reject));
}

#[test]
fn connect_toggle_connects_the_most_recent_and_disconnects_a_link() {
    let mut rig = Rig::new();
    rig.map(ButtonAction::ConnectToggle);
    rig.single();
    assert_eq!(rig.cue(), Some(LedCue::Reject), "nothing paired");

    rig.upsert(B, 1);
    rig.upsert(A, 5);
    rig.single();
    Rig::connect_seq(&rig.commands(), A);

    rig.connected(A);
    rig.single();
    assert_eq!(rig.commands(), vec![Command::Disconnect]);
}

#[test]
fn next_device_visits_every_paired_device_even_as_mru_order_changes() {
    let mut rig = Rig::with_paired(&[A]);
    rig.map(ButtonAction::NextDevice);
    rig.single();
    assert_eq!(rig.cue(), Some(LedCue::Reject), "only one");

    rig.upsert(B, 2);
    rig.upsert(C, 1);
    rig.connected(A);
    for (i, expected) in [B, C, A, B].into_iter().enumerate() {
        rig.single();
        let seq = Rig::connect_seq(&rig.commands(), expected);
        rig.app.handle_event(Event::ConnectSucceeded { addr: expected, degraded: false, seq });
        rig.commands();
        rig.upsert(expected, 10 + u32::try_from(i).unwrap());
    }
}

#[test]
fn next_device_moves_past_one_that_does_not_answer() {
    let mut rig = Rig::with_paired(&[A, B, C]);
    rig.map(ButtonAction::NextDevice);
    rig.connected(A);
    rig.single();
    let seq = Rig::connect_seq(&rig.commands(), B);
    // Break-before-make: A is gone, B never comes up.
    rig.app.handle_event(Event::LinkStateChanged(LinkState::Idle));
    rig.app.handle_event(Event::ConnectFailed { addr: B, reason: ConnectFailureReason::Timeout, seq });
    rig.single();
    Rig::connect_seq(&rig.commands(), C);
}

#[test]
fn ldac_quality_cycles_and_reports_the_new_value() {
    let mut rig = Rig::with_paired(&[A]);
    rig.map(ButtonAction::LdacQualityCycle);
    rig.single();
    assert_eq!(rig.cue(), Some(LedCue::Reject), "not connected");
    rig.connected(A);
    rig.app.handle_event(Event::CodecChanged(codec("SBC")));
    rig.single();
    assert_eq!(rig.cue(), Some(LedCue::Reject), "not LDAC");

    rig.app.handle_event(Event::CodecChanged(codec("LDAC")));
    // Never chosen plays as 990, then 660, 330, Adaptive, 990.
    for (stored, value) in [(2, 3), (3, 4), (4, 1), (1, 2)] {
        rig.single();
        assert_eq!(rig.commands(), vec![Command::SetDeviceLdacQuality { addr: A, ldac_quality: stored }]);
        assert_eq!(rig.cue(), Some(LedCue::Value(value)));
        let mut device = rig.app.model().paired[0].clone();
        device.ldac_quality = stored;
        rig.app.handle_event(Event::PairedDeviceUpserted(device));
    }
}

// --- Pair new headphones ---

#[test]
fn pair_new_connects_the_strongest_audio_device() {
    let mut rig = Rig::with_paired(&[A]);
    rig.connected(A);
    rig.start_pairing();
    rig.discover(A, -30, HEADPHONES); // the connected one
    rig.discover(B, -35, PHONE);
    rig.discover(C, -20, 0); // unknown class
    rig.discover([7; 6], 0, HEADPHONES); // no RSSI reported
    rig.discover([8; 6], -60, HEADPHONES);
    rig.discover(NEW, -50, HEADPHONES);
    rig.scanning(false);
    let seq = Rig::connect_seq(&rig.commands(), NEW);
    assert_eq!(rig.app.led_base(), LedBase::Pairing);

    rig.app.handle_event(Event::ConnectSucceeded { addr: NEW, degraded: false, seq });
    rig.hold(false, 100);
    assert_eq!(rig.app.led_base(), LedBase::Status);
    assert_eq!(rig.cue(), None);
}

#[test]
fn pair_new_below_the_floor_rejects_and_keeps_the_link() {
    let mut rig = Rig::with_paired(&[A]);
    rig.connected(A);
    rig.start_pairing();
    rig.discover(NEW, -71, HEADPHONES);
    rig.scanning(false);
    assert_eq!(rig.commands(), vec![]);
    assert_eq!(rig.cue(), Some(LedCue::Reject));
    assert_eq!(rig.app.led_base(), LedBase::Status);
}

#[test]
fn pair_new_ends_the_search_early_once_there_is_a_candidate() {
    let mut rig = Rig::with_paired(&[A]);
    rig.connected(A);
    rig.start_pairing();
    rig.discover(NEW, -50, HEADPHONES);
    rig.hold(false, 8_000);
    assert_eq!(rig.commands(), vec![], "neighbours still have time to answer");
    rig.hold(false, 2_500);
    assert_eq!(rig.commands(), vec![Command::CancelScan]);
    rig.hold(false, 1_000);
    assert_eq!(rig.commands(), vec![], "asked once");
    rig.scanning(false);
    Rig::connect_seq(&rig.commands(), NEW);
}

#[test]
fn pair_new_keeps_searching_while_there_is_no_candidate() {
    let mut rig = Rig::with_paired(&[A]);
    rig.connected(A);
    rig.start_pairing();
    rig.discover(NEW, -71, HEADPHONES);
    rig.hold(false, 28_000);
    assert_eq!(rig.commands(), vec![]);
    assert_eq!(rig.app.led_base(), LedBase::Pairing);
}

#[test]
fn the_floor_itself_is_accepted() {
    let devices = [DeviceEntry { addr: NEW, name: String::new(), rssi: -70, class_of_device: HEADPHONES }];
    assert!(crate::app::radio_actions::pick_new_headphones(&devices, None).is_some());
}

#[test]
fn pair_new_with_a_full_store_only_reconnects_a_known_device() {
    let full = [A, B, C, [4; 6], [5; 6], [6; 6], [7; 6], [8; 6]];
    let mut rig = Rig::with_paired(&full);
    rig.start_pairing();
    rig.discover(NEW, -40, HEADPHONES);
    rig.scanning(false);
    assert_eq!(rig.commands(), vec![]);
    assert_eq!(rig.cue(), Some(LedCue::Reject));

    rig.start_pairing();
    rig.discover(B, -40, HEADPHONES);
    rig.scanning(false);
    Rig::connect_seq(&rig.commands(), B);
}

#[test]
fn a_failed_pair_connect_rejects() {
    let mut rig = Rig::new();
    rig.start_pairing();
    rig.discover(NEW, -40, HEADPHONES);
    rig.scanning(false);
    let seq = Rig::connect_seq(&rig.commands(), NEW);
    rig.app.handle_event(Event::ConnectFailed { addr: NEW, reason: ConnectFailureReason::Rejected, seq });
    rig.hold(false, 100);
    assert_eq!(rig.cue(), Some(LedCue::Reject));
    assert_eq!(rig.app.led_base(), LedBase::Status);
}

#[test]
fn any_gesture_cancels_the_scan_or_the_connect() {
    let mut rig = Rig::new();
    rig.map(ButtonAction::None);
    rig.start_pairing();
    rig.single();
    assert_eq!(rig.commands(), vec![Command::CancelScan]);
    assert_eq!(rig.cue(), Some(LedCue::Ack(Gesture::Single)));
    rig.discover(NEW, -40, HEADPHONES);
    rig.scanning(false);
    assert_eq!(rig.commands(), vec![], "a cancelled scan connects nothing");

    rig.start_pairing();
    rig.discover(NEW, -40, HEADPHONES);
    rig.scanning(false);
    let seq = Rig::connect_seq(&rig.commands(), NEW);
    rig.double();
    assert_eq!(rig.commands(), vec![Command::CancelConnect { addr: NEW, seq }]);
    assert_eq!(rig.app.led_base(), LedBase::Status);
}

#[test]
fn a_stray_not_discovering_report_does_not_end_the_scan_early() {
    let mut rig = Rig::new();
    rig.long();
    rig.commands();
    rig.scanning(false);
    assert_eq!(rig.app.led_base(), LedBase::Pairing);
}

#[test]
fn a_scan_that_never_runs_times_out() {
    let mut rig = Rig::new();
    rig.long();
    rig.commands();
    rig.cue();
    rig.hold(false, 41_000);
    assert_eq!(rig.commands(), vec![Command::CancelScan]);
    assert_eq!(rig.cue(), Some(LedCue::Reject));
    assert_eq!(rig.app.led_base(), LedBase::Status);
}

#[test]
fn pair_new_is_refused_while_the_radio_or_the_screen_is_busy() {
    let mut rig = Rig::new();
    rig.scanning(true);
    rig.long();
    assert_eq!(rig.cue(), Some(LedCue::Reject));

    let mut rig = Rig::new();
    open_wizard(&mut rig.app);
    rig.commands();
    rig.long();
    assert_eq!(rig.commands(), vec![]);
    assert_eq!(rig.cue(), Some(LedCue::Reject));
}

// --- Host op, library tail, persistence (sections 7 and 8) ---

fn set_button_map_op(app: &mut App, body: &[u8]) -> (u8, u8) {
    let mut request = vec![1u8, 24, 7, 0];
    request.extend_from_slice(body);
    app.host_op(&request);
    let mut out = [0u8; crate::app::MAX_OP_STATUS_LEN];
    assert!(app.host_op_status(&mut out) > 0);
    (out[3], out[4])
}

#[test]
fn host_op_sets_the_map_once_and_rejects_unknown_ids() {
    let mut app = App::new(240, 240);
    for bad in [&[9u8, 0, 0][..], &[1, 3][..]] {
        assert_eq!(set_button_map_op(&mut app, bad).0, 2, "rejected");
        assert_eq!(app.button_map(), ButtonMap::default());
        assert!(app.take_button_map_to_save().is_none());
    }
    assert_eq!(set_button_map_op(&mut app, &[5, 6, 7]), (1, 0));
    assert_eq!(app.take_button_map_to_save().map(ButtonMap::to_wire), Some([5, 6, 7]));
    assert!(app.take_button_map_to_save().is_none());
    assert_eq!(set_button_map_op(&mut app, &[5, 6, 7]), (1, 0));
    assert!(app.take_button_map_to_save().is_none(), "unchanged");
}

#[test]
fn library_carries_the_map_as_a_tail_and_bumps_its_rev() {
    let mut app = App::new(240, 240);
    let mut buf = [0u8; 2048];
    let n = app.library_snapshot(&mut buf);
    assert_eq!(u16::from_le_bytes([buf[2], buf[3]]) as usize, n, "len covers the tail");
    // No devices: only the two global settings follow the map.
    assert_eq!(&buf[n - 5..n - 2], &[3, 1, 4]);
    let rev = u16::from_le_bytes([buf[4], buf[5]]);

    app.handle_event(Event::ButtonMapLoaded { single: 2, double: 0, hold: 7 });
    let n = app.library_snapshot(&mut buf);
    assert_eq!(&buf[n - 5..n - 2], &[2, 0, 7]);
    assert_ne!(u16::from_le_bytes([buf[4], buf[5]]), rev);
    assert!(app.take_button_map_to_save().is_none(), "a boot load never saves");
}

// --- A phone asking to pair (bead pico-link-l838.22.3, design 2026-12-17 section 3) ---

impl Rig {
    fn phone_request(&mut self, gen: u8) {
        self.app.handle_event(Event::PhonesChanged { window_open: false, confirm_gen: gen, phones: Vec::new() });
    }
}

#[test]
fn a_press_while_a_phone_asks_accepts_on_the_edge_and_fires_no_binding() {
    let mut rig = Rig::new();
    rig.map(ButtonAction::VoiceToggle);
    rig.phone_request(3);
    assert_eq!(rig.app.led_base(), LedBase::PhoneAsking);
    rig.hold(false, 100); // armed by a release
    rig.hold(true, 50); // the press-down edge
    assert_eq!(rig.commands(), vec![Command::PhoneConfirm { gen: 3, accept: true }]);
    assert_eq!(rig.cue(), Some(LedCue::Ack(Gesture::Long)), "300 ms Hold, not the pattern's own flash width");
    assert_ne!(rig.app.led_base(), LedBase::PhoneAsking, "answered: the light stops asking");
    rig.hold(true, 1500); // still held: no long press, no second answer
    rig.hold(false, 100);
    rig.hold(true, 100); // a second click while C has not cleared it yet
    assert!(rig.commands().is_empty());
    rig.phone_request(0);
    rig.hold(false, 500);
    assert!(rig.commands().is_empty(), "the consumed press fires no binding when it ends");
    assert_eq!(rig.cue(), None, "answered requests end with no Reject");
}

#[test]
fn a_press_already_down_when_the_request_appears_does_not_count() {
    let mut rig = Rig::new();
    rig.hold(true, 100);
    rig.phone_request(1);
    rig.hold(true, 300);
    assert!(rig.commands().is_empty(), "held through the request start: dropped");
    rig.hold(false, 100);
    rig.hold(true, 100);
    assert_eq!(rig.commands(), vec![Command::PhoneConfirm { gen: 1, accept: true }]);
}

#[test]
fn the_first_click_of_a_double_press_waiting_in_the_gap_is_dropped_by_a_new_request() {
    let mut rig = Rig::new();
    rig.hold(true, 100);
    rig.hold(false, 100); // Gap: the single is still waiting for a second click
    rig.phone_request(2);
    rig.hold(false, 600);
    // Without the reset the single (Play/pause) would fire once the gap expired.
    assert!(rig.commands().is_empty());
    rig.phone_request(0);
    rig.hold(false, 500);
    assert!(rig.commands().is_empty(), "and it does not fire after the request either");
}

#[test]
fn a_request_for_a_newer_generation_is_answered_with_that_generation() {
    let mut rig = Rig::new();
    rig.phone_request(7);
    rig.phone_request(8);
    rig.hold(false, 100);
    rig.hold(true, 100);
    assert_eq!(rig.commands(), vec![Command::PhoneConfirm { gen: 8, accept: true }]);
}

#[test]
fn an_unanswered_request_ends_with_a_reject_and_the_next_press_runs_its_binding() {
    let mut rig = Rig::new();
    rig.phone_request(4);
    rig.hold(false, 300);
    rig.phone_request(0); // timed out in C
    assert_eq!(rig.cue(), Some(LedCue::Reject));
    assert_eq!(rig.app.led_base(), LedBase::Status);
    rig.map(ButtonAction::PlayPause);
    rig.hold(false, 100); // the recogniser re-arms on a release
    rig.single();
    assert_eq!(rig.commands(), vec![Command::HostMediaKey { usage: MEDIA_USAGE_PLAY_PAUSE }]);
}

#[test]
fn outside_a_request_the_button_is_unchanged_and_the_phone_ask_outranks_pairing() {
    let mut rig = Rig::with_paired(&[A]);
    rig.start_pairing();
    rig.phone_request(5);
    assert_eq!(rig.app.led_base(), LedBase::PhoneAsking);
    rig.phone_request(0);
    assert_eq!(rig.app.led_base(), LedBase::Pairing);
}

#[test]
fn the_modal_answer_is_sent_once_for_the_pending_generation() {
    let mut rig = Rig::new();
    assert!(!rig.app.answer_phone_request(true), "nothing pending");
    rig.phone_request(9);
    assert_eq!(rig.app.phone_confirm_pending(), Some(9));
    assert!(rig.app.answer_phone_request(false));
    assert!(!rig.app.answer_phone_request(true), "one answer per request");
    assert_eq!(rig.commands(), vec![Command::PhoneConfirm { gen: 9, accept: false }]);
    rig.phone_request(10);
    assert!(rig.app.answer_phone_request(true), "a new request can be answered again");
}

#[test]
fn the_library_tail_marks_a_pending_request_in_window_state_bit_1() {
    use crate::app::PhonesState;
    let mut bytes = alloc::vec![0u8; crate::app::library::OFF_LEN + 2];
    crate::app::phones::append_phones_tail(&mut bytes, &PhonesState::from_wire(true, &[]).with_confirm_gen(2));
    assert_eq!(bytes[crate::app::library::OFF_LEN + 2], 0b11, "window open and pending");
    let mut bytes = alloc::vec![0u8; crate::app::library::OFF_LEN + 2];
    crate::app::phones::append_phones_tail(&mut bytes, &PhonesState::from_wire(false, &[]));
    assert_eq!(bytes[crate::app::library::OFF_LEN + 2], 0);
}
