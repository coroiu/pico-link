//! Verification fixture for pico-link-7jol.4 (the device page): dumps a
//! zoomed PNG of every state reachable through the public `App` surface,
//! per the project's rendering-verification rule (CLAUDE.md: "Tests
//! pass... is INSUFFICIENT evidence for a render change... inspect
//! framebuffers and PNGs at ZOOM"). Not a test -- a standalone example, run
//! on demand:
//!
//! ```sh
//! cargo run --example device_page_screenshots -p pico-link-core -- <out-dir>
//! ```
//!
//! Devices' `Y` opens any saved device's page. Mirrors
//! `devices_screenshots.rs`'s own shape.

use std::env;
use std::path::{Path, PathBuf};

use embedded_graphics::prelude::RgbColor;
use pico_link_core::input::NavIntent;
use pico_link_core::{App, ConnectFailureReason, ConnectedCodec, Event, LinkState, PairedDevice, StreamStatus, UsbFormat};

const ZOOM: u32 = 3;

fn save_zoomed_png(app: &mut App, out_dir: &Path, name: &str) {
    let framebuffer = app.render();
    let mut image = image::RgbImage::new(framebuffer.width(), framebuffer.height());
    for pixel in framebuffer.pixels() {
        let color = pixel.1;
        #[allow(clippy::cast_sign_loss)]
        image.put_pixel(
            pixel.0.x as u32,
            pixel.0.y as u32,
            image::Rgb([
                (color.r() << 3) | (color.r() >> 2),
                (color.g() << 2) | (color.g() >> 4),
                (color.b() << 3) | (color.b() >> 2),
            ]),
        );
    }
    let zoomed = image::imageops::resize(
        &image,
        framebuffer.width() * ZOOM,
        framebuffer.height() * ZOOM,
        image::imageops::FilterType::Nearest,
    );
    let path = out_dir.join(format!("{name}.png"));
    zoomed.save(&path).unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
    println!("wrote {}", path.display());
}

fn upsert(addr: [u8; 6], name: &str, mru_seq: u32) -> Event {
    Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from(name), mru_seq, ldac_quality: 0, preset_id: 0, bonded: true })
}

/// Home(1) -> Devices(2), same shape as `devices_screenshots.rs`'s own
/// helper.
fn open_devices(app: &mut App) {
    app.handle_input(vec![NavIntent::Select]); // Home status -> menu face (Bluetooth selected)
    app.handle_input(vec![NavIntent::Select]); // Bluetooth row -> pushes Devices
}

