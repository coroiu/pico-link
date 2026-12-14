//! The mic boost effect field: resolution, preservation through the editor,
//! foreign presets and the limiting flag
//! (`.planning/design/2026-12-08-mic-boost-fx-arch.md`).

use alloc::string::String;
use alloc::vec;

use super::test_support::{open_effects_list, open_new_effect_editor};
use super::{App, Command, Event, PairedDevice, VoiceCodec, VoiceState};
use crate::dsp::{CrossfeedLevel, MicBoost, Preset};
use crate::input::NavIntent;

const ADDR: [u8; 6] = [1, 2, 3, 4, 5, 6];

fn boosted(name: &str, boost: MicBoost) -> Preset {
    Preset { mic_boost: boost, ..Preset::new(name) }
}

fn load(app: &mut App, id: u16, preset: &Preset) {
    app.handle_event(Event::PresetLoaded { id, blob: preset.to_wire().to_vec() });
}

fn assign(app: &mut App, preset_id: u16) {
    app.model.borrow_mut().connected_addr = Some(ADDR);
    app.model.borrow_mut().paired.push(PairedDevice { addr: ADDR, name: String::from("Cans"), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id, bonded: true });
}

#[test]
fn resolution_order_is_override_editor_host_assignment_and_ignores_bypass() {
    let mut app = App::new(240, 240);
    assert_eq!(app.mic_boost(), MicBoost::Off);
    load(&mut app, 7, &boosted("Assigned", MicBoost::Db3));
    assign(&mut app, 7);
    assert_eq!(app.mic_boost(), MicBoost::Db3);

    app.host_preview = Some((7, boosted("Host", MicBoost::Db6), true));
    assert_eq!(app.mic_boost(), MicBoost::Db6, "host preview beats the assignment, bypassed or not");

    *app.editor_preview.borrow_mut() = Some((7, boosted("Editor", MicBoost::Db9), true));
    assert_eq!(app.mic_boost(), MicBoost::Db9, "editor preview beats the host preview, bypassed or not");

    app.debug_eq_begin();
    app.debug_eq_line("Preamp: -3 dB").unwrap();
    app.debug_eq_line("Filter 1: ON PK Fc 500 Hz Gain 2 dB Q 1").unwrap();
    app.debug_eq_end().unwrap();
    assert_eq!(app.mic_boost(), MicBoost::Off, "the debug override yields Off");
}

#[test]
fn x_bypass_in_the_editor_keeps_the_boost() {
    let mut app = App::new(240, 240);
    load(&mut app, 1, &boosted("Mic", MicBoost::Db12));
    open_effects_list(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    app.handle_input(vec![NavIntent::ShortcutX]);
    assert_eq!(app.mic_boost(), MicBoost::Db12);
}

/// A board with no MIC BOOST row (Pimoroni) re-saves the preset with the
/// boost intact.
#[test]
fn an_editor_save_preserves_the_boost() {
    let mut app = App::new(240, 240);
    let mut stored = boosted("Mic", MicBoost::Db6);
    stored.eq_locked = true;
    load(&mut app, 1, &stored);
    open_effects_list(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    app.handle_input(vec![NavIntent::Right]); // CROSSFEED

    let Some(Command::SavePreset { blob, .. }) = app.poll_command() else { panic!("expected a save") };
    assert_eq!(blob[0], 3);
    let saved = Preset::from_wire(&blob);
    assert_eq!((saved.crossfeed, saved.mic_boost), (CrossfeedLevel::Weak, MicBoost::Db6));
}

#[test]
fn a_foreign_preset_is_never_saved_by_the_editor() {
    let mut app = App::new(240, 240);
    let mut blob = Preset::new("Future").to_wire();
    blob[0] = 9;
    app.handle_event(Event::PresetLoaded { id: 1, blob: blob.to_vec() });
    open_effects_list(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.current_screen_title(), "Future");
    for intent in [NavIntent::Right, NavIntent::Left, NavIntent::ShortcutY, NavIntent::Down, NavIntent::Right] {
        app.handle_input(vec![intent]);
    }
    assert_eq!(app.poll_command(), None);
}

#[test]
fn a_new_effect_starts_with_the_boost_off() {
    let mut app = App::new(240, 240);
    open_new_effect_editor(&mut app);
    let Some(Command::SavePreset { blob, .. }) = app.poll_command() else { panic!("expected the creation save") };
    assert_eq!(blob[0], 2);
    assert_eq!(app.mic_boost(), MicBoost::Off);
}

#[test]
fn the_limiting_flag_follows_the_mic_level_and_clears_with_the_mic() {
    let mut app = App::new(240, 240);
    app.handle_event(Event::MicLevelChanged { peak: 200, limiting: true });
    assert!(!app.model().mic_limiting, "ignored while the mic is not live");

    app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
    app.handle_event(Event::MicLevelChanged { peak: 200, limiting: true });
    assert!(app.model().mic_limiting);
    app.handle_event(Event::VoiceStateChanged(VoiceState::Off));
    assert!(!app.model().mic_limiting);
}
