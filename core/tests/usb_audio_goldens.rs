//! Goldens for the on-device USB audio entry (bead `pico-link-53wk.5`, design
//! `.planning/design/2026-12-15-usb-mode-ux.md` sec 4): the Settings row, the
//! picker, the confirm, the testing state and the revert notice, on the 240x240
//! and the custom board's 320x240 layouts. Committed at 3x under
//! `field-screenshots/usb-audio/`; `UPDATE_GOLDENS=1` rewrites them.

use std::path::Path;

use pico_link_core::input::NavIntent;
use pico_link_core::{App, ConnectedCodec, Event, LinkState, PairedDevice, StreamStatus, UsbFormat};

const ZOOM: u32 = 3;
/// `(directory, width)`.
const PANELS: [(&str, u32); 2] = [("240x240", 240), ("320x240", 320)];

fn expand(v: u16) -> [u8; 3] {
    let (r, g, b) = ((v >> 11) as u8, ((v >> 5) & 0x3F) as u8, (v & 0x1F) as u8);
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

fn shot(app: &mut App, w: u32) -> image::RgbImage {
    let rgb: Vec<u8> = app.render().as_raw_u16().iter().flat_map(|&v| expand(v)).collect();
    let image = image::RgbImage::from_raw(w, 240, rgb).expect("panel-sized buffer");
    image::imageops::resize(&image, w * ZOOM, 240 * ZOOM, image::imageops::FilterType::Nearest)
}

fn status(active: u8, committed: u8, trial: u8, last_result: u8) -> Event {
    Event::UsbClassStatus { active, committed, trial, last_result, modes_supported: 6, last_trial: 0, hires: 0 }
}

/// An image with the 96 kHz toggle (bead `pico-link-f1rf.16.8`): classes 1 and 2, the
/// toggle supported and, when `offered`, on and offered this boot. 96 kHz is no
/// longer a class.
fn status_hires(active: u8, offered: bool, last_result: u8, last_trial: u8, last_revert: bool) -> Event {
    let hires = 0x01 | if offered { 0x02 | 0x04 } else { 0 } | if last_revert { 0x10 } else { 0 };
    Event::UsbClassStatus { active, committed: active, trial: 0, last_result, modes_supported: 6, last_trial, hires }
}

/// A connected, streaming pair of headphones with LDAC seen (and 96 kHz capable when asked).
fn connected(w: u32, offered: bool, ldac_quality: u8, rate_hz: u32, word: &str, seen_96k: bool) -> App {
    let addr = [0x02, 0x00, 0x00, 0x00, 0x00, 0xFE];
    let mut app = App::new(w, 240);
    let seq = app.seed_connect_attempt_for_test(addr);
    app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq });
    app.poll_command();
    app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from("Sony WH-1000XM5"), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality, preset_id: 0, bonded: true }));
    app.handle_event(Event::LdacSeen { addr });
    if seen_96k {
        app.handle_event(Event::Ldac96kSeen { addr });
    }
    app.handle_event(status_hires(2, offered, 0, 0, false));
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr, word: String::from(word), nominal_bitrate_bps: 990_000, sample_rate_hz: rate_hz }));
    app.handle_event(Event::LinkStateChanged(LinkState::Connected));
    let usb_in = Some(UsbFormat { sample_rate_hz: if offered { 96_000 } else { 48_000 }, bits_per_sample: 16 });
    app.handle_event(Event::StreamStatusChanged(StreamStatus { usb_in, a2dp_streaming: true }));
    app
}

/// Home -> Settings, then down to the USB audio row (just above Debug).
fn open_settings_on_usb_row(app: &mut App) {
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    app.handle_input(vec![NavIntent::Down; 6]);
}

