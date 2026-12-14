//! Pixel-identity proof for the 666 compositor (bead `pico-link-737a`; design
//! `.planning/design/2026-12-10-compose-speed.md` 2.4).
//!
//! Every scene of the field set, at both panel sizes, is composed by the live
//! compositor and by the frozen reference (`render::compose_oracle`) as one
//! full call, 8-row strips (as the C blit calls it), single rows and odd
//! bands; the bytes must be equal. One FNV-1a hash per scene and panel is
//! committed in `goldens/compose666.txt` so the reference can be deleted once
//! the single-pass work is done. Regenerate deliberately with
//! `UPDATE_GOLDENS=1 cargo test -p pico-link-core --test compose_oracle`.

#[path = "support/field_scenes.rs"]
#[allow(dead_code)]
mod field_scenes;

use field_scenes::{scene, Art, SCENES};

const PANELS: [(u32, u32); 2] = [(320, 240), (240, 240)];
const GOLDENS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens/compose666.txt");

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Composes `rows` from `y0` with the live and reference compositors.
fn both(app: &pico_link_core::App, view: Option<pico_link_core::render::idle_view::IdleArt<'_>>, y0: u32, rows: u32, stride: usize) -> (Vec<u8>, Vec<u8>) {
    let n = rows as usize * stride;
    let mut live = vec![0x55u8; n];
    let mut reference = vec![0xAAu8; n];
    assert_eq!(app.compose_rows666(view, y0, rows, &mut live), n);
    assert_eq!(app.compose_rows666_reference(view, y0, rows, &mut reference), n);
    (live, reference)
}

/// The same sweep twice: the plain staging copy, then with a (synchronous, fake) DMA prefetch
/// installed -- bead `pico-link-u4vc.3`. Staging is data-neutral, so the goldens hold for both.
/// One test on purpose: the prefetch engine is a process-wide static.
#[test]
fn every_scene_composes_byte_identically_to_the_reference() {
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    sweep(update);
    extern "C" fn start(d: *mut u8, s: *const u8, n: usize) {
        // SAFETY: the engine passes disjoint, valid, in-bounds ranges.
        unsafe { core::ptr::copy_nonoverlapping(s, d, n) };
    }
    extern "C" fn busy() -> bool {
        false
    }
    assert!(pico_link_core::render::stage_dma::install(start, busy), "capability compiled in");
    let before = pico_link_core::render::stage_dma::stats();
    sweep(false);
    let after = pico_link_core::render::stage_dma::stats();
    assert!(after.0 > before.0, "the prefetch never hit: {before:?} -> {after:?}");
}

fn sweep(update: bool) {
    let mut lines = Vec::new();
    let mut composed = 0;
    for (w, h) in PANELS {
        for name in SCENES {
            let (mut app, art) = scene(name, w, h);
            app.set_panel_art666(true);
            let view = art.as_ref().map(Art::view);
            let _ = app.render_with_art(view);
            let Some((top, rows)) = app.composed_rows() else {
                lines.push(format!("{w}x{h} {name} none"));
                continue;
            };
            composed += 1;
            let stride = w as usize * 3;
            let label = format!("{w}x{h} {name}");
            let (live, reference) = both(&app, view, top, rows, stride);
            assert!(live == reference, "{label}: full frame differs");
            let hash = fnv1a(&live);
            let band = |y0: u32, n: u32, what: &str| {
                let (l, r) = both(&app, view, y0, n, stride);
                let at = y0 as usize * stride;
                assert!(l == r, "{label}: {what} y0 {y0} rows {n} differs from the reference");
                assert!(l == live[at..at + l.len()], "{label}: {what} y0 {y0} rows {n} differs from the full frame");
            };
            for y0 in (0..h).step_by(8) {
                band(y0, 8.min(h - y0), "strip");
            }
            for y in 0..h {
                band(y, 1, "row");
            }
            for (y0, n) in [(13, 6), (1, 7), (h - 3, 3), (5, h - 5)] {
                band(y0, n, "odd band");
            }
            lines.push(format!("{w}x{h} {name} {hash:016x}"));
        }
    }
    // A sweep that composed nothing proves nothing: most scenes sit on the field.
    assert!(composed >= PANELS.len() * 20, "only {composed} scenes composed");
    let want = lines.join("\n") + "\n";
    if update {
        std::fs::write(GOLDENS, &want).expect("write goldens");
    } else {
        let have = std::fs::read_to_string(GOLDENS).expect("goldens committed; regenerate with UPDATE_GOLDENS=1");
        assert!(have == want, "golden hashes moved:\n{}", diff(&have, &want));
    }
}

fn diff(a: &str, b: &str) -> String {
    a.lines().zip(b.lines()).filter(|(x, y)| x != y).map(|(x, y)| format!("  was {x}\n  now {y}")).collect::<Vec<_>>().join("\n")
}
