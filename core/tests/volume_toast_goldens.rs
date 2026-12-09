//! Goldens for the volume toast's pill states over the navigator (bead
//! `pico-link-iipc`, design `.planning/design/2026-12-10-volume-toast.md`
//! 5.3). Committed under `field-screenshots/toast/`; `UPDATE_GOLDENS=1`
//! rewrites them. Each is the real `App` over the field ground, a second
//! after a volume change that the screen does not show itself.

#[path = "support/field_scenes.rs"]
#[allow(dead_code)]
mod field_scenes;

use std::path::Path;

use pico_link_core::app::{VoiceCodec, VoiceState};
use field_scenes::covers::Cover;
use pico_link_core::{App, Event, ViewStyle, VolumeSource};

/// `(directory, width, 18-bit)`.
const PANELS: [(&str, u32, bool); 3] = [("320x240", 320, false), ("240x240", 240, false), ("320x240-666", 320, true)];

/// A volume step to apply to the connected app (which holds level 79, 62 %).
#[derive(Clone, Copy)]
enum Step {
    Level(u8),
    MutedHost,
    MutedHeadphones,
    Zero,
}

fn apply(app: &mut App, step: Step) {
    app.tick(1_000);
    // 127 first, so that a return to 62 % is itself a change.
    let events: &[(u8, bool, VolumeSource)] = match step {
        Step::Level(l) => &[(127, false, VolumeSource::Host), (l, false, VolumeSource::Host)],
        Step::MutedHost => &[(0, true, VolumeSource::Host)],
        Step::MutedHeadphones => &[(0, true, VolumeSource::Sink)],
        Step::Zero => &[(0, false, VolumeSource::Sink)],
    };
    for &(level, muted, source) in events {
        app.handle_event(Event::VolumeChanged { level, muted, source });
    }
}

/// (name, scene, step, mic live)
const CASES: [(&str, &str, Step, bool); 9] = [
    ("devices_vol62", "a_devices", Step::Level(79), false),
    ("devices_vol100", "a_devices", Step::Level(127), false),
    ("devices_vol5", "a_devices", Step::Level(6), false),
    ("devices_vol0", "a_devices", Step::Zero, false),
    ("devices_muted_computer", "a_devices", Step::MutedHost, false),
    ("devices_muted_headphones", "a_devices", Step::MutedHeadphones, false),
    ("devices_vol62_mic", "a_devices", Step::Level(79), true),
    ("menu_vol62", "a_menu", Step::Level(79), false),
    ("settings_muted_headphones", "a_settings", Step::MutedHeadphones, false),
];

/// (name, layout, cover): an album view with STATUS BAR Off, a toast over it.
const ALBUM: [(&str, Option<ViewStyle>, Cover); 4] = [
    ("album_cover_bright", Some(ViewStyle::Cover), Cover::Paper),
    ("album_cover_dark", Some(ViewStyle::Cover), Cover::Kiln),
    ("album_split", Some(ViewStyle::Split), Cover::Dusk),
    ("album_text", None, Cover::Dusk),
];
const ALBUM_STEPS: [(&str, Step); 2] = [("vol62", Step::Level(79)), ("muted", Step::MutedHost)];

/// Microseconds after the volume change at which the stills are drawn: past
/// the slide (80 ms), inside the hold.
const AT_REST_US: u64 = 100_000;

fn render(scene: &str, w: u32, art666: bool, step: Step, mic: bool) -> image::RgbImage {
    render_at(scene, w, art666, step, mic, AT_REST_US)
}

fn render_at(scene: &str, w: u32, art666: bool, step: Step, mic: bool, after_us: u64) -> image::RgbImage {
    let (app, art) = field_scenes::scene(scene, w, 240);
    render_app(app, art, w, art666, Some(step), mic, after_us)
}

fn render_album(album: usize, w: u32, art666: bool, step: Option<Step>) -> image::RgbImage {
    render_album_at(album, w, art666, step, AT_REST_US)
}

