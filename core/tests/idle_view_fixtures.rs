//! Goldens for the idle now-playing view and the NOW PLAYING settings
//! sub-page (bead pico-link-24wp.23), both panel sizes, committed under
//! `idle-view-screenshots/`. A fresh render must match byte for byte; to
//! bless an intended change run
//! `UPDATE_FIXTURES=1 cargo test -p pico-link-core --test idle_view_fixtures`
//! and inspect the PNGs ZOOMED before committing.
//!
//! The Home goldens (`home-screenshots/`) are frozen by this bead and stay
//! covered by `home_screenshot_fixtures.rs`.

#[path = "support/home_fixtures.rs"]
#[allow(dead_code)]
mod home_fixtures;

use std::path::Path;

use pico_link_core::app::now_playing::{MSG_HELLO, MSG_STATE, MSG_TRACK, NP_PROTO};
use pico_link_core::render::art_layer::{ArtPixels, ART_KEY};
use pico_link_core::render::idle_view::IdleArt;
use pico_link_core::{App, ConnectedCodec, Event, LinkState, NavIntent, NowPlayingSettings, ViewStyle};
use pico_link_core::app::{VoiceCodec, VoiceState};

/// A synthetic album: a diagonal colour wash, concentric rings, and (when
/// `light`) a pale lower third with dark bars standing in for cover lettering,
/// the worst case for the Cover band's legibility. `w x h` with the square
/// image centred and the two sides a darkened stretch, as the helper composes
/// the 320x240 face.
fn fixture_art(w: u32, h: u32, light: bool) -> Vec<u16> {
    let side = w.min(h);
    let x0 = (w - side) / 2;
    let px = |x: u32, y: u32| -> u16 {
        let (fx, fy) = (x * 255 / side, y * 255 / side);
        let (dx, dy) = (x as i32 - side as i32 / 2, y as i32 - side as i32 / 2);
        let ring = (((dx * dx + dy * dy) as f32).sqrt() / 9.0) as u32 % 2;
        let (mut r, mut g, mut b) = (fx, 255 - fy, (fx + fy) / 2);
        if ring == 1 {
            (r, g, b) = (r * 3 / 4, g * 3 / 4, b * 3 / 4);
        }
        if light && y > side * 55 / 100 {
            (r, g, b) = (235, 230, 215);
            if (y / 6) % 3 == 0 && x > side / 8 && x < side * 7 / 8 {
                (r, g, b) = (25, 20, 30);
            }
        }
        (((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)) as u16
    };
    let mut v = vec![0u16; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            v[(y * w + x) as usize] = if x >= x0 && x < x0 + side {
                px(x - x0, y)
            } else {
                // Ambient side: the nearest image column, darkened to 1/2.
                (px(if x < x0 { 0 } else { side - 1 }, y) >> 1) & 0x7BEF
            };
        }
    }
    v
}

/// Cover, no meter, no status bar: the layout these scenes are about.
fn bare() -> NowPlayingSettings {
    NowPlayingSettings { style: ViewStyle::Cover, level_meter: false, status_bar: false, ..NowPlayingSettings::default() }
}

fn art_app(w: u32, h: u32, style: ViewStyle, play: u8, muted: bool) -> App {
    let mut app = idle_app(w, h, "Everything In Its Right Place", "Radiohead", play, 83_000, 255_000);
    app.set_now_playing_settings(NowPlayingSettings { style, ..bare() });
    app.set_np_art_capable(true);
    if muted {
        app.on_volume_changed(40, true, pico_link_core::VolumeSource::Host);
    }
    app
}

/// Split's tile side with no status bar.
fn split_side(w: u32) -> u16 {
    if w > 240 {
        164
    } else {
        136
    }
}

fn art(px: &[u16], aw: u16, ah: u16) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb565(px), w: aw, h: ah, generation: 1 }
}

