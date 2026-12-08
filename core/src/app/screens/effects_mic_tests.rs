//! The editor's MIC BOOST row, its footer and the Home suffix
//! (`.planning/design/2026-12-08-mic-boost-fx-ux.md` sec 3, 4, 6).

use embedded_graphics::prelude::RgbColor;

use crate::app::test_support::{open_new_effect_editor, ready_presets};
use crate::app::{App, ConnectedCodec, Event, PairedDevice, VoiceCodec, VoiceState, VoiceUnavailable};
use crate::input::NavIntent;
use crate::render::chrome::{RAIL_WIDTH, TITLE_BAR_HEIGHT};
use crate::render::menu::{FIELD_PITCH, FIRST_ROW_INSET};

use super::*;

const ADDR: [u8; 6] = [7; 6];

fn voice_board(width: u32) -> App {
    let mut app = App::new(width, 240);
    app.handle_event(Event::VoiceStateChanged(VoiceState::Unavailable(VoiceUnavailable::NoHeadset)));
    app
}

fn last_saved(app: &mut App) -> Option<Preset> {
    let mut last = None;
    while let Some(command) = app.poll_command() {
        if let Command::SavePreset { blob, .. } = command {
            last = Some(Preset::from_wire(&blob));
        }
    }
    last
}

fn measure_text_width(font: &u8g2_fonts::FontRenderer, text: &str) -> i32 {
    use u8g2_fonts::types::{HorizontalAlignment, VerticalPosition};
    font.get_rendered_dimensions_aligned(text, embedded_graphics::prelude::Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None)
        .map_or(0, |bbox| i32::try_from(bbox.size.width).unwrap_or(i32::MAX))
}

/// CROSSFEED -> MIC BOOST in the hand-made editor.
fn focus_mic_boost(app: &mut App) {
    app.handle_input(vec![NavIntent::Down; 5]);
}

fn state_of(draft: Preset) -> EditorState {
    EditorState { draft, band_index: 0, bypassed: false }
}

fn labels(rows: &[FieldRow]) -> Vec<&str> {
    rows.iter().map(|r| r.label.as_str()).collect()
}

#[test]
fn the_row_sits_before_name_and_is_absent_without_voice_or_when_foreign() {
    let state = state_of(new_effect_preset("Meetings"));
    assert_eq!(labels(&editor_rows(&state, true)), ["Crossfeed", "Band", "Frequency", "Gain", "Q", "Mic boost", "Name"]);
    assert!(!labels(&editor_rows(&state, false)).contains(&"Mic boost"));

    let mut locked = new_effect_preset("Imported");
    locked.eq_locked = true;
    assert_eq!(labels(&editor_rows(&state_of(locked.clone()), true)).last(), Some(&"Mic boost"));
    assert!(!labels(&editor_rows(&state_of(locked.clone()), false)).contains(&"Mic boost"));
    locked.foreign = true;
    assert!(!labels(&editor_rows(&state_of(locked), true)).contains(&"Mic boost"));
}

#[test]
fn left_right_walk_the_ladder_saving_each_step_and_y_resets_to_off() {
    let mut app = voice_board(240);
    open_new_effect_editor(&mut app);
    let _ = last_saved(&mut app);
    focus_mic_boost(&mut app);

    app.handle_input(vec![NavIntent::Left]);
    assert_eq!(last_saved(&mut app), None, "Off is the low end");
    app.handle_input(vec![NavIntent::ShortcutY]);
    assert_eq!(last_saved(&mut app), None, "Y on Off does nothing");

    app.handle_input(vec![NavIntent::Right, NavIntent::Right]);
    assert_eq!(last_saved(&mut app).expect("a save").mic_boost, MicBoost::Db6);
    assert_eq!(app.mic_boost(), MicBoost::Db6, "the draft is live on the mic");

    app.handle_input(vec![NavIntent::Right; 6]);
    assert_eq!(app.mic_boost(), MicBoost::Db18, "clamped at the top");
    let _ = last_saved(&mut app);

    app.handle_input(vec![NavIntent::ShortcutY]);
    let saved = last_saved(&mut app).expect("the reset saves");
    assert_eq!(saved.mic_boost, MicBoost::Off);
    assert_eq!(saved.bands, new_effect_preset("x").bands, "only the boost is reset");
}

#[test]
fn a_locked_editor_edits_and_resets_the_boost_only() {
    let mut preset = new_effect_preset("Imported");
    preset.eq_locked = true;
    let mut state = state_of(preset);
    assert!(apply_step(&mut state, ROW_MIC_BOOST, Step::Next, &[]));
    assert_eq!(state.draft.mic_boost, MicBoost::Db3);
    assert_eq!(y_reset_target(&state, Some(ROW_MIC_BOOST)), Some(ResetTarget::MicBoost));
    assert_eq!(y_reset_target(&state, Some(locked_band_row_key(0))), None);
}

#[test]
fn an_editor_without_the_row_keeps_a_stored_boost() {
    let mut app = App::new(240, 240);
    ready_presets(&mut app);
    let stored = Preset { mic_boost: MicBoost::Db6, ..new_effect_preset("Meetings") };
    app.handle_event(Event::PresetLoaded { id: 1, blob: stored.to_wire().to_vec() });
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Select, NavIntent::Select]);
    assert_eq!(app.current_screen_title(), "Meetings");
    app.handle_input(vec![NavIntent::Right]);
    assert_eq!(last_saved(&mut app).expect("a crossfeed save").mic_boost, MicBoost::Db6);
}

