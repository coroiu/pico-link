//! Goldens for the amber MUTE / 0 in a navigator status line (bead
//! `pico-link-eour`, D5 of `.planning/design/2026-12-10-volume-toast.md`).
//! Committed under `field-screenshots/silenced/`; `UPDATE_GOLDENS=1` rewrites
//! them. Each is the real `App` over the field ground, well after the toast.

#[path = "support/field_scenes.rs"]
#[allow(dead_code)]
mod field_scenes;

use std::path::Path;

use pico_link_core::{Event, VolumeSource};

/// `(directory, width, 18-bit)`.
const PANELS: [(&str, u32, bool); 3] = [("320x240", 320, false), ("240x240", 240, false), ("320x240-666", 320, true)];

/// A volume step to apply to the connected app (which holds level 79, 62 %).
#[derive(Clone, Copy)]
enum Step {
    MutedHost,
    MutedHeadphones,
    Zero,
}

fn apply(app: &mut pico_link_core::App, step: Step) {
    app.tick(1_000);
    // 127 first, so that a return to 62 % is itself a change.
    let events: &[(u8, bool, VolumeSource)] = match step {
        Step::MutedHost => &[(0, true, VolumeSource::Host)],
        Step::MutedHeadphones => &[(0, true, VolumeSource::Sink)],
        Step::Zero => &[(0, false, VolumeSource::Sink)],
    };
    for &(level, muted, source) in events {
        app.handle_event(Event::VolumeChanged { level, muted, source });
    }
}


const CASES: [(&str, &str, Step); 9] = [
    ("devices_muted_computer", "a_devices", Step::MutedHost),
    ("devices_muted_headphones", "a_devices", Step::MutedHeadphones),
    ("devices_vol0", "a_devices", Step::Zero),
    ("menu_muted_computer", "a_menu", Step::MutedHost),
    ("menu_muted_headphones", "a_menu", Step::MutedHeadphones),
    ("menu_vol0", "a_menu", Step::Zero),
    ("settings_muted_computer", "a_settings", Step::MutedHost),
    ("settings_muted_headphones", "a_settings", Step::MutedHeadphones),
    ("settings_vol0", "a_settings", Step::Zero),
];

/// Microseconds after the change: well past the toast (enter + hold + exit).
const AFTER_US: u64 = 6_000_000;

fn render(scene: &str, w: u32, art666: bool, step: Option<Step>) -> image::RgbImage {
    let (mut app, _) = field_scenes::scene(scene, w, 240);
    app.set_panel_art666(art666);
    if let Some(step) = step {
        apply(&mut app, step);
        app.tick(1_000 + AFTER_US);
    }
    let framebuffer = app.render().as_raw_u16().to_vec();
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
        assert_eq!(app.compose_rows666(None, top, rows, out), out.len());
        for v in out.iter_mut() {
            *v |= *v >> 6;
        }
    }
    image::RgbImage::from_raw(w, 240, rgb).unwrap()
}

#[test]
fn silenced_status_lines_match_the_committed_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("field-screenshots").join("silenced");
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    let mut bad = Vec::new();
    for (dir, w, art666) in PANELS {
        for (name, scene, step) in CASES {
            let image = render(scene, w, art666, Some(step));
            let path = root.join(dir).join(format!("{name}.png"));
            if update {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                image.save(&path).unwrap();
            }
            let fresh = std::env::temp_dir().join(format!("silenced-golden-{}-{dir}-{name}.png", std::process::id()));
            image.save(&fresh).unwrap();
            if std::fs::read(&path).ok() != std::fs::read(&fresh).ok() {
                bad.push(format!("{dir}/{name}"));
            }
            let _ = std::fs::remove_file(&fresh);
        }
    }
    assert!(bad.is_empty(), "silenced goldens differ: {bad:?}; UPDATE_GOLDENS=1 rewrites them");
}

/// The indicator changes the strip and nothing below it, so the goldens
/// cannot be vacuous.
#[test]
fn silencing_changes_the_strip_and_nothing_below_it() {
    for (_, w, art666) in PANELS {
        for (name, scene, step) in CASES {
            let plain = render(scene, w, art666, None);
            let with = render(scene, w, art666, Some(step));
            let row = |img: &image::RgbImage, y: u32| (0..w).map(|x| img.get_pixel(x, y).0).collect::<Vec<_>>();
            assert!((0..24).any(|y| row(&plain, y) != row(&with, y)), "{name} {w} 666 {art666}: the strip is unchanged");
            for y in 24..240 {
                assert!(row(&plain, y) == row(&with, y), "{name} {w} 666 {art666}: row {y} changed");
            }
        }
    }
}
