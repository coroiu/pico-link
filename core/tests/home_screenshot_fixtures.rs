//! Structural fix for bead pico-link-70b: fails when a committed
//! `home-screenshots/*.png` fixture no longer matches what
//! `examples/home_screenshots.rs` renders today.
//!
//! Committed fixtures exist so a diff catches an unintended render
//! change. Without this test that stops being true silently: three
//! fixtures drifted out of date after `1bf0993` and were caught only by
//! a code reviewer's manual, one-off diff on an unrelated bead
//! (pico-link-ay0) -- and a stale-but-unchecked fixture trains the next
//! reviewer to read "the fixtures differ" as normal noise, which is
//! exactly how a real regression gets waved through.
//!
//! Renders through `tests/support/home_fixtures.rs::generate`, the exact
//! same code `examples/home_screenshots.rs` calls (shared via `#[path]`,
//! not reimplemented here) -- so a failure below means the *render*
//! changed, never that this test's own scenario setup fell out of sync
//! with the example's.

#[path = "support/home_fixtures.rs"]
mod home_fixtures;

use std::path::Path;

#[test]
fn committed_home_screenshots_match_a_fresh_render() {
    let tmp_root = std::env::temp_dir().join(format!("pico-link-home-fixtures-test-{}", std::process::id()));
    let repo_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("home-screenshots");

    let mut mismatches = Vec::new();
    let mut total = 0;
    for (w, h, sub) in home_fixtures::PANELS {
        let tmp_dir = tmp_root.join(sub);
        home_fixtures::generate(&tmp_dir, w, h);
        let committed_dir = repo_dir.join(sub);
        for name in home_fixtures::FIXTURE_NAMES {
            total += 1;
            let committed_path = committed_dir.join(format!("{name}.png"));
            let fresh_path = tmp_dir.join(format!("{name}.png"));
            let committed = std::fs::read(&committed_path)
                .unwrap_or_else(|e| panic!("failed to read committed fixture {}: {e}", committed_path.display()));
            let fresh = std::fs::read(&fresh_path)
                .unwrap_or_else(|e| panic!("failed to read freshly rendered {}: {e}", fresh_path.display()));
            if committed != fresh {
                mismatches.push(format!("{w}x{h}/{name}"));
            }
        }
    }

    let _ = std::fs::remove_dir_all(&tmp_root);

    assert!(
        mismatches.is_empty(),
        "{} of {total} committed home-screenshots fixture(s) no longer match a fresh render: {:?}.\n\
         Before regenerating: inspect the new render AT ZOOM against \
         `.planning/design/2026-09-01-home-alignment-grid.md`, \
         `.planning/design/2026-12-06-two-face-layout.md` and \
         `.planning/design/2026-08-28-on-device-ui.md` section 6 -- a drifted-but-WRONG render is a \
         separate bug, not a fixture to bless.\n\
         If the new render is correct, regenerate from the repo root with:\n\
         \n    cargo run --example home_screenshots -p pico-link-core -- home-screenshots\n\
         \n (writes the 240x240 set at the top level and the 320x240 set under home-screenshots/320x240/) \
         then `git add home-screenshots` and commit.",
        mismatches.len(),
        mismatches,
    );
}