fn main() {
    let out_dir: PathBuf = env::args().nth(1).map_or_else(|| env::temp_dir().join("pico-link-device-page-screenshots"), PathBuf::from);
    std::fs::create_dir_all(&out_dir).expect("failed to create output directory");

    // --- Connected device, streaming LDAC: CODEC shows the live codec,
    // SAMPLE RATE/USB IN/A2DP live, ADDRESS in small font, X =
    // drop. ---
    let addr = [0x94, 0xDB, 0x56, 0x54, 0x7C, 0xF2];
    let mut app = App::new(240, 240);
    let seq_for_test_1009 = app.seed_connect_attempt_for_test(addr);
    app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1009 });
    app.poll_command(); // drain PersistDevice
    app.handle_event(upsert(addr, "Sony WH-1000XM5", 1));
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr, word: String::from("LDAC"), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
    app.handle_event(Event::LinkStateChanged(LinkState::Connected));
    let usb_in = Some(UsbFormat { sample_rate_hz: 48_000, bits_per_sample: 16 });
    app.handle_event(Event::StreamStatusChanged(StreamStatus { usb_in, a2dp_streaming: true }));
    open_devices(&mut app);
    app.handle_input(vec![NavIntent::Select]); // connected row -> device page
    save_zoomed_png(&mut app, &out_dir, "01_connected_ldac");

    // --- Focus moved down to ADDRESS, proving the small-value font row
    // and that focus traversal lands on every Readonly row. Bead
    // pico-link-7jol.5: the row order is now CODEC(0), QUALITY(1),
    // SAMPLE RATE(2), USB IN(3), A2DP(4), ADDRESS(5) -- one more Down than
    // before QUALITY existed. ---
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down]);
    save_zoomed_png(&mut app, &out_dir, "02_focus_on_address_row");

    // --- Focus on Forget this device (last row, red, the only pressable
    // one). ---
    app.handle_input(vec![NavIntent::Down]);
    save_zoomed_png(&mut app, &out_dir, "03_focus_on_forget_row");

    // --- X (drop): queues Command::Disconnect, then the link actually
    // drops -- refresh_stack must flip CODEC back to Automatic and the
    // rail from `drop` to `link`, live, without leaving this screen.
    // QUALITY disappears too (design §7.1: absent, not dim, for a
    // disconnected device with no seen-LDAC bit and ldac_quality 0). ---
    app.handle_input(vec![NavIntent::Up, NavIntent::Up, NavIntent::Up, NavIntent::Up, NavIntent::Up, NavIntent::Up]); // back to CODEC (row 0)
    app.handle_input(vec![NavIntent::ShortcutX]);
    app.poll_command(); // drain the queued Disconnect
    app.handle_event(Event::LinkStateChanged(LinkState::Idle));
    save_zoomed_png(&mut app, &out_dir, "04_disconnected_automatic_link_rail");

    // --- Forget confirm, reached through the device page (not Devices'
    // X): proves the shared ConfirmView still opens correctly from here.
    // QUALITY is gone now (disconnected, never chosen), so the page is
    // back to 6 rows: CODEC, SAMPLE RATE, USB IN, A2DP, ADDRESS, Forget. ---
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down]); // -> Forget row
    app.handle_input(vec![NavIntent::Select]);
    save_zoomed_png(&mut app, &out_dir, "05_forget_confirm_from_device_page");

    // --- pico-link-zl75.1: disconnected, LDAC seen, never configured ->
    // QUALITY stays, reading 990 kbps. ---
    let mut app = App::new(240, 240);
    let seq = app.seed_connect_attempt_for_test(addr);
    app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq });
    app.poll_command(); // drain PersistDevice
    app.handle_event(upsert(addr, "Sony WH-1000XM5", 1));
    app.handle_event(Event::LdacSeen { addr });
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr, word: String::from("LDAC"), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
    open_devices(&mut app);
    app.handle_input(vec![NavIntent::Select]); // connected row -> device page
    app.handle_input(vec![NavIntent::ShortcutX]);
    app.poll_command(); // drain the queued Disconnect
    app.handle_event(Event::LinkStateChanged(LinkState::Idle));
    app.handle_input(vec![NavIntent::Down]); // focus QUALITY
    save_zoomed_png(&mut app, &out_dir, "06_disconnected_ldac_seen_never_configured");

    // --- pico-link-vv1w: live rows streaming and idle, on both panels. ---
    for width in [240, 320] {
        let mut app = App::new(width, 240);
        let seq = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq });
        app.handle_event(Event::LinkStateChanged(LinkState::Connected));
        app.handle_event(upsert(addr, "Sony WH-1000XM5", 1));
        app.handle_event(Event::CodecChanged(ConnectedCodec { addr, word: String::from("SBC"), nominal_bitrate_bps: 328_000, sample_rate_hz: 44_100 }));
        app.handle_event(Event::StreamStatusChanged(StreamStatus { usb_in, a2dp_streaming: true }));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::Select]);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down]);
        save_zoomed_png(&mut app, &out_dir, &format!("{width}_16_live_streaming"));
        app.handle_event(Event::StreamStatusChanged(StreamStatus { usb_in: None, a2dp_streaming: false }));
        save_zoomed_png(&mut app, &out_dir, &format!("{width}_17_live_idle"));
        app.handle_event(Event::LinkStateChanged(LinkState::Idle));
        save_zoomed_png(&mut app, &out_dir, &format!("{width}_18_live_disconnected"));
    }

    // --- pico-link-zl75: Y from the Devices list, on both boards' panels. ---
    for (width, tag) in [(240, "240"), (320, "320")] {
        let mut app = App::new(width, 240);
        app.handle_event(upsert(addr, "Sony WH-1000XM5", 2));
        app.handle_event(Event::LdacSeen { addr });
        let keyless = PairedDevice { addr: [7; 6], name: String::from("Old Buds"), mru_seq: 1, ldac_quality: 0, preset_id: 0, bonded: false };
        app.handle_event(Event::PairedDeviceUpserted(keyless));
        open_devices(&mut app);
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_07_devices_y_info"));
        app.handle_input(vec![NavIntent::ShortcutY]);
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_08_page_from_y"));
        app.handle_input(vec![NavIntent::Back, NavIntent::Down, NavIntent::ShortcutY]);
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_09_keyless_page"));
        app.handle_input(vec![NavIntent::ShortcutX]);
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_10_keyless_x_prompt"));
        app.handle_input(vec![NavIntent::Back, NavIntent::Back, NavIntent::Down]);
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_11_pair_new_row_inert"));

        // --- pico-link-zl75.2: X "link" -> progress, failure, retry. ---
        let mut app = App::new(width, 240);
        app.handle_event(upsert(addr, "Sony WH-1000XM5", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::ShortcutY]);
        app.handle_input(vec![NavIntent::ShortcutX]);
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_12_link_connecting"));
        let seq = app.model().attempt.expect("attempt").seq;
        app.handle_event(Event::ConnectRetrying { attempt: 1, seq });
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_13_link_not_responding"));
        app.handle_event(Event::ConnectFailed { addr, reason: ConnectFailureReason::Timeout, seq });
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_14_link_failed"));
        app.handle_input(vec![NavIntent::ShortcutX]);
        let seq = app.model().attempt.expect("attempt").seq;
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq });
        save_zoomed_png(&mut app, &out_dir, &format!("{tag}_15_link_retry_succeeded"));
    }
}
