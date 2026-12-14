//! The committed `field-screenshots/` match a fresh render byte for byte, and
//! no compositor key reaches the panel. To bless an intended change run
//! `cargo run --example field_screenshots -p pico-link-core -- field-screenshots`
//! and inspect the sheets of `tools/field_compare.py` before committing.

#[path = "support/field_scenes.rs"]
mod field_scenes;

use std::path::Path;

#[test]
fn committed_field_screenshots_match_a_fresh_render() {
    let tmp = std::env::temp_dir().join(format!("pico-link-field-fixtures-test-{}", std::process::id()));
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("field-screenshots");
    field_scenes::generate(&tmp);

    let mut mismatches = Vec::new();
    for (dir, w, _, _) in field_scenes::SETS {
        for scene in field_scenes::SCENES {
            let file = format!("{dir}/{}.png", field_scenes::fixture_name(scene, w));
            if std::fs::read(repo.join(&file)).ok() != std::fs::read(tmp.join(&file)).ok() {
                mismatches.push(file);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(mismatches.is_empty(), "field fixtures differ: {mismatches:?}; see the module doc to regenerate");
}

/// A compositor key is magenta with almost no green; nothing the UI or the
/// synthetic covers draw is.
#[test]
fn no_compositor_key_reaches_the_panel() {
    for (dir, w, h, art666) in field_scenes::SETS {
        for scene in field_scenes::SCENES {
            let image = field_scenes::render(scene, w, h, art666);
            let keys = image.pixels().filter(|p| p.0[0] >= 0xF8 && p.0[1] <= 0x10 && p.0[2] >= 0xF8).count();
            assert_eq!(keys, 0, "{dir}/{scene}");
        }
    }
}

/// A second of playback on Home repaints the card's progress rows and, as the
/// level reading goes stale, the meter: never the rest of the card.
#[test]
fn a_progress_tick_on_home_repaints_only_the_cards_progress_rows() {
    // "FX Meetings" does not fit beside the codec row on the narrow face, which
    // therefore spreads out.
    for (w, h, meter, progress) in [(320, 240, 119, 199), (240, 240, 108, 203)] {
        let (mut app, art) = field_scenes::scene("a_home", w, h);
        let view = || art.as_ref().map(field_scenes::Art::view);
        let _ = app.render_with_art(view());
        app.tick(1_000_001);
        let damage = app.render_with_art(view()).damage;
        let rows: Vec<(i32, u32)> = damage.rects().iter().map(|r| (r.top_left.y, r.size.height)).collect();
        assert_eq!(rows, [(meter, 10), (progress, 23)], "{w}x{h}");
    }
}
