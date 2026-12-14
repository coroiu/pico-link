//! One scene per direction A mockup, rendered by the real `App` over the field
//! ground. Included via `#[path]` into `examples/field_screenshots.rs` (writes
//! the fixtures) and `tests/field_fixtures.rs` (checks them).
//!
//! Names are the mockups' names, so `tools/field_compare.py` can pair them.
//! Screens a later bead restyles show today's drawing until then.

#[path = "covers.rs"]
pub mod covers;

use std::path::Path;

use covers::Cover;
use pico_link_core::app::now_playing::{MSG_HELLO, MSG_STATE, MSG_TRACK, NP_PROTO};
use pico_link_core::app::{ConnectStep, FaultKey, StoreStatus};
use pico_link_core::dsp::{CrossfeedLevel, Preset};
use pico_link_core::render::art_layer::ArtPixels;
use pico_link_core::render::idle_view::IdleArt;
use pico_link_core::{
    App, ConnectFailureReason, ConnectedCodec, DeviceEntry, Event, LinkState, NavIntent, NowPlayingSettings, PairedDevice, ViewStyle,
    VolumeSource,
};

/// `(directory, width, height, 18-bit)`.
pub const SETS: [(&str, u32, u32, bool); 3] = [("320x240", 320, 240, false), ("240x240", 240, 240, false), ("320x240-666", 320, 240, true)];

/// The mockups, without a `_240` suffix.
pub const SCENES: [&str; 28] = [
    "a_menu",
    "a_settings",
    "a_devices",
    "a_device",
    "a_effect",
    "a_pair",
    "a_connect",
    "a_failed",
    "a_confirm",
    "a_home",
    "a_volume",
    "a_home_muted",
    "a_home_nolink",
    "a_home_fault",
    "a_home_paused",
    // Label rows only: no mockup.
    "a_home_aptx",
    "a_home_aptxhd",
    // The fault panel past three keys: no mockup.
    "a_home_fault_more",
    "a_cover",
    "a_cover_kiln",
    "a_split",
    "a_split_kiln",
    "a_split_paper",
    // No mockup: the why? page and a headset name past the title budget.
    "a_why",
    "a_device_long",
    // No mockup: the Bluetooth controller chip is not responding.
    "a_ctrl_home",
    "a_ctrl_devices",
    "a_ctrl_pair",
];

/// The 240x240 set carries the suffix the narrow mockups have.
#[must_use]
pub fn fixture_name(scene: &str, width: u32) -> String {
    if width == 240 {
        format!("{scene}_240")
    } else {
        scene.to_string()
    }
}

const HEADSET: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x00, 0xFE];

fn upsert(addr: [u8; 6], name: &str, mru_seq: u32, preset_id: u8, bonded: bool) -> Event {
    Event::PairedDeviceUpserted(PairedDevice {
        addr,
        name: name.into(),
        mru_seq,
        codec_id: 0,
        codecs: 0,
        ldac_quality: 0,
        preset_id: preset_id.into(),
        bonded,
    })
}

fn meetings() -> Event {
    let mut preset = Preset::new("Meetings");
    preset.crossfeed = CrossfeedLevel::Medium;
    Event::PresetLoaded { id: 1, blob: preset.to_wire().to_vec() }
}

/// Connected over LDAC at 990, three saved headsets, one effect.
fn connected(w: u32, h: u32) -> App {
    let mut app = App::new(w, h);
    app.handle_event(Event::PresetStoreLoaded { count: 1, status: StoreStatus::Loaded, next_id: 2 });
    app.handle_event(meetings());
    app.handle_event(upsert(HEADSET, "WH-1000XM5", 3, 1, true));
    app.handle_event(upsert([2; 6], "Pixel Buds Pro", 2, 0, true));
    app.handle_event(upsert([3; 6], "Desk Cans", 1, 0, false));
    let seq = app.seed_connect_attempt_for_test(HEADSET);
    app.handle_event(Event::LinkStateChanged(LinkState::Connected));
    app.handle_event(Event::ConnectSucceeded { addr: HEADSET, degraded: false, seq });
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr: HEADSET, word: "LDAC".into(), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
    app.handle_event(Event::BatteryChanged { percent: Some(70) });
    app.handle_event(Event::VolumeChanged { level: 79, muted: false, source: VolumeSource::Host });
    while app.poll_command().is_some() {}
    app
}