fn generate_art(out_dir: &Path, w: u32, h: u32) {
    let cover = fixture_art(w, h, false);
    let light = fixture_art(w, h, true);
    let side = split_side(w);
    let split = fixture_art(u32::from(side), u32::from(side), false);
    let (cw, ch) = (u16::try_from(w).unwrap(), u16::try_from(h).unwrap());
    let save = |app: &mut App, a: Option<IdleArt<'_>>, name: &str| home_fixtures::save_zoomed_png_with_art(app, a, out_dir, name);
    save(&mut art_app(w, h, ViewStyle::Cover, 2, false), Some(art(&cover, cw, ch)), ART_NAMES[0]);
    save(&mut art_app(w, h, ViewStyle::Cover, 3, false), Some(art(&cover, cw, ch)), ART_NAMES[1]);
    save(&mut art_app(w, h, ViewStyle::Cover, 2, false), None, ART_NAMES[2]);
    save(&mut art_app(w, h, ViewStyle::Cover, 2, true), Some(art(&cover, cw, ch)), ART_NAMES[3]);
    save(&mut art_app(w, h, ViewStyle::Split, 2, false), Some(art(&split, side, side)), ART_NAMES[4]);
    save(&mut art_app(w, h, ViewStyle::Split, 3, false), Some(art(&split, side, side)), ART_NAMES[5]);
    save(&mut art_app(w, h, ViewStyle::Split, 2, false), None, ART_NAMES[6]);
    save(&mut art_app(w, h, ViewStyle::Cover, 2, false), Some(art(&light, cw, ch)), ART_NAMES[7]);
}

/// LEVEL METER On (bead pico-link-3ij0): dark art, light art, a clip, the
/// no-art field, paused and muted (both without the meter).
const METER_NAMES: [&str; 6] = ["meter_art", "meter_light_art", "meter_clip", "meter_none", "meter_paused", "meter_muted"];

/// A Cover view with the meter on and one stereo reading in.
fn meter_app(w: u32, h: u32, play: u8, muted: bool, l: u8, r: u8) -> App {
    let mut app = art_app(w, h, ViewStyle::Cover, play, muted);
    app.set_now_playing_settings(NowPlayingSettings { level_meter: true, ..bare() });
    // A louder reading first, then a quieter one: the hold cap sits above the bar.
    app.handle_event(Event::LevelsChanged { peak_l: l, peak_r: r, rms_l: l, rms_r: r });
    app.tick(150_000);
    app.handle_event(Event::LevelsChanged { peak_l: l / 3, peak_r: r / 3, rms_l: l / 3, rms_r: r / 3 });
    app
}

fn generate_meter(out_dir: &Path, w: u32, h: u32) {
    let cover = fixture_art(w, h, false);
    let light = fixture_art(w, h, true);
    let (cw, ch) = (u16::try_from(w).unwrap(), u16::try_from(h).unwrap());
    let save = |app: &mut App, a: Option<IdleArt<'_>>, name: &str| home_fixtures::save_zoomed_png_with_art(app, a, out_dir, name);
    save(&mut meter_app(w, h, 2, false, 170, 140), Some(art(&cover, cw, ch)), METER_NAMES[0]);
    save(&mut meter_app(w, h, 2, false, 90, 70), Some(art(&light, cw, ch)), METER_NAMES[1]);
    save(&mut meter_app(w, h, 2, false, 255, 230), Some(art(&cover, cw, ch)), METER_NAMES[2]);
    save(&mut meter_app(w, h, 2, false, 170, 140), None, METER_NAMES[3]);
    save(&mut meter_app(w, h, 3, false, 170, 140), Some(art(&cover, cw, ch)), METER_NAMES[4]);
    save(&mut meter_app(w, h, 2, true, 170, 140), Some(art(&cover, cw, ch)), METER_NAMES[5]);
}

/// LEVEL METER On in Split (bead pico-link-24wp.26.5): live, 18-bit, no art,
/// paused (no meter, same tile).
const SPLIT_METER_NAMES: [&str; 4] = ["split_meter", "split_meter_666", "split_meter_none", "split_meter_paused"];

