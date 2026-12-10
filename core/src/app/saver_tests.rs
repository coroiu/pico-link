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
                assert_eq!(app.next_redraw_at, Some(Instant::from_micros(now + STEP_US)));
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
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    assert_eq!(app.current_screen_title(), "Brightness");
}

#[test]
fn idle_frame_drives_the_saver_and_resolves_the_brightness_preview_against_the_type() {
    use crate::run::{idle_frame, IdlePolicy};
    let timeout = core::time::Duration::from_secs(60);
    let t = |ms: u64| Instant::from_micros(ms * 1000);
    for (mode, auto_permille) in [(ScreensaverMode::Aurora, 400), (ScreensaverMode::Dim, 100)] {
        let mut app = app(240, false);
        app.set_display_settings(DisplaySettings { mode, timeout: ScreensaverTimeout::Min1, ..DisplaySettings::default() });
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
