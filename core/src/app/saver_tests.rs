//! The aurora render path: seam-free accumulation, 565/666 parity, wake,
//! damage bounds (design sec 7, bead `pico-link-sube.7`).

use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::input::NavIntent;
use crate::power::{DisplaySettings, ScreensaverMode, ScreensaverTimeout};
use crate::render::aurora::AURORA_STEP_MS;
use crate::render::backdrop::Compositor;

const STEP_US: u64 = AURORA_STEP_MS as u64 * 1000;
const PANELS: [(u32, u32); 2] = [(240, 240), (320, 240)];

fn app(w: u32, art666: bool) -> App {
    let mut app = App::new(w, 240);
    app.set_panel_art666(art666);
    app
}

/// Enters the saver at `t = 1 s` and draws the entry frame; returns that time.
fn enter(app: &mut App) -> u64 {
    app.tick(1_000_000);
    app.set_saver(true);
    app.render();
    1_000_000
}

/// Draws the step due at `now`, returning its damage rows `(y, h)` and rects.
fn step(app: &mut App, now: u64) -> Vec<(u32, u32)> {
    app.tick(now);
    app.render().damage.rects().iter().map(|r| (r.top_left.y as u32, r.size.height)).collect()
}

/// The glass as a 3-bytes-per-pixel panel, updated band by band the way
/// `main.c` does it.
struct Glass666 {
    px: Vec<u8>,
    w: usize,
}

impl Glass666 {
    fn new(w: u32, h: u32) -> Self {
        Self { px: vec![0; (w * h * 3) as usize], w: w as usize }
    }
    fn blit(&mut self, app: &App, y: u32, rows: u32) {
        let (a, b) = (y as usize * self.w * 3, (y + rows) as usize * self.w * 3);
        assert_eq!(app.compose_rows666(None, y, rows, &mut self.px[a..b]), b - a);
    }
}

#[test]
fn accumulated_bands_equal_a_full_compose_of_the_current_nodes_on_both_paths() {
    for (w, h) in PANELS {
        for art666 in [false, true] {
            let mut app = app(w, art666);
            let mut now = enter(&mut app);
            let mut glass = Glass666::new(w, h);
            if art666 {
                glass.blit(&app, 0, h);
            }
            let mut checked = 0;
            for n in 1..=100u32 {
                now += STEP_US;
                for (y, rows) in step(&mut app, now) {
                    if art666 {
                        glass.blit(&app, y, rows);
                    }
                }
                if matches!(n, 1 | 16 | 100) {
                    checked += 1;
                    if art666 {
                        // Reference: every row composed from the same nodes at once.
                        let mut full = vec![0u8; (w * h * 3) as usize];
                        assert_eq!(app.compose_rows666(None, 0, h, &mut full), full.len());
                        assert!(full == glass.px, "{w}x{h} 666 after {n} steps");
                    } else {
                        let mut want = vec![KEY_FIELD; (w * h) as usize];
                        Compositor { backdrop: app.backdrop(), art: None, resolve: Resolve::InPlace }.compose_565(&mut want, w, 0, h);
                        assert!(want == app.framebuffer_raw(), "{w}x{h} 565 after {n} steps");
                    }
                }
            }
            assert_eq!(checked, 3);
        }
    }
}

#[test]
fn the_panel_actually_moves() {
    for art666 in [false, true] {
        let mut app = app(320, art666);
        let mut now = enter(&mut app);
        let mut before = vec![0u8; 320 * 240 * 3];
        app.compose_rows666(None, 0, 240, &mut before);
        let fb0 = app.framebuffer_raw().to_vec();
        for _ in 0..160 {
            now += STEP_US;
            step(&mut app, now);
        }
        let mut after = vec![0u8; 320 * 240 * 3];
        app.compose_rows666(None, 0, 240, &mut after);
        assert!(if art666 { before != after } else { fb0 != app.framebuffer_raw() }, "art666 {art666}: 16 s of aurora left the panel unchanged");
    }
}

fn channels565(p: u16) -> [i32; 3] {
    let (r, g, b) = (i32::from(p >> 11), i32::from((p >> 5) & 0x3F), i32::from(p & 0x1F));
    [r * 63 / 31, g, b * 63 / 31]
}