fn generate_split_meter(out_dir: &Path, w: u32, h: u32) {
    let side = split_side(w);
    let split = fixture_art(u32::from(side), u32::from(side), false);
    let view = |play: u8| {
        let mut app = meter_app(w, h, play, false, 170, 140);
        app.set_now_playing_settings(NowPlayingSettings { style: ViewStyle::Split, level_meter: true, ..bare() });
        app
    };
    let save = |app: &mut App, a: Option<IdleArt<'_>>, name: &str| home_fixtures::save_zoomed_png_with_art(app, a, out_dir, name);
    save(&mut view(2), Some(art(&split, side, side)), SPLIT_METER_NAMES[0]);
    let mut app = view(2);
    app.set_panel_art666(true);
    save_666(&mut app, side, side, out_dir, SPLIT_METER_NAMES[1]);
    save(&mut view(2), None, SPLIT_METER_NAMES[2]);
    save(&mut view(3), Some(art(&split, side, side)), SPLIT_METER_NAMES[3]);
}

/// STATUS BAR On (bead pico-link-24wp.26.6): every layout, with and without
/// art, the meter, 18-bit, muted with the MIC chip live.
const BAR_NAMES: [&str; 8] =
    ["bar_cover", "bar_cover_666", "bar_cover_none", "bar_split", "bar_split_meter_666", "bar_split_none", "bar_text", "bar_cover_muted_mic"];

/// `app` with a connected LDAC link, a volume, a battery and STATUS BAR On.
fn with_bar(mut app: App, style: ViewStyle, level_meter: bool) -> App {
    let addr = [7; 6];
    app.handle_event(Event::LinkStateChanged(LinkState::Connected));
    app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: 0 });
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr, word: "LDAC".into(), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
    app.handle_event(Event::BatteryChanged { percent: Some(70) });
    app.on_volume_changed(79, false, pico_link_core::VolumeSource::Host);
    app.set_now_playing_settings(NowPlayingSettings { style, level_meter, status_bar: true, ..bare() });
    if level_meter {
        app.handle_event(Event::LevelsChanged { peak_l: 170, peak_r: 140, rms_l: 170, rms_r: 140 });
    }
    app
}

fn generate_bar(out_dir: &Path, w: u32, h: u32) {
    let (cw, ch) = (u16::try_from(w).unwrap(), u16::try_from(h).unwrap());
    let cover = fixture_art(w, h, true);
    let view = |style, meter| with_bar(art_app(w, h, style, 2, false), style, meter);
    let save = |app: &mut App, a: Option<IdleArt<'_>>, name: &str| home_fixtures::save_zoomed_png_with_art(app, a, out_dir, name);
    save(&mut view(ViewStyle::Cover, false), Some(art(&cover, cw, ch)), BAR_NAMES[0]);
    let mut app = view(ViewStyle::Cover, false);
    app.set_panel_art666(true);
    save_666(&mut app, cw, ch, out_dir, BAR_NAMES[1]);
    save(&mut view(ViewStyle::Cover, false), None, BAR_NAMES[2]);
    let side = |app: &App| app.idle_art_wanted().unwrap().w;
    let mut app = view(ViewStyle::Split, false);
    let s = side(&app);
    let split = fixture_art(u32::from(s), u32::from(s), false);
    save(&mut app, Some(art(&split, s, s)), BAR_NAMES[3]);
    let mut app = view(ViewStyle::Split, true);
    app.set_panel_art666(true);
    let s = side(&app);
    save_666(&mut app, s, s, out_dir, BAR_NAMES[4]);
    save(&mut view(ViewStyle::Split, false), None, BAR_NAMES[5]);
    let mut app = view(ViewStyle::Cover, false);
    app.set_np_art_capable(false);
    save(&mut app, None, BAR_NAMES[6]);
    let mut app = view(ViewStyle::Cover, false);
    app.on_volume_changed(79, true, pico_link_core::VolumeSource::Host);
    app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
    save(&mut app, Some(art(&cover, cw, ch)), BAR_NAMES[7]);
}

const ART666_NAMES: [&str; 2] = ["cover_art_666", "split_art_666"];
const NAMES: [&str; 5] = ["idle_playing", "idle_paused", "idle_no_title", "idle_muted", "settings_now_playing"];
/// LAST SEEN after the helper left.
const LEFT_NAME: &str = "settings_now_playing_left";
/// Art goldens (bead pico-link-24wp.24). Fixture art is synthetic and
/// deterministic: never a real cover.
const ART_NAMES: [&str; 8] =
    ["cover_art", "cover_art_paused", "cover_none", "cover_muted", "split_art", "split_art_paused", "split_none", "cover_light_art"];