/// The scenes: name and the frame.
fn scenes(w: u32) -> Vec<(&'static str, image::RgbImage)> {
    let mut out = Vec::new();

    let mut app = App::new(w, 240);
    app.handle_event(status(2, 2, 0, 0));
    open_settings_on_usb_row(&mut app);
    out.push(("settings_row_full", shot(&mut app, w)));
    app.handle_input(vec![NavIntent::Select]);
    out.push(("picker_full", shot(&mut app, w)));
    app.handle_input(vec![NavIntent::Down, NavIntent::Select]);
    app.render();
    out.push(("confirm_compatible", shot(&mut app, w)));
    // Armed after the dwell; A queues the switch and shows "Restarting".
    let t = app.now_us();
    app.tick(t + 400_000);
    app.render();
    app.handle_input(vec![NavIntent::Select]);
    out.push(("restarting", shot(&mut app, w)));

    // After the reboot: the compatible class is on trial.
    let mut app = App::new(w, 240);
    app.handle_event(status(1, 2, 1, 0));
    open_settings_on_usb_row(&mut app);
    out.push(("settings_row_testing", shot(&mut app, w)));
    app.handle_input(vec![NavIntent::Select]);
    out.push(("picker_testing", shot(&mut app, w)));

    // Back from a failed trial of Compatible.
    let mut app = App::new(w, 240);
    app.handle_event(status(2, 2, 0, 2));
    out.push(("notice_back_to_full", shot(&mut app, w)));
    let mut app = App::new(w, 240);
    app.handle_event(status(1, 1, 0, 2));
    out.push(("notice_back_to_compatible", shot(&mut app, w)));

    // The 96 kHz setting was the change (GET_INFO bit 4): the notice names it.
    let mut app = App::new(w, 240);
    app.handle_event(status_hires(2, false, 2, 2, true));
    out.push(("notice_96k_reverted", shot(&mut app, w)));

    // The 96 kHz row: Off / On / Trying, focused (footer note) and its confirm and info page.
    let toggle = |bits: u8| Event::UsbClassStatus { active: 2, committed: 2, trial: 0, last_result: 0, modes_supported: 6, last_trial: 0, hires: bits };
    let on_row = |bits: u8| {
        let mut app = App::new(w, 240);
        app.handle_event(toggle(bits));
        open_settings_on_usb_row(&mut app);
        app.handle_input(vec![NavIntent::Select, NavIntent::Down, NavIntent::Down]);
        app
    };
    let mut app = on_row(0x01);
    out.push(("picker_96k_off", shot(&mut app, w)));
    let mut app = on_row(0x01 | 0x02 | 0x04);
    out.push(("picker_96k_on", shot(&mut app, w)));
    let mut app = on_row(0x01 | 0x08);
    out.push(("picker_96k_trying", shot(&mut app, w)));
    // Not focused: the mode row's own footer, so the third row is seen at rest.
    let mut app = App::new(w, 240);
    app.handle_event(toggle(0x01 | 0x02 | 0x04));
    open_settings_on_usb_row(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    out.push(("picker_96k_row_at_rest", shot(&mut app, w)));
    for (name, bits) in [("confirm_96k_on", 0x01_u8), ("confirm_96k_off", 0x01 | 0x02 | 0x04)] {
        let mut app = on_row(bits);
        app.handle_input(vec![NavIntent::Select]);
        app.render();
        out.push((name, shot(&mut app, w)));
    }
    let mut app = on_row(0x01);
    app.handle_input(vec![NavIntent::ShortcutY]);
    out.push(("info_96k", shot(&mut app, w)));
    let mut app = on_row(0x01);
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Up, NavIntent::Up, NavIntent::Up, NavIntent::Up]);
    out.push(("info_96k_top", shot(&mut app, w)));

    // --- Device page: Max sample rate, and Home's rate qualifier. ---
    let device_page = |mut app: App| {
        app.handle_input(vec![NavIntent::Select, NavIntent::Select]);
        app
    };
    let mut app = device_page(connected(w, false, 0, 48_000, "LDAC", true));
    out.push(("hires_device_page_max_96", shot(&mut app, w)));
    let mut app = device_page(connected(w, false, 0, 48_000, "LDAC", false));
    out.push(("hires_device_page_max_48", shot(&mut app, w)));
    let mut app = connected(w, true, 0, 96_000, "LDAC", true);
    out.push(("hires_home_96", shot(&mut app, w)));
    let mut app = connected(w, true, 4, 96_000, "LDAC", true);
    out.push(("hires_home_96_adaptive", shot(&mut app, w)));
    let mut app = connected(w, true, 0, 48_000, "LDAC", false);
    out.push(("hires_home_48", shot(&mut app, w)));
    let mut app = connected(w, true, 0, 44_100, "SBC", false);
    out.push(("hires_home_sbc_44k", shot(&mut app, w)));
    let mut app = connected(w, false, 4, 48_000, "LDAC", true);
    out.push(("standard_home_unchanged", shot(&mut app, w)));
    out
}

#[test]
fn usb_audio_screens_match_the_committed_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("field-screenshots").join("usb-audio");
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    let mut bad = Vec::new();
    for (dir, w) in PANELS {
        let shots = scenes(w);
        // Distinct frames: a blank or repeated frame would "match" itself.
        for (i, (a, ia)) in shots.iter().enumerate() {
            for (b, ib) in &shots[i + 1..] {
                assert!(ia.as_raw() != ib.as_raw(), "{dir}: {a} and {b} are the same frame");
            }
        }
        for (name, image) in shots {
            let path = root.join(dir).join(format!("{name}.png"));
            if update {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                image.save(&path).unwrap();
            }
            let fresh = std::env::temp_dir().join(format!("usb-audio-golden-{}-{dir}-{name}.png", std::process::id()));
            image.save(&fresh).unwrap();
            if std::fs::read(&path).ok() != std::fs::read(&fresh).ok() {
                bad.push(format!("{dir}/{name}"));
            }
            let _ = std::fs::remove_file(&fresh);
        }
    }
    assert!(bad.is_empty(), "usb-audio goldens differ: {bad:?}; UPDATE_GOLDENS=1 rewrites them");
}
