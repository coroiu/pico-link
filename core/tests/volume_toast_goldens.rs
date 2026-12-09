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

fn render(scene: &str, w: u32, art666: bool, step: Step, mic: bool) -> image::RgbImage {
    let (app, art) = field_scenes::scene(scene, w, 240);
    render_app(app, art, w, art666, Some(step), mic)
}

fn render_album(album: usize, w: u32, art666: bool, step: Option<Step>) -> image::RgbImage {
    let (_, style, cover) = ALBUM[album];
    let (app, art) = field_scenes::album_scene(w, 240, style, cover);
    render_app(app, art, w, art666, step, false)
}

fn render_app(mut app: App, art: Option<field_scenes::Art>, w: u32, art666: bool, step: Option<Step>, mic: bool) -> image::RgbImage {
    app.set_panel_art666(art666);
    if mic {
        app.handle_event(Event::VoiceStateChanged(VoiceState::On(VoiceCodec::Msbc)));
    }
    if let Some(step) = step {
        apply(&mut app, step);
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
