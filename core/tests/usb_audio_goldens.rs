//! Goldens for the on-device USB audio entry (bead `pico-link-53wk.5`, design
//! `.planning/design/2026-12-15-usb-mode-ux.md` sec 4): the Settings row, the
//! picker, the confirm, the testing state and the revert notice, on the 240x240
//! and the custom board's 320x240 layouts. Committed at 3x under
//! `field-screenshots/usb-audio/`; `UPDATE_GOLDENS=1` rewrites them.

use std::path::Path;

use pico_link_core::input::NavIntent;
use pico_link_core::{App, Event};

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
    Event::UsbClassStatus { active, committed, trial, last_result, modes_supported: 6 }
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