/// A now-playing track at 1:23 of 4:15; `play` is 2 playing, 3 paused.
fn feed_track(app: &mut App, play: u8) {
    let put = |msg: u8, body: &[u8]| {
        let mut v = vec![NP_PROTO, msg];
        v.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
        v.extend_from_slice(body);
        v
    };
    let text = |s: &str| {
        let mut v = vec![u8::try_from(s.len()).unwrap()];
        v.extend_from_slice(s.as_bytes());
        v
    };
    let mut hello = 7u32.to_le_bytes().to_vec();
    hello.extend(text("Mac"));
    let mut track = 1u32.to_le_bytes().to_vec();
    track.push(0);
    track.extend(text("Everything In Its Right Place"));
    track.extend(text("Radiohead"));
    let mut state = 1u32.to_le_bytes().to_vec();
    state.push(play);
    state.extend(1000u16.to_le_bytes());
    state.extend(83_000u32.to_le_bytes());
    state.extend(255_000u32.to_le_bytes());
    app.with_now_playing(|np, now| {
        for message in [put(MSG_HELLO, &hello), put(MSG_TRACK, &track), put(MSG_STATE, &state)] {
            np.put(&message, now).unwrap();
        }
    });
}

fn levels(app: &mut App) {
    app.tick(1);
    app.handle_event(Event::LevelsChanged { peak_l: 90, peak_r: 70, rms_l: 60, rms_r: 45 });
}

/// The wizard's scan list, four headsets found.
fn scanning(w: u32, h: u32) -> App {
    let mut app = App::new(w, h);
    app.handle_input(vec![NavIntent::Select, NavIntent::Select]);
    // Audio/Video class of device: headphones, headset, headphones, speaker.
    let found = [("WH-1000XM5", -40, 0x24_04_18), ("Pixel Buds Pro", -55, 0x24_04_04), ("QC45", -65, 0x24_04_18), ("Flip 6", -75, 0x24_04_14)];
    for (i, (name, rssi, class_of_device)) in found.into_iter().enumerate() {
        let addr = [u8::try_from(i).unwrap() + 1; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: name.into(), rssi, class_of_device }));
    }
    app
}

fn connecting(w: u32, h: u32) -> App {
    let mut app = scanning(w, h);
    app.handle_input(vec![NavIntent::Select]);
    app.handle_event(Event::ConnectStepChanged(ConnectStep::SettingUpAudio, 1));
    app
}

/// Home with these faults, raised apart: the panel lists them in the order
/// first seen.
fn faulted(w: u32, h: u32, faults: &[(FaultKey, u16)]) -> App {
    let mut app = connected(w, h);
    app.set_audio_warnings(true);
    for (at, &(key, count)) in (1_000_000..).zip(faults) {
        app.tick(at);
        app.handle_event(Event::FaultRaised { key, value: None, count });
    }
    app
}

/// The art a scene holds.
pub struct Art {
    pixels: Vec<u8>,
    w: u16,
    h: u16,
}

impl Art {
    fn square(cover: Cover, side: u32) -> Self {
        let s = u16::try_from(side).unwrap();
        Self { pixels: covers::square(cover, side), w: s, h: s }
    }

    pub fn view(&self) -> IdleArt<'_> {
        IdleArt { pixels: ArtPixels::Rgb888(&self.pixels), w: self.w, h: self.h, generation: 1 }
    }
}

/// Cover, no meter, no status bar: the layout these scenes are about.
fn bare() -> NowPlayingSettings {
    NowPlayingSettings { style: ViewStyle::Cover, level_meter: false, status_bar: false, ..NowPlayingSettings::default() }
}

fn idle(w: u32, h: u32, style: ViewStyle, cover: Cover, play: u8, level_meter: bool) -> (App, Option<Art>) {
    let mut app = connected(w, h);
    app.set_now_playing_settings(NowPlayingSettings { style, level_meter, ..bare() });
    app.set_np_art_capable(true);
    feed_track(&mut app, play);
    app.set_idle_view(true);
    if level_meter {
        levels(&mut app);
    }
    let wanted = app.idle_art_wanted().expect("a 240-row panel takes art");
    let art = if style == ViewStyle::Split {
        Art::square(cover, wanted.w.into())
    } else {
        Art { pixels: covers::panel(cover, w, h), w: wanted.w, h: wanted.h }
    };
    (app, Some(art))
}