#[test]
fn the_565_and_666_paths_agree_within_quantisation() {
    for (w, h) in PANELS {
        let (mut a, mut b) = (app(w, false), app(w, true));
        let (mut ta, mut tb) = (enter(&mut a), enter(&mut b));
        for _ in 0..40 {
            ta += STEP_US;
            tb += STEP_US;
            step(&mut a, ta);
            step(&mut b, tb);
        }
        let mut out = vec![0u8; (w * h * 3) as usize];
        assert_eq!(b.compose_rows666(None, 0, h, &mut out), out.len());
        let mut worst = 0;
        let mut lit = 0;
        for (i, &p) in a.framebuffer_raw().iter().enumerate() {
            let c = channels565(p);
            for k in 0..3 {
                let v = i32::from(out[i * 3 + k] >> 2);
                worst = worst.max((v - c[k]).abs());
            }
            lit += usize::from(p != 0);
        }
        assert!(lit > a.framebuffer_raw().len() / 4, "the field must be visibly lit, not black on both paths");
        assert!(worst <= 3, "{w}x{h}: worst channel difference {worst}");
    }
}

#[test]
fn entry_and_leave_are_full_frames_and_steps_are_one_band() {
    for (w, h) in PANELS {
        for art666 in [false, true] {
            let mut app = app(w, art666);
            app.set_display_settings(DisplaySettings { saver_speed: crate::power::SaverSpeed::Slow, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Aurora));
            app.tick(1_000_000);
            app.set_saver(true);
            let entry: Vec<_> = app.render().damage.rects().iter().map(|r| (r.top_left, r.size)).collect();
            assert_eq!(entry.len(), 1);
            assert_eq!((entry[0].0.x, entry[0].0.y, entry[0].1.width, entry[0].1.height), (0, 0, w as i32 as u32, h));
            let mut now = 1_000_000;
            let mut seen = [false; 16];
            for n in 0..48u32 {
                // Not due yet: nothing drawn, the clock does not creep.
                assert!(step(&mut app, now + STEP_US / 2).is_empty(), "early render must not step");
                now += STEP_US;
                let bands = step(&mut app, now);
                assert_eq!(bands.len(), 1, "step {n}: exactly one band");
                let (y, rows) = bands[0];
                assert!(rows <= 32 && y % 16 == 0 && y + rows <= h, "step {n}: band {y}+{rows}");
                if rows == 32 {
                    seen[((y + 16) / 16) as usize] = true;
                } else {
                    seen[if y == 0 { 0 } else { 15 }] = true;
                }
                assert_eq!(app.next_redraw_at, Some(Instant::from_micros(now + STEP_US - 4000)));
            }
            assert!(seen.iter().all(|s| *s), "16 steps visit every node row (permutation)");
            app.set_saver(false);
            let leave = app.render().damage.rects().len();
            assert_eq!(leave, 1);
        }
    }
}

#[test]
fn leaving_the_saver_repaints_the_navigator_whole_even_when_the_panel_was_thought_valid() {
    for (w, h) in PANELS {
        for art666 in [false, true] {
            let mut reference = app(w, art666);
            let want: Vec<u16> = {
                reference.render();
                reference.framebuffer_raw().to_vec()
            };
            let mut app = app(w, art666);
            app.render(); // Home on the glass first.
            let mut now = enter(&mut app);
            for _ in 0..5 {
                now += STEP_US;
                step(&mut app, now);
            }
            // Mute-style face change while asleep: wake path says "valid", saver ends.
            app.handle_wake_input_from(&[], true);
            app.set_saver(false);
            let out = app.render();
            let rects: Vec<_> = out.damage.rects().to_vec();
            assert_eq!(rects.len(), 1);
            assert_eq!((rects[0].top_left.y, rects[0].size.height, rects[0].size.width), (0, h, w));
            assert!(out.framebuffer.as_raw_u16() == &want[..], "{w}x{h} art666 {art666}: not the Home a fresh app draws");
        }
    }
}

#[test]
fn no_volume_toast_over_the_aurora_and_other_dirt_does_not_step() {
    let mut app = app(240, false);
    let now = enter(&mut app);
    app.on_volume_changed(40, false, crate::app::VolumeSource::Sink);
    assert!(app.volume_toast(Instant::from_micros(now)).is_none());
    app.mark_dirty();
    assert!(step(&mut app, now + 1000).is_empty(), "a model change inside a step interval draws nothing");
}

fn open_brightness_picker(app: &mut App) {
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    app.handle_input(vec![NavIntent::Down, NavIntent::Select]); // rows: Starts after, Brightness
    assert_eq!(app.current_screen_title(), "Brightness");
}