fn np_put(msg: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![NP_PROTO, msg];
    v.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
    v.extend_from_slice(body);
    v
}
fn np_s(text: &str) -> Vec<u8> {
    let mut v = vec![u8::try_from(text.len()).unwrap()];
    v.extend_from_slice(text.as_bytes());
    v
}

/// `play`: 2 Playing, 3 Paused. `dur_ms == 0` = position unknown.
fn feed(app: &mut App, title: &str, artist: &str, play: u8, pos_ms: u32, dur_ms: u32) {
    let mut hello = 7u32.to_le_bytes().to_vec();
    hello.extend(np_s("Mac"));
    let mut track = 1u32.to_le_bytes().to_vec();
    track.push(0);
    track.extend(np_s(title));
    track.extend(np_s(artist));
    let mut state = 1u32.to_le_bytes().to_vec();
    state.push(play);
    state.extend(1000u16.to_le_bytes());
    state.extend(pos_ms.to_le_bytes());
    state.extend(dur_ms.to_le_bytes());
    app.with_now_playing(|np, now| {
        np.put(&np_put(MSG_HELLO, &hello), now).unwrap();
        np.put(&np_put(MSG_TRACK, &track), now).unwrap();
        np.put(&np_put(MSG_STATE, &state), now).unwrap();
    });
}

fn idle_app(w: u32, h: u32, title: &str, artist: &str, play: u8, pos: u32, dur: u32) -> App {
    let mut app = App::new(w, h);
    app.set_now_playing_settings(bare());
    feed(&mut app, title, artist, play, pos, dur);
    app.set_idle_view(true);
    app
}

fn generate(out_dir: &Path, w: u32, h: u32) {
    std::fs::create_dir_all(out_dir).unwrap();
    let t = "Everything In Its Right Place";
    let mut app = idle_app(w, h, t, "Radiohead", 2, 83_000, 255_000);
    home_fixtures::save_zoomed_png(&mut app, out_dir, NAMES[0]);
    let mut app = idle_app(w, h, t, "Radiohead", 3, 83_000, 255_000);
    home_fixtures::save_zoomed_png(&mut app, out_dir, NAMES[1]);
    // No title: the artist is promoted to the title line; a stream has no bar.
    let mut app = idle_app(w, h, "", "Radiohead", 2, 0, 0);
    home_fixtures::save_zoomed_png(&mut app, out_dir, NAMES[2]);
    let mut app = idle_app(w, h, t, "Radiohead", 2, 83_000, 255_000);
    app.on_volume_changed(40, true, pico_link_core::VolumeSource::Host);
    home_fixtures::save_zoomed_png(&mut app, out_dir, NAMES[3]);
    // NOW PLAYING sub-page: Home menu -> Settings -> 5th row -> A.
    let mut app = App::new(w, h);
    feed(&mut app, t, "Radiohead", 2, 83_000, 255_000);
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    assert_eq!(app.current_screen_title(), "Now playing");
    home_fixtures::save_zoomed_png(&mut app, out_dir, NAMES[4]);
    // Three minutes after the helper's last SETUP.
    app.with_now_playing(|np, _| {
        let _ = np.link_lost();
    });
    app.tick(180_000_000);
    app.handle_input(vec![NavIntent::Down; 8]); // scroll Last seen into view
    home_fixtures::save_zoomed_png(&mut app, out_dir, LEFT_NAME);
    generate_art(out_dir, w, h);
    generate_art666(out_dir, w, h);
    generate_meter(out_dir, w, h);
    generate_split_meter(out_dir, w, h);
    generate_bar(out_dir, w, h);
}

/// The composed 18-bit panel output from 888 art.
fn generate_art666(out_dir: &Path, w: u32, h: u32) {
    for (name, style, (aw, ah)) in [(ART666_NAMES[0], ViewStyle::Cover, (w, h)), (ART666_NAMES[1], ViewStyle::Split, (u32::from(split_side(w)), u32::from(split_side(w))))] {
        let mut app = art_app(w, h, style, 2, false);
        app.set_panel_art666(true);
        save_666(&mut app, aw as u16, ah as u16, out_dir, name);
    }
}

