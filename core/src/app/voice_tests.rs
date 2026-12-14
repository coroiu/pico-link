use embedded_graphics::pixelcolor::raw::RawU16;
use crate::render::text::blend565;
use crate::render::theme::ink;
use alloc::string::String;
use alloc::vec;

use super::*;
use crate::input::NavIntent;
use crate::platform::Instant;
use crate::run::IdlePolicy;
use core::time::Duration;

const ADDR: [u8; 6] = [7; 6];

fn connected(width: u32) -> App {
    let mut app = App::new(width, 240);
    app.handle_event(Event::PairedDeviceUpserted(PairedDevice {
        addr: ADDR,
        name: String::from("Cans"),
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
    app.tick(10_000_000);
    while app.poll_command().is_some() {}
    assert_eq!(app.model().connected_addr, Some(ADDR), "fixture must be connected");
    app
}

fn report(app: &mut App, state: VoiceState) {
    app.handle_event(Event::VoiceStateChanged(state));
}

fn press_b(app: &mut App) {
    app.handle_input(vec![NavIntent::Back]);
}

#[test]
fn nothing_is_offered_until_the_firmware_reports_voice() {
    let mut app = connected(320);
    assert_eq!(app.model().voice, VoiceState::Unavailable(VoiceUnavailable::Board));
    press_b(&mut app);
    assert_eq!(app.poll_command(), None);
    assert!(!app.mic_live());
}

#[test]
fn b_enters_and_leaves_voice_and_is_ignored_while_switching() {
    let mut app = connected(320);
    report(&mut app, VoiceState::Off);
    press_b(&mut app);
    assert_eq!(app.poll_command(), Some(Command::SetVoiceMode { on: true }));
    assert_eq!(app.model().voice, VoiceState::Starting);
    press_b(&mut app);
    assert_eq!(app.poll_command(), None, "ignored while starting");

    report(&mut app, VoiceState::On(VoiceCodec::Msbc));
    press_b(&mut app);
    assert_eq!(app.poll_command(), Some(Command::SetVoiceMode { on: false }));
    assert_eq!(app.model().voice, VoiceState::Stopping);
    assert!(app.mic_live(), "the chip stays until the link is down");
    press_b(&mut app);
    assert_eq!(app.poll_command(), None, "ignored while stopping");
}

#[test]
fn b_on_the_menu_face_is_still_back() {
    let mut app = connected(320);
    report(&mut app, VoiceState::Off);
    app.handle_input(vec![NavIntent::ShortcutY]);
    press_b(&mut app);
    assert_eq!(app.poll_command(), None);
}

#[test]
fn a_back_that_lands_on_the_status_face_arms_the_guard() {
    let mut app = connected(320);
    report(&mut app, VoiceState::Off);
    app.handle_input(vec![NavIntent::ShortcutY]); // menu face
    press_b(&mut app); // lands on status at t = 10 s

    app.tick(10_700_000);
    press_b(&mut app);
    assert_eq!(app.poll_command(), None, "inside the window");
    app.tick(11_400_000);
    press_b(&mut app);
    assert_eq!(app.poll_command(), None, "a swallowed press re-arms it");
    app.tick(12_200_000);
    press_b(&mut app);
    assert_eq!(app.poll_command(), Some(Command::SetVoiceMode { on: true }));
}

#[test]
fn popping_a_pushed_screen_back_to_the_status_face_arms_the_guard() {
    let mut app = connected(320);
    report(&mut app, VoiceState::Off);
    app.handle_input(vec![NavIntent::Select]); // Devices from status
    press_b(&mut app);
    assert!(app.is_at_home_root());
    app.tick(10_100_000);
    press_b(&mut app);
    assert_eq!(app.poll_command(), None);
}

#[test]
fn a_disconnect_turns_voice_off_and_never_resumes_it() {
    let mut app = connected(320);
    report(&mut app, VoiceState::On(VoiceCodec::Msbc));
    app.handle_event(Event::LinkStateChanged(LinkState::Idle));
    assert_eq!(app.model().voice, VoiceState::Unavailable(VoiceUnavailable::NoHeadset));
    assert!(!app.mic_live());
}

#[test]
fn failures_raise_their_own_fault_rows_once_each() {
    let mut app = connected(320);
    report(&mut app, VoiceState::Failed(VoiceFailure::DidNotStart));
    report(&mut app, VoiceState::Failed(VoiceFailure::DidNotStart));
    assert_eq!(app.model().fault_log.entry(FaultKey::MicStartFailed).map(|e| e.count), Some(1));
    report(&mut app, VoiceState::Failed(VoiceFailure::LinkDropped));
    assert!(app.model().fault_log.entry(FaultKey::MicLinkDropped).is_some());
    // Retrying is allowed.
    press_b(&mut app);
    assert_eq!(app.poll_command(), Some(Command::SetVoiceMode { on: true }));
}

fn title_has_red(app: &mut App) -> bool {
    let frame = app.render();
    let width = i32::try_from(frame.width()).expect("small");
    let red = embedded_graphics::pixelcolor::Rgb565::from(RawU16::new(blend565(0, ink::ERR, 255)));
    (0..24).any(|y| (0..width).any(|x| frame.pixel(embedded_graphics::prelude::Point::new(x, y)) == red))
}

#[test]
fn the_mic_chip_is_on_every_screen_only_while_the_mic_is_live() {
    for width in [240, 320] {
        let mut app = connected(width);
        report(&mut app, VoiceState::Starting);
        assert!(!title_has_red(&mut app), "no chip while starting");
        report(&mut app, VoiceState::On(VoiceCodec::Msbc));
        assert!(title_has_red(&mut app), "home, {width}");
        app.handle_input(vec![NavIntent::ShortcutY]);
        assert!(title_has_red(&mut app), "device page, {width}");
        report(&mut app, VoiceState::Off);
        assert!(!title_has_red(&mut app), "chip goes away, {width}");
    }
}

#[test]
fn a_live_mic_keeps_the_display_on_and_restarts_the_idle_clock_after() {
    let minute = Duration::from_secs(60);
    let mut policy = IdlePolicy::new(Some(minute), None);
    let at = |s: u64| Instant::from_micros(s * 1_000_000);
    policy.tick(at(0), false, true, true, false);
    policy.set_mic_live(true);
    policy.tick(at(600), false, true, true, false);
    assert_eq!(policy.display_power(), crate::platform::DisplayPower::On);
    policy.set_mic_live(false);
    policy.tick(at(630), false, true, true, false);
    assert_eq!(policy.display_power(), crate::platform::DisplayPower::On);
    policy.tick(at(661), false, true, true, false);
    assert_eq!(policy.display_power(), crate::platform::DisplayPower::Off);
}

/// `HOST_OP` 22; returns the status's `(state, error)`.
fn host_voice(app: &mut App, on: u8) -> (u8, u8) {
    app.host_op(&[1, 22, 9, 0, on]);
    let mut buf = [0u8; MAX_OP_STATUS_LEN];
    let len = app.host_op_status(&mut buf);
    assert!(len >= 5);
    (buf[3], buf[4])
}

const DONE: (u8, u8) = (1, 0);
const REJECTED_INVALID: (u8, u8) = (2, 1);
const REJECTED_BUSY: (u8, u8) = (2, 20);
const REJECTED_NOT_CONNECTED: (u8, u8) = (2, 22);

#[test]
fn the_web_switch_sets_a_state_and_never_toggles() {
    let mut app = connected(320);
    report(&mut app, VoiceState::Off);
    assert_eq!(host_voice(&mut app, 0), DONE);
    assert_eq!(app.poll_command(), None, "already off");
    assert_eq!(host_voice(&mut app, 1), DONE);
    assert_eq!(app.poll_command(), Some(Command::SetVoiceMode { on: true }));
    assert_eq!(app.model().voice, VoiceState::Starting);
    assert_eq!(host_voice(&mut app, 1), DONE);
    assert_eq!(host_voice(&mut app, 0), REJECTED_BUSY);
    assert_eq!(app.poll_command(), None, "nothing queued twice or against a switch");

    report(&mut app, VoiceState::On(VoiceCodec::Msbc));
    assert_eq!(host_voice(&mut app, 1), DONE);
    assert_eq!(app.poll_command(), None, "already on");
    assert_eq!(host_voice(&mut app, 0), DONE);
    assert_eq!(app.poll_command(), Some(Command::SetVoiceMode { on: false }));
    assert_eq!(host_voice(&mut app, 1), REJECTED_BUSY);
    assert_eq!(host_voice(&mut app, 2), REJECTED_INVALID);
    assert_eq!(app.poll_command(), None);
}

#[test]
fn the_web_cannot_open_the_mic_without_a_headset_that_offers_voice() {
    let mut app = connected(320);
    assert_eq!(host_voice(&mut app, 1), REJECTED_NOT_CONNECTED, "board without voice");
    report(&mut app, VoiceState::Off);
    app.handle_event(Event::LinkStateChanged(LinkState::Idle));
    while app.poll_command().is_some() {}
    assert_eq!(host_voice(&mut app, 1), REJECTED_NOT_CONNECTED, "headset gone");
    assert_eq!(app.poll_command(), None);
    assert!(!app.mic_live());
}