#[test]
fn a_stored_aurora_runs_as_dim_on_a_565_panel_only() {
    use crate::run::{idle_frame, IdlePolicy};
    let t = |ms: u64| Instant::from_micros(ms * 1000);
    for (art666, want) in [(false, ScreensaverMode::Dim), (true, ScreensaverMode::Aurora)] {
        let mut app = app(240, art666);
        let stored = DisplaySettings { timeout: ScreensaverTimeout::Min1, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Aurora);
        app.set_display_settings(stored);
        let mut idle = IdlePolicy::new(None, None);
        idle_frame(&mut idle, &mut app, t(0), false, true);
        assert_eq!((idle.mode_now(), app.display_settings()), (want, stored), "art666={art666}");
    }
}

#[test]
fn idle_frame_drives_the_saver_and_resolves_the_brightness_preview_against_the_type() {
    use crate::run::{idle_frame, IdlePolicy};
    let timeout = core::time::Duration::from_secs(60);
    let t = |ms: u64| Instant::from_micros(ms * 1000);
    for (mode, auto_permille) in [(ScreensaverMode::Aurora, 300), (ScreensaverMode::Dim, 100)] {
        // A 666 panel: Aurora is unavailable on 565 (`sube.19`).
        let mut app = app(240, true);
        app.set_display_settings(DisplaySettings { timeout: ScreensaverTimeout::Min1, ..DisplaySettings::default() }.with_mode(mode));
        let mut idle = IdlePolicy::new(None, None);
        open_brightness_picker(&mut app);
        // Back out to Home root for arming later; first check the preview.
        idle_frame(&mut idle, &mut app, t(0), false, true);
        assert_eq!(idle.backlight_permille(), auto_permille, "{mode:?}: Auto resolves against the type, not the raw 0");
        app.handle_input(vec![NavIntent::Down]); // 100%
        idle_frame(&mut idle, &mut app, t(10), false, true);
        assert_eq!(idle.backlight_permille(), 1000);
        app.handle_input(vec![NavIntent::Back, NavIntent::Back, NavIntent::Back]);
        idle_frame(&mut idle, &mut app, t(20), false, true);
        assert!(!app.saver_active());
        if mode == ScreensaverMode::Aurora {
            idle_frame(&mut idle, &mut app, t(20) + timeout, false, true);
            assert!(app.saver_active(), "armed into the aurora");
            app.render();
            app.tick(61_000_000);
            assert!(idle.on_input());
            idle_frame(&mut idle, &mut app, t(61_000), true, true);
            assert!(!app.saver_active(), "input leaves it");
        }
    }
}

#[test]
fn node_row_with_no_rows_is_zero_not_a_divide_by_zero() {
    assert_eq!(node_row(0, 0), 0);
    assert_eq!(node_row(12345, 0), 0);
}

// ---- Crease regression (bead pico-link-sube.13) ----

/// Runs the saver to `t_secs` on a `w` x 240 panel; the app holds the field.
fn app_at(w: u32, t_secs: u64) -> App {
    let mut app = app(w, true);
    let mut now = enter(&mut app);
    for _ in 0..t_secs * 10 {
        now += STEP_US;
        step(&mut app, now);
    }
    app
}

/// Luma of an 11-bit value, `0..=255*8` scale.
fn luma11(q: [u32; 3]) -> f64 {
    (2126.0 * f64::from(q[0]) + 7152.0 * f64::from(q[1]) + 722.0 * f64::from(q[2])) / 10000.0
}

/// Largest second difference of luma across any pixel along either axis.
fn worst_d2(w: u32, h: u32, q11: impl Fn(u32, u32) -> [u32; 3]) -> f64 {
    let l: Vec<f64> = (0..w * h).map(|i| luma11(q11(i % w, i / w))).collect();
    let at = |x: u32, y: u32| l[(y * w + x) as usize];
    let mut worst = 0.0f64;
    for y in 0..h {
        for x in 0..w {
            if x > 0 && x + 1 < w {
                worst = worst.max((at(x + 1, y) + at(x - 1, y) - 2.0 * at(x, y)).abs());
            }
            if y > 0 && y + 1 < h {
                worst = worst.max((at(x, y + 1) + at(x, y - 1) - 2.0 * at(x, y)).abs());
            }
        }
    }
    worst
}

/// 1.25 in 8-bit units, on the 11-bit scale. Spline measures 4.2-7.4;
/// bilinear 40-60, smoothstep 13-20, parabolic ease 10-15.
const CREASE_MAX: f64 = 10.0;

#[test]
fn the_aurora_has_no_creases_on_the_pre_dither_field() {
    for (w, h) in PANELS {
        for t in [0u64, 10, 60, 300] {
            let app = app_at(w, t);
            let crate::render::backdrop::Ground::Spline(field) = app.backdrop().ground() else { panic!("aurora ground is not a spline") };
            let worst = worst_d2(w, h, |x, y| field.at(x, y));
            assert!(worst <= CREASE_MAX, "{w}x{h} t={t}s: worst second difference {worst:.2} > {CREASE_MAX}");
        }
    }
}