#[test]
fn the_footer_follows_the_voice_state_and_the_one_second_peak() {
    let model = BtModel { voice: VoiceState::Off, ..BtModel::default() };
    assert_eq!(mic_footer_text(&model).0, "For the mic in voice mode (B on Home)");

    let mut app = voice_board(240);
    app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
    let at = |app: &mut App, ms: u64, peak: u8, limiting: bool| {
        app.tick(ms * 1000);
        app.handle_event(Event::MicLevelChanged { peak, limiting });
        mic_footer_text(&app.model())
    };
    assert_eq!(at(&mut app, 1000, 114, false).0, "Mic live - peaks -7 dB");
    assert_eq!(at(&mut app, 1700, 10, false).0, "Mic live - peaks -7 dB", "held");
    assert_eq!(at(&mut app, 2300, 10, false).0, "Mic live - peaks -28 dB", "released after a second");
    let (text, color) = at(&mut app, 2400, 228, true);
    assert_eq!((text.as_str(), color), ("Limiting - try less boost", palette::STATUS_WARNING));
}

#[test]
fn every_mic_footer_fits_the_narrow_content_width() {
    let content = 240 - i32::try_from(RAIL_WIDTH).unwrap();
    for text in ["For the mic in voice mode (B on Home)", "Limiting - try less boost", "Mic live - peaks -48 dB"] {
        let width = measure_text_width(&font::label(), text);
        assert!(12 + width <= content, "{text:?} is {width}px, content is {content}px");
    }
}

/// Height budget: at the 29px pitch six of the seven editor rows fit above
/// the footer, so the editor scrolls to its last.
#[test]
fn six_editor_rows_fit_above_the_footer() {
    let list = 240 - TITLE_BAR_HEIGHT - FOOTER_HEIGHT - FIRST_ROW_INSET;
    assert_eq!(list / FIELD_PITCH, 6);
}

// --- Screenshots, at zoom --------------------------------------------------

fn save_zoomed_png(app: &mut App, name: &str) {
    const ZOOM: u32 = 3;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("micboost-screenshots");
    std::fs::create_dir_all(&dir).expect("failed to create output dir");
    let framebuffer = app.render();
    let mut image = image::RgbImage::new(framebuffer.width(), framebuffer.height());
    for pixel in framebuffer.pixels() {
        let color = pixel.1;
        #[allow(clippy::cast_sign_loss)]
        image.put_pixel(
            pixel.0.x as u32,
            pixel.0.y as u32,
            image::Rgb([(color.r() << 3) | (color.r() >> 2), (color.g() << 2) | (color.g() >> 4), (color.b() << 3) | (color.b() >> 2)]),
        );
    }
    let zoomed = image::imageops::resize(&image, framebuffer.width() * ZOOM, framebuffer.height() * ZOOM, image::imageops::FilterType::Nearest);
    zoomed.save(dir.join(name)).expect("failed to write screenshot");
}

fn connected(width: u32, name: &str) -> App {
    let mut app = voice_board(width);
    ready_presets(&mut app);
    let seq = app.seed_connect_attempt_for_test(ADDR);
    app.handle_event(Event::ConnectSucceeded { addr: ADDR, degraded: false, seq });
    let _ = app.poll_command();
    app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr: ADDR, name: String::from("WH-1000XM4"), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 1, bonded: true }));
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr: ADDR, word: String::from("LDAC"), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
    let preset = Preset { mic_boost: MicBoost::Db6, ..new_effect_preset(name) };
    app.handle_event(Event::PresetLoaded { id: 1, blob: preset.to_wire().to_vec() });
    app.handle_event(Event::VoiceStateChanged(VoiceState::Off));
    app
}

fn open_first_effect(app: &mut App) {
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Select, NavIntent::Select]);
}

#[test]
fn mic_boost_screenshots_at_zoom() {
    for width in [240, 320] {
        let mut app = connected(width, "Meetings");
        open_first_effect(&mut app);
        save_zoomed_png(&mut app, &format!("{width}_01_editor_top.png"));
        focus_mic_boost(&mut app);
        save_zoomed_png(&mut app, &format!("{width}_02_editor_voice_off.png"));
        app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
        app.handle_event(Event::MicLevelChanged { peak: 114, limiting: false });
        save_zoomed_png(&mut app, &format!("{width}_03_editor_live.png"));
        app.handle_event(Event::MicLevelChanged { peak: 228, limiting: true });
        save_zoomed_png(&mut app, &format!("{width}_04_editor_limiting.png"));
        app.handle_input(vec![NavIntent::Down]);
        save_zoomed_png(&mut app, &format!("{width}_05_editor_name.png"));

        for (file, name) in [("06_home_voice", "Meetings"), ("07_home_voice_long_name", "Long session calls and more")] {
            let mut app = connected(width, name);
            app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
            app.handle_event(Event::MicLevelChanged { peak: 114, limiting: false });
            save_zoomed_png(&mut app, &format!("{width}_{file}.png"));
        }

        let mut app = connected(width, "Imported");
        let mut locked = Preset { mic_boost: MicBoost::Db18, ..new_effect_preset("Imported") };
        locked.eq_locked = true;
        locked.preamp = Preamp::Explicit(-620);
        app.handle_event(Event::PresetLoaded { id: 1, blob: locked.to_wire().to_vec() });
        open_first_effect(&mut app);
        app.handle_input(vec![NavIntent::Down; 10]);
        save_zoomed_png(&mut app, &format!("{width}_08_locked_editor.png"));
    }

    // A board without voice (Pimoroni).
    let mut app = App::new(240, 240);
    ready_presets(&mut app);
    app.handle_event(Event::PresetLoaded { id: 1, blob: new_effect_preset("Meetings").to_wire().to_vec() });
    open_first_effect(&mut app);
    save_zoomed_png(&mut app, "240_09_editor_no_voice.png");
}