/// A playing album view with STATUS BAR Off and no meter: `Some(style)` with
/// `cover` art, or the Text layout (`None`, no art).
#[must_use]
#[allow(dead_code)] // shared by test binaries that do not all use it
pub fn album_scene(w: u32, h: u32, style: Option<ViewStyle>, cover: Cover) -> (App, Option<Art>) {
    if let Some(style) = style {
        return idle(w, h, style, cover, 2, false);
    }
    let mut app = connected(w, h);
    app.set_now_playing_settings(NowPlayingSettings { album_art: false, ..bare() });
    feed_track(&mut app, 2);
    app.set_idle_view(true);
    (app, None)
}

/// The app in the state a mockup shows, and the art it holds.
#[allow(clippy::too_many_lines)] // one arm per mockup.
pub fn scene(name: &str, w: u32, h: u32) -> (App, Option<Art>) {
    let dusk = || Some(Art::square(Cover::Dusk, 240));
    let plain = |app: App| (app, None);
    // Home's mocks show the LDAC quality set to Adaptive.
    let adaptive = || {
        let mut app = connected(w, h);
        app.handle_event(Event::PairedDeviceUpserted(PairedDevice {
            addr: HEADSET,
            name: "WH-1000XM5".into(),
            mru_seq: 3,
            codec_id: 0,
            codecs: 0,
            ldac_quality: 4,
            preset_id: 1u8.into(),
            bonded: true,
        }));
        while app.poll_command().is_some() {}
        app
    };
    let codec = |word: &str, bps: u32| {
        let mut app = connected(w, h);
        app.handle_event(Event::CodecChanged(ConnectedCodec { addr: HEADSET, word: word.into(), nominal_bitrate_bps: bps, sample_rate_hz: 48_000 }));
        levels(&mut app);
        app
    };
    let home = |play: u8| {
        let mut app = adaptive();
        feed_track(&mut app, play);
        // A paused host sends no audio.
        if play == 2 {
            levels(&mut app);
        } else {
            app.tick(1);
        }
        app
    };
    match name {
        "a_menu" => {
            let mut app = connected(w, h);
            app.handle_input(vec![NavIntent::ShortcutY]);
            plain(app)
        }
        "a_settings" => {
            let mut app = connected(w, h);
            app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
            app.handle_input(vec![NavIntent::Down; 4]);
            app.handle_input(vec![NavIntent::Select, NavIntent::Down, NavIntent::Down]);
            assert_eq!(app.current_screen_title(), "Now playing");
            plain(app)
        }
        "a_devices" => {
            let mut app = connected(w, h);
            app.handle_input(vec![NavIntent::Select]);
            (app, dusk())
        }
        "a_device" => {
            let mut app = connected(w, h);
            app.handle_input(vec![NavIntent::Select, NavIntent::Select, NavIntent::Down]);
            plain(app)
        }
        "a_why" => {
            let mut app = faulted(w, h, &[(FaultKey::AirCongested, 3), (FaultKey::BufOverflow, 14), (FaultKey::BufStarved, 9)]);
            app.handle_input(vec![NavIntent::ShortcutX]);
            plain(app)
        }
        "a_device_long" => {
            let mut app = connected(w, h);
            app.handle_event(upsert(HEADSET, "Sony WH-1000XM5 Wireless Noise Cancelling", 3, 1, true));
            app.handle_input(vec![NavIntent::Select, NavIntent::Select, NavIntent::Down]);
            plain(app)
        }
        "a_effect" => {
            let mut app = connected(w, h);
            app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Select, NavIntent::Select]);
            plain(app)
        }
        "a_pair" => plain(scanning(w, h)),
        "a_ctrl_home" => {
            let mut app = App::new(w, h);
            app.handle_event(Event::ControllerState { unresponsive: true });
            plain(app)
        }
        "a_ctrl_devices" => {
            let mut app = connected(w, h);
            app.handle_event(Event::ControllerState { unresponsive: true });
            app.handle_input(vec![NavIntent::Select]);
            plain(app)
        }
        "a_ctrl_pair" => {
            let mut app = App::new(w, h);
            app.handle_event(Event::ControllerState { unresponsive: true });
            app.handle_input(vec![NavIntent::Select, NavIntent::Select]);
            plain(app)
        }
        "a_connect" => plain(connecting(w, h)),
        "a_failed" => {
            let mut app = connecting(w, h);
            let seq = app.seed_connect_attempt_for_test([1; 6]);
            app.handle_event(Event::ConnectStepChanged(ConnectStep::SettingUpAudio, seq));
            app.handle_event(Event::ConnectFailed { addr: [1; 6], reason: ConnectFailureReason::Rejected, seq });
            plain(app)
        }
        "a_confirm" => {
            let mut app = connected(w, h);
            app.handle_input(vec![NavIntent::Select, NavIntent::ShortcutX]);
            plain(app)
        }
        "a_home" => (home(2), dusk()),
        "a_volume" => {
            let mut app = home(2);
            app.handle_event(Event::VolumeChanged { level: 60, muted: false, source: VolumeSource::Sink });
            app.handle_event(Event::VolumeChanged { level: 79, muted: false, source: VolumeSource::Sink });
            (app, dusk())
        }
        "a_home_paused" => (home(3), dusk()),
        "a_home_aptx" => plain(codec("aptX", 352_000)),
        "a_home_aptxhd" => plain(codec("aptX HD", 576_000)),
        "a_home_muted" => {
            let mut app = connected(w, h);
            app.handle_event(Event::VolumeChanged { level: 0, muted: true, source: VolumeSource::Host });
            plain(app)
        }
        "a_home_nolink" => plain(App::new(w, h)),
        "a_home_fault" => plain(faulted(w, h, &[(FaultKey::AirCongested, 3), (FaultKey::BufOverflow, 14), (FaultKey::BufStarved, 9)])),
        "a_home_fault_more" => plain(faulted(
            w,
            h,
            &[(FaultKey::AirCongested, 3), (FaultKey::BufOverflow, 14), (FaultKey::BufStarved, 9), (FaultKey::AirLinkLost, 2), (FaultKey::EncResync, 5)],
        )),
        "a_cover" => idle(w, h, ViewStyle::Cover, Cover::Dusk, 2, false),
        "a_cover_kiln" => idle(w, h, ViewStyle::Cover, Cover::Kiln, 2, false),
        "a_split" => idle(w, h, ViewStyle::Split, Cover::Dusk, 2, true),
        "a_split_kiln" => idle(w, h, ViewStyle::Split, Cover::Kiln, 3, true),
        "a_split_paper" => idle(w, h, ViewStyle::Split, Cover::Paper, 2, true),
        other => panic!("unknown scene {other}"),
    }
}