/// The same generator sampled the old way (nodes every 16 px, one weight law
/// between them): what the metric must reject.
fn eased_worst(kind: u8, w: u32, h: u32, t_ms: u32) -> f64 {
    let (cols, rows) = (w / 16 + 1, h / 16 + 1);
    let nodes: Vec<[u16; 3]> = (0..rows).flat_map(|ny| (0..cols).map(move |nx| crate::render::aurora::node(nx, ny, cols, rows, t_ms))).collect();
    let weight = |f: f64| match kind {
        0 => f,
        1 => f * f * (3.0 - 2.0 * f),
        _ => {
            if f < 0.5 {
                2.0 * f * f
            } else {
                1.0 - 2.0 * (1.0 - f) * (1.0 - f)
            }
        }
    };
    worst_d2(w, h, |x, y| {
        let (cx, cy) = (((x / 16) as usize).min(cols as usize - 2), ((y / 16) as usize).min(rows as usize - 2));
        let (fx, fy) = (weight(f64::from(x - cx as u32 * 16) / 16.0), weight(f64::from(y - cy as u32 * 16) / 16.0));
        let n = |dx: usize, dy: usize| nodes[(cy + dy) * cols as usize + cx + dx];
        core::array::from_fn(|c| {
            let top = f64::from(n(0, 0)[c]) * (1.0 - fx) + f64::from(n(1, 0)[c]) * fx;
            let bottom = f64::from(n(0, 1)[c]) * (1.0 - fx) + f64::from(n(1, 1)[c]) * fx;
            ((top * (1.0 - fy) + bottom * fy) / 32.0) as u32
        })
    })
}

#[test]
fn the_crease_metric_rejects_bilinear_and_eased_sampling_of_the_same_nodes() {
    for kind in 0..3u8 {
        for t_ms in [10_000u32, 60_000] {
            let worst = eased_worst(kind, 320, 240, t_ms);
            assert!(worst > CREASE_MAX, "variant {kind} t={t_ms}: {worst:.2} would pass the threshold {CREASE_MAX}");
        }
    }
}

#[test]
fn every_composed_pixel_stays_under_the_luminance_cap_plus_dither() {
    use crate::render::aurora::AURORA_L_MAX;
    let lin = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    for t in [0u64, 10, 60] {
        let app = app_at(320, t);
        let mut out = vec![0u8; 320 * 240 * 3];
        assert_eq!(app.compose_rows666(None, 0, 240, &mut out), out.len());
        let worst = out.chunks_exact(3).map(|p| 0.2126 * lin(p[0] | p[0] >> 6) + 0.7152 * lin(p[1] | p[1] >> 6) + 0.0722 * lin(p[2] | p[2] >> 6)).fold(0.0, f64::max);
        // Dither adds under one 6-bit step per channel: allow 2% linear light.
        assert!(worst <= f64::from(AURORA_L_MAX) / 65535.0 + 0.02, "t={t}: {worst}");
        assert!(worst > 0.05, "t={t}: the field is dark ({worst})");
    }
}

/// The field sampled on a lattice (every node row's contribution shows up).
fn node_rows(app: &App) -> Vec<[u32; 3]> {
    let f = app.backdrop.spline().unwrap();
    (0..240).step_by(7).flat_map(|y| (0..240).step_by(7).map(move |x| (x, y))).map(|(x, y)| f.at(x, y)).collect()
}

fn run_saver(app: &mut App, seed: u64, from_us: u64, steps: u64) -> u64 {
    app.tick(from_us);
    app.set_saver_seeded(true, seed);
    app.render();
    let mut now = from_us;
    for _ in 0..steps {
        now += STEP_US;
        step(app, now);
    }
    app.set_saver_seeded(false, seed);
    now
}

#[test]
fn first_start_depends_on_the_seed_and_later_starts_resume() {
    let mut a = app(240, false);
    let mut b = app(240, false);
    let mut z = app(240, false);
    a.tick(1_000_000);
    a.set_saver_seeded(true, 11);
    b.tick(1_000_000);
    b.set_saver_seeded(true, 12);
    z.tick(1_000_000);
    z.set_saver_seeded(true, 0);
    assert_ne!(node_rows(&a), node_rows(&b), "different seeds differ");
    assert_ne!(node_rows(&a), node_rows(&z), "seeded start differs from field time 0");

    // Resume: the field clock at stop equals the field clock at the next start,
    // whatever the wall gap and seed.
    let mut r = app(240, false);
    let end = run_saver(&mut r, 5, 1_000_000, 40);
    let stopped = r.saver.field_us;
    r.tick(end + 600_000_000);
    r.set_saver_seeded(true, 999);
    assert_eq!(r.saver.field_us, stopped);
}