/// `app`'s frame as an 18-bit panel shows it, with `aw`x`ah` fixture art.
fn save_666(app: &mut App, aw: u16, ah: u16, out_dir: &Path, name: &str) {
    let px: Vec<u8> = fixture_art(u32::from(aw), u32::from(ah), false)
        .into_iter()
        .flat_map(|p| [((p >> 11) << 3) as u8, (((p >> 5) & 0x3F) << 2) as u8, ((p & 0x1F) << 3) as u8])
        .collect();
    let a = IdleArt { pixels: ArtPixels::Rgb888(&px), w: aw, h: ah, generation: 1 };
    let frame = app.render_with_art(Some(a));
    let (w, h) = (frame.width(), frame.height());
    let mut out = vec![0u8; (w * h * 3) as usize];
    assert_eq!(app.compose_rows666(Some(a), 0, h, &mut out), out.len());
    // Six bits in D7..D2: replicate the top two so white reads as white.
    out.iter_mut().for_each(|c| *c |= *c >> 6);
    let image = image::RgbImage::from_raw(w, h, out).unwrap();
    let zoomed = image::imageops::resize(&image, w * home_fixtures::ZOOM, h * home_fixtures::ZOOM, image::imageops::FilterType::Nearest);
    zoomed.save(out_dir.join(format!("{name}.png"))).unwrap();
}

#[test]
fn committed_idle_view_screenshots_match_a_fresh_render() {
    let repo_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("idle-view-screenshots");
    let update = std::env::var_os("UPDATE_FIXTURES").is_some();
    let tmp_root = std::env::temp_dir().join(format!("pico-link-idle-view-fixtures-{}", std::process::id()));
    let mut mismatches = Vec::new();
    for (w, h, sub) in home_fixtures::PANELS {
        let fresh_dir = if update { repo_dir.join(sub) } else { tmp_root.join(sub) };
        generate(&fresh_dir, w, h);
        for name in NAMES.iter().chain(&ART_NAMES).chain(&ART666_NAMES).chain(&METER_NAMES).chain(&SPLIT_METER_NAMES).chain(&BAR_NAMES).copied().chain([LEFT_NAME]) {
            let committed = std::fs::read(repo_dir.join(sub).join(format!("{name}.png")));
            let fresh = std::fs::read(fresh_dir.join(format!("{name}.png"))).unwrap();
            if committed.ok().as_deref() != Some(fresh.as_slice()) {
                mismatches.push(format!("{w}x{h}/{name}"));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp_root);
    assert!(update || mismatches.is_empty(), "idle-view goldens differ: {mismatches:?}; see the module doc to regenerate");
}

/// The capability is off by default; switched on, the frame carries key pixels
/// and a layer, and both go away with the idle view.
#[test]
fn the_18_bit_art_capability_is_off_by_default() {
    let px = fixture_art(320, 240, false);
    let a = art(&px, 320, 240);
    let mut app = art_app(320, 240, ViewStyle::Cover, 2, false);
    assert!(!app.render_with_art(Some(a)).as_raw_u16().contains(&ART_KEY));
    assert!(app.idle_art_layer(Some(a)).is_none());

    app.set_panel_art666(true);
    let frame = app.render_with_art(Some(a));
    assert_eq!(frame.damage.bounding().size.height, 240);
    let fb = frame.as_raw_u16().to_vec();
    assert!(fb.contains(&ART_KEY));
    let layer = app.idle_art_layer(Some(a)).expect("layer for the keyed frame");
    assert_eq!((layer.placement().top(), layer.placement().rows()), (0, 240));
    let mut rows = vec![0u8; 8 * 320 * 3];
    assert_eq!(layer.compose_rows666(&fb, 320, 200, 8, &mut rows), rows.len());

    app.set_idle_view(false);
    assert!(app.idle_art_layer(Some(a)).is_none());
    // Home keys the whole panel for the field behind it, with no art layer.
    assert_eq!(app.render_with_art(Some(a)).damage.bounding().size.height, 240);
    assert!(app.idle_art_layer(Some(a)).is_none());
    assert_eq!(app.composed_rows(), Some((0, 240)));
}