fn render_album_at(album: usize, w: u32, art666: bool, step: Option<Step>, after_us: u64) -> image::RgbImage {
    let (_, style, cover) = ALBUM[album];
    let (app, art) = field_scenes::album_scene(w, 240, style, cover);
    render_app(app, art, w, art666, step, false, after_us)
}

fn render_app(mut app: App, art: Option<field_scenes::Art>, w: u32, art666: bool, step: Option<Step>, mic: bool, after_us: u64) -> image::RgbImage {
    app.set_panel_art666(art666);
    if mic {
        app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
    }
    if let Some(step) = step {
        apply(&mut app, step);
        // `apply` stamps the change at 1 ms; the frame is drawn `after_us` later.
        app.tick(1_000 + after_us);
    }
    let view = art.as_ref().map(field_scenes::Art::view);
    let framebuffer = app.render_with_art(view).as_raw_u16().to_vec();
    let mut rgb: Vec<u8> = framebuffer
        .iter()
        .flat_map(|&v| {
            let (r, g, b) = ((v >> 11) as u8, ((v >> 5) & 0x3F) as u8, (v & 0x1F) as u8);
            [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
        })
        .collect();
    if let Some((top, rows)) = app.composed_rows() {
        let stride = w as usize * 3;
        let out = &mut rgb[top as usize * stride..(top + rows) as usize * stride];
        assert_eq!(app.compose_rows666(view, top, rows, out), out.len());
        for v in out.iter_mut() {
            *v |= *v >> 6;
        }
    }
    image::RgbImage::from_raw(w, 240, rgb).unwrap()
}

#[test]
fn toast_pill_states_match_the_committed_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("field-screenshots").join("toast");
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    let mut bad = Vec::new();
    for (dir, w, art666) in PANELS {
        for (name, scene, step, mic) in CASES {
            let image = render(scene, w, art666, step, mic);
            // The toast is drawn: something in the strip is not the plain
            // field (a blank frame would "match" a blank golden).
            let path = root.join(dir).join(format!("{name}.png"));
            if update {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                image.save(&path).unwrap();
            }
            let fresh = std::env::temp_dir().join(format!("toast-golden-{}-{dir}-{name}.png", std::process::id()));
            image.save(&fresh).unwrap();
            if std::fs::read(&path).ok() != std::fs::read(&fresh).ok() {
                bad.push(format!("{dir}/{name}"));
            }
            let _ = std::fs::remove_file(&fresh);
        }
    }
    // The album views: the toast over real cover art, text and split.
    for (dir, w, art666) in PANELS {
        for (album, (name, ..)) in ALBUM.iter().enumerate() {
            for (suffix, step) in ALBUM_STEPS {
                let image = render_album(album, w, art666, Some(step));
                let path = root.join(dir).join(format!("{name}_{suffix}.png"));
                if update {
                    image.save(&path).unwrap();
                }
                let fresh = std::env::temp_dir().join(format!("toast-golden-{}-{dir}-{name}-{suffix}.png", std::process::id()));
                image.save(&fresh).unwrap();
                if std::fs::read(&path).ok() != std::fs::read(&fresh).ok() {
                    bad.push(format!("{dir}/{name}_{suffix}"));
                }
                let _ = std::fs::remove_file(&fresh);
            }
        }
    }
    assert!(bad.is_empty(), "toast goldens differ: {bad:?}; UPDATE_GOLDENS=1 rewrites them");
}

/// The toast frame differs from the same screen without one in the strip
/// and nowhere else, so the goldens cannot be vacuous.
#[test]
fn a_toast_changes_the_strip_and_nothing_below_it() {
    for (_, w, art666) in PANELS {
        let plain = field_scenes::render("a_devices", w, 240, art666);
        let with = render("a_devices", w, art666, Step::Level(79), false);
        let row = |img: &image::RgbImage, y: u32| (0..w).map(|x| img.get_pixel(x, y).0).collect::<Vec<_>>();
        assert!((0..24).any(|y| row(&plain, y) != row(&with, y)), "{w} 666 {art666}: the strip is unchanged");
        for y in 24..240 {
            assert!(row(&plain, y) == row(&with, y), "{w} 666 {art666}: row {y} changed");
        }
    }
}