/// Models the firmware loop: `tick(now)`, then render if `dirty()`, every
/// `period_us` (16 ms budget + real jitter: 16.0, 16.667, 20 ms). Returns the
/// wall gaps between successive steps in microseconds, over `iters` loops.
fn loop_gaps(sp: crate::power::SaverSpeed, period_us: u64, iters: u32) -> Vec<u64> {
    let mut a = app(240, true);
    a.set_display_settings(DisplaySettings { saver_speed: sp, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Aurora));
    let mut now = enter(&mut a);
    let mut last = now;
    let mut gaps = Vec::new();
    for _ in 0..iters {
        now += period_us;
        a.tick(now);
        if a.dirty() {
            let stepped = !a.render().damage.rects().is_empty();
            if stepped {
                gaps.push(now - last);
                last = now;
            }
        }
    }
    gaps
}

/// sube.21: on the real tick -> dirty -> render loop (not `step`, which
/// renders unconditionally and hid the bug), a step lands on the first tick
/// within `STEP_SLACK_US` of due: 16.0 / 16.667 / 20 ms loops, every speed.
/// Before the fix `next_redraw_at` lacked the slack, so 100 ms ran at 112 and
/// 33 ms at 48 on a 16 ms loop (and 111 / 48 on the 16.67 ms device).
#[test]
fn the_step_gap_is_the_fastest_the_loop_can_serve_at_every_speed() {
    use crate::power::SaverSpeed::{Fast, Faster, Normal, Slow};
    // (speed, loop period us) -> expected gap in loop ticks, derived by hand:
    // smallest n with n * period + 4000 >= step_us.
    let cases: [(crate::power::SaverSpeed, u64, u64); 12] = [
        (Slow, 16_000, 6), (Slow, 16_667, 6), (Slow, 20_000, 5),
        (Normal, 16_000, 3), (Normal, 16_667, 3), (Normal, 20_000, 3),
        (Fast, 16_000, 2), (Fast, 16_667, 2), (Fast, 20_000, 2),
        (Faster, 16_000, 1), (Faster, 16_667, 1), (Faster, 20_000, 1),
    ];
    for (sp, period, ticks) in cases {
        let gaps = loop_gaps(sp, period, 400);
        assert!(gaps.len() > 10, "{sp:?}@{period}: only {} steps", gaps.len());
        assert!(gaps.iter().all(|&g| g == ticks * period), "{sp:?}@{period}: want {ticks} ticks, gaps {:?}", &gaps[..gaps.len().min(8)]);
    }
}

/// The per-step field advance uses ACTUAL elapsed time, so it never exceeds
/// the old Normal's 200 ms and the per-sweep advance never exceeds 3200 ms,
/// at any loop period; the debug interval instrument agrees with the gaps.
#[test]
fn the_field_advance_per_step_stays_small_and_the_interval_is_measured() {
    use crate::power::SaverSpeed;
    for sp in SaverSpeed::ALL {
        for period in [16_000u64, 16_667, 20_000] {
            let mut a = app(240, true);
            a.set_display_settings(DisplaySettings { saver_speed: sp, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Aurora));
            let mut now = enter(&mut a);
            assert_eq!(a.saver_step_interval(), crate::SaverStepInterval { last_us: 0, min_us: 0, max_us: 0 });
            let (mut f_prev, mut worst) = (a.saver.field_us, 0u64);
            let mut gaps = Vec::new();
            let mut last = now;
            for _ in 0..200 {
                now += period;
                a.tick(now);
                if a.dirty() && !a.render().damage.rects().is_empty() {
                    worst = worst.max((a.saver.field_us - f_prev) / 1000);
                    f_prev = a.saver.field_us;
                    gaps.push(now - last);
                    last = now;
                }
            }
            assert!(worst <= 200, "{sp:?}@{period}: {worst} ms of field per step");
            assert!(worst * 16 <= 3200, "{sp:?}@{period}: sweep");
            let iv = a.saver_step_interval();
            assert_eq!(u64::from(iv.last_us), *gaps.last().unwrap());
            assert_eq!(u64::from(iv.min_us), *gaps.iter().min().unwrap());
            assert_eq!(u64::from(iv.max_us), *gaps.iter().max().unwrap());
        }
    }
}
