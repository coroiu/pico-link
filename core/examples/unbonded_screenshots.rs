//! Verification fixture for pico-link-vu67.3 (keyless / "Needs pairing"
//! devices): zoomed PNGs of every state the UX spec
//! (`.planning/design/2026-12-06-unbonded-devices-ux.md`) calls out, on both
//! the 240x240 and the 320x240 face. Not a test:
//!
//! ```sh
//! cargo run --example unbonded_screenshots -p pico-link-core -- <out-dir>
//! ```

use std::env;
use std::path::{Path, PathBuf};

use embedded_graphics::prelude::RgbColor;
use pico_link_core::input::NavIntent;
use pico_link_core::{App, ConnectFailureReason, Event, LinkState, PairedDevice};

const ZOOM: u32 = 3;
const KEYLESS: [u8; 6] = [2, 2, 2, 2, 2, 2];

fn save(app: &mut App, out_dir: &Path, face: &str, name: &str) {
    let fb = app.render();
    let mut image = image::RgbImage::new(fb.width(), fb.height());
    for p in fb.pixels() {
        let c = p.1;
        #[allow(clippy::cast_sign_loss)]
        image.put_pixel(
            p.0.x as u32,
            p.0.y as u32,
            image::Rgb([(c.r() << 3) | (c.r() >> 2), (c.g() << 2) | (c.g() >> 4), (c.b() << 3) | (c.b() >> 2)]),
        );
    }
    let z = image::imageops::resize(&image, fb.width() * ZOOM, fb.height() * ZOOM, image::imageops::FilterType::Nearest);
    let path = out_dir.join(format!("{face}_{name}.png"));
    z.save(&path).unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
    println!("wrote {}", path.display());
}

fn dev(addr: [u8; 6], name: &str, mru_seq: u32, bonded: bool) -> Event {
    Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from(name), mru_seq, ldac_quality: 3, preset_id: 5, bonded })
}

fn open_devices(app: &mut App) {
    app.handle_input(vec![NavIntent::Select]);
    app.handle_input(vec![NavIntent::Select]);
}

/// Connected row first, then Pixel Buds (bonded), then the keyless pair.
fn mixed(width: u32) -> App {
    let mut app = App::new(width, 240);
    let connected = [1; 6];
    app.handle_event(dev(connected, "Connected Cans", 1, true));
    app.handle_event(dev([3; 6], "Pixel Buds", 3, true));
    app.handle_event(dev(KEYLESS, "Sony WH-1000XM5", 2, false));
    app.handle_event(dev([4; 6], "Desk Cans Pro Max Edition", 0, false));
    app.handle_event(Event::LinkStateChanged(LinkState::Connected));
    let seq = app.seed_connect_attempt_for_test(connected);
    app.handle_event(Event::ConnectSucceeded { addr: connected, degraded: false, seq });
    app.poll_command();
    app.handle_event(dev(connected, "Connected Cans", 4, true));
    app
}

fn run(width: u32, out: &Path) {
    let face = format!("{width}x240");

    // Devices list, cursor on the connected row, then on a keyless row (rail A = pair).
    let mut app = mixed(width);
    open_devices(&mut app);
    save(&mut app, out, &face, "01a_devices_mixed_cursor_connected");
    app.handle_input(vec![NavIntent::Down, NavIntent::Down]);
    save(&mut app, out, &face, "01b_devices_mixed_cursor_keyless");

    // Re-pair prompt.
    app.handle_input(vec![NavIntent::Select]);
    save(&mut app, out, &face, "02_repair_prompt");

    // A on the prompt -> Connecting.
    app.handle_input(vec![NavIntent::Select]);
    save(&mut app, out, &face, "03_repair_connecting");
    let seq = app.model().attempt.expect("attempt").seq;
    app.handle_event(Event::ConnectRetrying { attempt: 2, seq });
    save(&mut app, out, &face, "04_repair_not_responding");

    // Failures: Timeout, Rejected (retryable, X retry).
    app.handle_event(Event::ConnectFailed { addr: KEYLESS, reason: ConnectFailureReason::Timeout, seq });
    save(&mut app, out, &face, "05_repair_fail_timeout");
    app.handle_input(vec![NavIntent::ShortcutX]); // retry
    let seq = app.model().attempt.expect("retry attempt").seq;
    app.handle_event(Event::ConnectFailed { addr: KEYLESS, reason: ConnectFailureReason::Rejected, seq });
    save(&mut app, out, &face, "06_repair_fail_rejected");

    // Success after a retry: the echo flips bonded mid-flow, the copy must not change.
    app.handle_input(vec![NavIntent::ShortcutX]);
    let seq = app.model().attempt.expect("retry attempt").seq;
    app.handle_event(dev(KEYLESS, "Sony WH-1000XM5", 5, true));
    app.handle_event(Event::ConnectSucceeded { addr: KEYLESS, degraded: false, seq });
    save(&mut app, out, &face, "07_repair_succeeded_settings_kept");

    // Forget picker at the 8-device cap, with keyless rows.
    let mut app = App::new(width, 240);
    for i in 0..8u8 {
        app.handle_event(dev([i + 10; 6], &format!("Device {i}"), u32::from(i), i % 2 == 0));
    }
    open_devices(&mut app);
    for _ in 0..8 {
        app.handle_input(vec![NavIntent::Down]);
    }
    app.handle_input(vec![NavIntent::Select]);
    save(&mut app, out, &face, "08_forget_picker_with_keyless");
}

fn main() {
    let out: PathBuf = env::args().nth(1).map_or_else(|| env::temp_dir().join("pico-link-unbonded-screenshots"), PathBuf::from);
    std::fs::create_dir_all(&out).expect("failed to create output directory");
    run(240, &out);
    run(320, &out);
}
