//! Host timing harness for the compose paths (bead `pico-link-ey4q`; ledger
//! `.planning/design/2026-12-09-composer-hypotheses.md`).
//!
//! Each case is timed as `SAMPLES` batches; a batch repeats the work until it
//! has run for about `BATCH_NS`. The report is the median time per iteration
//! with the spread of the batches. Host times rank hypotheses; they do not
//! predict the device (see the ledger for the instruction counts that do).
//!
//! Run: `cargo run --release -p pico-link-core --example compose_bench`
//! Machine-readable (one `name median_ns min_ns` line per case): add `-- --tsv`.
//! Only some cases: add name prefixes, e.g. `-- frame565 kernel/clear`.

#[path = "../tests/support/field_scenes.rs"]
#[allow(dead_code)]
mod field_scenes;

use std::hint::black_box;
use std::time::Instant;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;
use pico_link_core::render::backdrop::{Backdrop, Compositor, Lift, Resolve};
use pico_link_core::render::text::{face, Anchor, Ink, Role};
use pico_link_core::render::{Canvas, FrameBuffer565, Paint};

const SAMPLES: usize = 15;
const DISCARD: usize = 3;
const BATCH_NS: u128 = 30_000_000;

struct Stat {
    name: String,
    median: f64,
    min: f64,
    max: f64,
}

/// Times `work`, in nanoseconds per call.
fn time(name: &str, mut work: impl FnMut()) -> Stat {
    // Calibrate the batch size, which also warms everything up.
    let mut reps = 1u32;
    loop {
        let start = Instant::now();
        for _ in 0..reps {
            work();
        }
        let took = start.elapsed().as_nanos();
        if took >= BATCH_NS / 4 {
            reps = u32::try_from((u128::from(reps) * BATCH_NS / took.max(1)).max(1)).unwrap_or(u32::MAX);
            break;
        }
        reps = reps.saturating_mul(4);
    }
    // The first batches run while the CPU is still ramping up: drop them.
    let mut per: Vec<f64> = (0..SAMPLES + DISCARD)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..reps {
                work();
            }
            start.elapsed().as_nanos() as f64 / f64::from(reps)
        })
        .skip(DISCARD)
        .collect();
    per.sort_by(f64::total_cmp);
    Stat { name: name.to_string(), median: per[SAMPLES / 2], min: per[0], max: per[SAMPLES - 1] }
}

/// A full repaint of a field scene on a 565 panel (in-place resolve).
fn frame565(scene: &str, w: u32, h: u32) -> Stat {
    let (mut app, art) = field_scenes::scene(scene, w, h);
    time(&format!("frame565/{scene}/{w}x{h}"), || {
        app.mark_dirty();
        let view = art.as_ref().map(field_scenes::Art::view);
        black_box(app.render_with_art(view).as_raw_u16().len());
    })
}

/// A full repaint on an 18-bit panel: the keyed render, then every row
/// composed to 3 bytes per pixel as the blit does.
fn frame666(scene: &str, w: u32, h: u32) -> Stat {
    let (mut app, art) = field_scenes::scene(scene, w, h);
    app.set_panel_art666(true);
    let mut out = vec![0u8; (w * h * 3) as usize];
    time(&format!("frame666/{scene}/{w}x{h}"), || {
        app.mark_dirty();
        let view = art.as_ref().map(field_scenes::Art::view);
        black_box(app.render_with_art(view).as_raw_u16().len());
        black_box(app.compose_rows666(view, 0, h, &mut out));
    })
}

/// Only the blit-time compose of an already rendered 18-bit frame: every row
/// through `compose_rows666` as 8-row strips, the way the C blit calls it.
/// Isolates the compositor the single-pass work (B1 to B3) changes.
fn compose666(scene: &str, w: u32, h: u32) -> Stat {
    let (mut app, art) = field_scenes::scene(scene, w, h);
    app.set_panel_art666(true);
    let view = art.as_ref().map(field_scenes::Art::view);
    black_box(app.render_with_art(view).as_raw_u16().len());
    let mut out = vec![0u8; (w * 8 * 3) as usize];
    time(&format!("compose666/{scene}/{w}x{h}"), || {
        for y0 in (0..h).step_by(8) {
            black_box(app.compose_rows666(view, y0, 8.min(h - y0), &mut out));
        }
    })
}

