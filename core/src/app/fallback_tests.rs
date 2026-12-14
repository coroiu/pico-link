//! Home's codec fallback state (bead `pico-link-isko.22`): the amber codec
//! word with its reason, X = `why?`, and the why page's leading block.

use alloc::string::String;
use alloc::vec;
use embedded_graphics::pixelcolor::RgbColor;

use super::codec_pref::{fallback_reason, FallbackWhy, CODEC_AUTOMATIC, CODEC_LDAC, CODEC_SBC};
use super::{App, Event, PairedDevice, ConnectedCodec, VoiceState, VoiceCodec};
use crate::input::NavIntent;

const ADDR: [u8; 6] = [1, 2, 3, 4, 5, 6];
const SBC_ONLY: u8 = 1 << CODEC_SBC;
const BOTH: u8 = (1 << CODEC_SBC) | (1 << CODEC_LDAC);

fn board(width: u32, word: &str, pin: u8, codecs: u8) -> App {
    let mut app = App::new(width, 240);
    let seq = app.seed_connect_attempt_for_test(ADDR);
    app.handle_event(Event::ConnectSucceeded { addr: ADDR, degraded: false, seq });
    let _ = app.poll_command();
    app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr: ADDR, name: String::from("WH-1000XM5"), mru_seq: 1, codec_id: pin, codecs, ldac_quality: 0, preset_id: 0, bonded: true }));
    let kbps = if word == "LDAC" { 990_000 } else { 328_000 };
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr: ADDR, word: String::from(word), nominal_bitrate_bps: kbps, sample_rate_hz: 48_000 }));
    app
}

fn reason(app: &App) -> Option<FallbackWhy> {
    fallback_reason(&app.model.borrow())
}

#[test]
fn a_pinned_codec_the_headphones_do_not_offer_is_a_fallback_with_that_reason() {
    let app = board(240, "SBC", CODEC_LDAC, SBC_ONLY);
    assert_eq!(reason(&app), Some(FallbackWhy::NotOffered("LDAC")));
}

#[test]
fn an_offered_codec_that_was_not_negotiated_says_so() {
    let app = board(240, "SBC", CODEC_AUTOMATIC, BOTH);
    assert_eq!(reason(&app), Some(FallbackWhy::NotNegotiated("LDAC")));
}

#[test]
fn a_pin_is_the_wanted_codec() {
    assert_eq!(reason(&board(240, "SBC", CODEC_LDAC, SBC_ONLY)), Some(FallbackWhy::NotOffered("LDAC")));
    assert_eq!(reason(&board(240, "SBC", CODEC_SBC, BOTH)), None, "pinned SBC and on SBC is not a fallback");
}

#[test]
fn automatic_on_sbc_only_headphones_is_not_a_fallback() {
    assert_eq!(reason(&board(240, "SBC", CODEC_AUTOMATIC, SBC_ONLY)), None);
}

#[test]
fn the_wanted_codec_or_an_unknown_offered_set_is_no_fallback() {
    assert_eq!(reason(&board(240, "LDAC", CODEC_AUTOMATIC, BOTH)), None);
    assert_eq!(reason(&board(240, "SBC", CODEC_AUTOMATIC, 0)), None, "offered set unknown: never a guess");
}

#[test]
fn voice_mode_is_not_a_fallback() {
    let mut app = board(240, "SBC", CODEC_LDAC, SBC_ONLY);
    app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
    assert_eq!(reason(&app), None);
}

#[test]
fn x_opens_the_why_page_while_falling_back_with_no_faults() {
    let mut app = board(240, "SBC", CODEC_AUTOMATIC, BOTH);
    let _ = app.render();
    assert_eq!(app.navigator_depth(), 1);
    app.handle_input(vec![NavIntent::ShortcutX]);
    assert_eq!(app.navigator_depth(), 2);
    assert_eq!(app.current_screen_title(), "Why?");
}

#[test]
fn x_is_inert_without_a_fallback_or_a_fault() {
    let mut app = board(240, "LDAC", CODEC_AUTOMATIC, BOTH);
    let _ = app.render();
    app.handle_input(vec![NavIntent::ShortcutX]);
    assert_eq!(app.navigator_depth(), 1);
}

// --- Screenshots, at zoom (UPDATE_SCREENSHOTS=1) ----------------------------

fn save_zoomed_png(app: &mut App, name: &str) {
    const ZOOM: u32 = 3;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("fallback-screenshots");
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

#[test]
fn screenshots() {
    if std::env::var_os("UPDATE_SCREENSHOTS").is_none() {
        return;
    }
    for (width, tag) in [(240, "240"), (320, "320")] {
        let mut app = board(width, "SBC", CODEC_LDAC, SBC_ONLY);
        save_zoomed_png(&mut app, &format!("home-fallback-{tag}.png"));
        app.handle_input(vec![NavIntent::ShortcutX]);
        save_zoomed_png(&mut app, &format!("why-fallback-{tag}.png"));
    }
}