/// RGB565 as the PNG's 8 bits.
fn expand565(v: u16) -> [u8; 3] {
    let (r, g, b) = ((v >> 11) as u8, ((v >> 5) & 0x3F) as u8, (v & 0x1F) as u8);
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

/// One scene as the panel shows it: the framebuffer, or on an 18-bit panel
/// the composed rows.
#[must_use]
pub fn render(name: &str, w: u32, h: u32, art666: bool) -> image::RgbImage {
    let (mut app, art) = scene(name, w, h);
    app.set_panel_art666(art666);
    let view = art.as_ref().map(Art::view);
    let framebuffer = app.render_with_art(view).as_raw_u16().to_vec();
    let mut rgb: Vec<u8> = framebuffer.iter().flat_map(|&v| expand565(v)).collect();
    if let Some((top, rows)) = app.composed_rows() {
        let stride = w as usize * 3;
        let out = &mut rgb[top as usize * stride..(top + rows) as usize * stride];
        assert_eq!(app.compose_rows666(view, top, rows, out), out.len(), "{name}: not composed");
        for v in out.iter_mut() {
            *v |= *v >> 6;
        }
    }
    image::RgbImage::from_raw(w, h, rgb).expect("panel-sized buffer")
}

/// Writes every set under `root`.
pub fn generate(root: &Path) {
    for (dir, w, h, art666) in SETS {
        let out = root.join(dir);
        std::fs::create_dir_all(&out).expect("create the output directory");
        for name in SCENES {
            let path = out.join(format!("{}.png", fixture_name(name, w)));
            render(name, w, h, art666).save(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
    }
}