/// The paint kernels alone, over the house field of a 240x240 panel.
fn kernels(run: &mut impl FnMut(Stat), wanted: &dyn Fn(&str) -> bool) {
    let (w, h) = (240, 240);
    let whole = Rectangle::new(Point::zero(), Size::new(w, h));
    let backdrop = Backdrop::house(w, h);
    let mut fb = FrameBuffer565::new(w, h);
    let text = "Everything In Its Right Place";
    for (mode, resolve) in [("inplace", Resolve::InPlace), ("keys", Resolve::Keys)] {
        let comp = Compositor { backdrop: &backdrop, art: None, resolve };
        let mut case = |name: &str, work: &mut dyn FnMut(&mut Canvas<'_>)| {
            let name = format!("kernel/{name}/{mode}");
            if wanted(&name) {
                let mut canvas = Canvas::new(&mut fb, &comp);
                canvas.clear(whole);
                run(time(&name, || work(&mut canvas)));
            }
        };
        case("clear", &mut |c| c.clear(whole));
        case("lift216x160", &mut |c| {
            c.clear(Rectangle::new(Point::new(12, 40), Size::new(216, 160)));
            c.fill_rrect(Rectangle::new(Point::new(12, 40), Size::new(216, 160)), 12 * 16, Paint::Lift(Lift::Dialog));
        });
        case("clear216x160", &mut |c| c.clear(Rectangle::new(Point::new(12, 40), Size::new(216, 160))));
        case("ink90_96x30", &mut |c| {
            c.fill_rrect(Rectangle::new(Point::new(20, 100), Size::new(96, 30)), 8 * 16, Paint::Ink(Ink { rgb: [0xFF, 0x60, 0x54], alpha: 230 }));
        });
        case("stroke216x160", &mut |c| {
            c.stroke_rrect(Rectangle::new(Point::new(12, 40), Size::new(216, 160)), 12 * 16, 16, Ink { rgb: [0xF4, 0xF1, 0xEA], alpha: 40 });
        });
        for (role, name, alpha) in [(Role::Row, "text_row60", 153u8), (Role::Row, "text_row100", 255), (Role::Hero, "text_hero100", 255), (Role::Meta, "text_meta60", 153)] {
            let string = if role == Role::Hero { "990" } else { text };
            case(name, &mut |c| {
                black_box(face(role).draw(c, string, Point::new(8, 120), Anchor::LeftBaseline, Ink { rgb: [0xF4, 0xF1, 0xEA], alpha }));
            });
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tsv = args.iter().any(|a| a == "--tsv");
    let filters: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let wanted = |name: &str| filters.is_empty() || filters.iter().any(|f| name.starts_with(f.as_str()));
    let mut report = |s: Stat| {
        if tsv {
            println!("{}\t{:.0}\t{:.0}", s.name, s.median, s.min);
        } else {
            let spread = (s.max - s.min) / s.median * 100.0;
            println!("{:<40} {:>10.1} us  (min {:.1}, max {:.1}, spread {:.1}%)", s.name, s.median / 1e3, s.min / 1e3, s.max / 1e3, spread);
        }
    };

    for scene in ["a_menu", "a_home", "a_home_nolink", "a_confirm", "a_devices", "a_settings"] {
        let name = format!("frame565/{scene}/240x240");
        if wanted(&name) {
            report(frame565(scene, 240, 240));
        }
    }
    // Compose only, on the scenes the device protocol measures: a_home is
    // lift-heavy (the link card), a_settings text-heavy, a_menu has one
    // selected-row lift, a_home_nolink is nearly bare ground.
    for scene in ["a_home", "a_settings", "a_menu", "a_home_nolink"] {
        let name = format!("compose666/{scene}/320x240");
        if wanted(&name) {
            report(compose666(scene, 320, 240));
        }
    }
    for scene in ["a_menu", "a_home", "a_confirm", "a_settings"] {
        let name = format!("frame666/{scene}/320x240");
        if wanted(&name) {
            report(frame666(scene, 320, 240));
        }
    }
    kernels(&mut report, &wanted);
}