/// An album view's toast frame differs from the same view without one in the
/// strip and nowhere else, so the goldens cannot be vacuous.
#[test]
fn an_album_toast_changes_the_strip_and_nothing_below_it() {
    for (_, w, art666) in PANELS {
        for (album, (name, ..)) in ALBUM.iter().enumerate() {
            let plain = render_album(album, w, art666, None);
            let with = render_album(album, w, art666, Some(Step::Level(79)));
            let row = |img: &image::RgbImage, y: u32| (0..w).map(|x| img.get_pixel(x, y).0).collect::<Vec<_>>();
            assert!((0..24).any(|y| row(&plain, y) != row(&with, y)), "{name} {w} 666 {art666}: the strip is unchanged");
            for y in 24..240 {
                assert!(row(&plain, y) == row(&with, y), "{name} {w} 666 {art666}: row {y} changed");
            }
        }
    }
}

// ---- Motion (T5): the slide's three positions, a separate golden set under
// `field-screenshots/toast/<panel>/motion/`.

/// (name, microseconds after the change): Enter1 and Enter2 draw the first
/// and second step of the slide; Exit1 is the step out at the hold end (1500 ms).
const PHASES: [(&str, u64); 3] = [("enter1", 0), ("enter2", 40_000), ("exit1", 1_500_000)];

/// (name, scene, step)
const MOTION_NAVIGATOR: [(&str, &str, Step); 2] = [("devices_vol62", "a_devices", Step::Level(79)), ("devices_muted_computer", "a_devices", Step::MutedHost)];
/// Album indexes into [`ALBUM`]: bright cover art and the text layout.
const MOTION_ALBUMS: [usize; 2] = [0, 3];

fn motion_images(dir_w: u32, art666: bool) -> Vec<(String, image::RgbImage)> {
    let mut out = Vec::new();
    for (phase, us) in PHASES {
        for (name, scene, step) in MOTION_NAVIGATOR {
            out.push((format!("{name}_{phase}"), render_at(scene, dir_w, art666, step, false, us)));
        }
        for album in MOTION_ALBUMS {
            out.push((format!("{}_vol62_{phase}", ALBUM[album].0), render_album_at(album, dir_w, art666, Some(Step::Level(79)), us)));
        }
    }
    out
}

#[test]
fn toast_motion_positions_match_the_committed_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("field-screenshots").join("toast");
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    let mut bad = Vec::new();
    for (dir, w, art666) in PANELS {
        for (name, image) in motion_images(w, art666) {
            let path = root.join(dir).join("motion").join(format!("{name}.png"));
            if update {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                image.save(&path).unwrap();
            }
            let fresh = std::env::temp_dir().join(format!("toast-motion-{}-{dir}-{name}.png", std::process::id()));
            image.save(&fresh).unwrap();
            if std::fs::read(&path).ok() != std::fs::read(&fresh).ok() {
                bad.push(format!("{dir}/motion/{name}"));
            }
            let _ = std::fs::remove_file(&fresh);
        }
    }
    assert!(bad.is_empty(), "toast motion goldens differ: {bad:?}; UPDATE_GOLDENS=1 rewrites them");
}

/// The positions differ from each other and from rest, and only in the strip:
/// the goldens cannot all be the same frame.
#[test]
fn motion_positions_differ_from_each_other_and_stay_in_the_strip() {
    for (_, w, art666) in PANELS {
        let at = |us| render_at("a_devices", w, art666, Step::Level(79), false, us);
        let frames = [at(0), at(40_000), at(100_000), at(1_500_000)];
        for i in 0..4 {
            for j in i + 1..4 {
                assert!(frames[i].as_raw() != frames[j].as_raw(), "{w} 666 {art666}: positions {i} and {j} are the same frame");
            }
            let row = |img: &image::RgbImage, y: u32| (0..w).map(|x| img.get_pixel(x, y).0).collect::<Vec<_>>();
            for y in 24..240 {
                assert!(row(&frames[i], y) == row(&frames[2], y), "{w} 666 {art666}: position {i} row {y} changed");
            }
        }
    }
}
