//! The aurora screensaver's render path (bead `pico-link-sube.7`; design
//! `.planning/design/2026-12-10-aurora-screensaver.md` sec 2 and 5).
//!
//! While the saver is active the app's backdrop IS the aurora field (an
//! [`SplineField`] whose node rows are rewritten a pair per step), so every
//! blit-time consumer (`compose_rows666`, `compose_frame`, `backdrop()`)
//! reads it with no saver case. The framebuffer holds only [`KEY_FIELD`]
//! (the 565 path resolves it in place, band by band).
//!
//! Seam-free: a panel row reads three adjacent node rows (8 px apart), so node
//! row `k` reaches rows `8k-16..8k+8`; rewriting the pair `2p`, `2p+1` and
//! repainting rows `16p-16..16p+16` leaves the panel equal to a full compose of
//! the current nodes.

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::app::{App, RenderOutput};
use crate::platform::Instant;
use crate::power::SaverSpeed;
use core::time::Duration;
use crate::render::spline_field::SplineField;
use crate::render::aurora;
use crate::render::backdrop::{Backdrop, Compositor, Resolve, HOUSE_ACCENT, KEY_FIELD};
use crate::render::damage::Damage;
use crate::render::paint_key::PaintKey;

/// Panel rows per node-row pair (two node rows, 8 px apart).
const CELL: u32 = 16;
const SEED_AURORA: u64 = 82;

/// Bookkeeping of the saver; the field itself lives in `App::backdrop`.
pub(super) struct SaverState {
    active: bool,
    /// The entry frame (whole panel) has been drawn.
    entered: bool,
    /// The field clock in microseconds: wall time since the saver started,
    /// scaled by the Speed setting as it accrues (so a mid-run change never
    /// jumps the field). `0` at entry.
    field_us: u64,
    /// `now_us` of the last drawn frame (entry or step).
    last_us: u64,
    /// Steps taken since entry.
    step: u32,
    /// The field clock where the last aurora stopped (already speed-scaled),
    /// so the next one resumes there. RAM only; `None` until the first stop.
    resume_us: Option<u64>,
    /// Measured step intervals since entry (debug instrument, sube.21):
    /// last, min, max in microseconds; `min` is `u32::MAX` until two steps.
    ivl_last_us: u32,
    ivl_min_us: u32,
    ivl_max_us: u32,
}

/// The aurora's measured step interval (`last`/`min`/`max`, microseconds)
/// since the saver was entered; all zero before the first step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaverStepInterval {
    pub last_us: u32,
    pub min_us: u32,
    pub max_us: u32,
}

impl SaverState {
    pub(super) const fn new() -> Self {
        Self { active: false, entered: false, field_us: 0, last_us: 0, step: 0, resume_us: None, ivl_last_us: 0, ivl_min_us: u32::MAX, ivl_max_us: 0 }
    }

    fn note_interval(&mut self, dt_us: u64) {
        let dt = u32::try_from(dt_us).unwrap_or(u32::MAX);
        self.ivl_last_us = dt;
        self.ivl_min_us = self.ivl_min_us.min(dt);
        self.ivl_max_us = self.ivl_max_us.max(dt);
    }

    pub(super) const fn active(&self) -> bool {
        self.active
    }

    /// The next entry frame must repaint everything.
    pub(super) fn forget_frame(&mut self) {
        self.entered = false;
    }
}

/// A step is taken up to this early. The firmware loop ticks every ~16 ms, so
/// without it a 33 ms (50 ms, 100 ms) step lands on the tick after. The clock
/// advances by the actual elapsed time, so being early costs nothing in speed.
/// The SAME slack must be applied where the step is requested
/// (`next_redraw_at`, which `tick` compares without slack): sube.21 found it
/// applied only in `render_saver`, so a tick inside the slack window never set
/// `dirty` and the step slipped a whole tick (100 -> 112 ms, 33 -> 48 ms).
const STEP_SLACK_US: u64 = 4000;

/// Advances the field clock by `dt_us` of wall time at `speed`. All the cost
/// of Speed is this multiply, once per step.
fn advance_field_us(field_us: u64, dt_us: u64, speed: SaverSpeed) -> u64 {
    field_us.wrapping_add(dt_us.wrapping_mul(u64::from(speed.multiplier())))
}

/// The `t_ms` the node rows are generated at (wraps after ~49 days of field
/// time, as the phase arithmetic in `aurora` does).
fn field_t_ms(field_us: u64) -> u32 {
    (field_us / 1000) as u32
}

/// The first aurora after boot starts at a pseudo-random field-clock offset
/// below one hour (well under the `u32` ms wrap), derived from `seed`.
/// Seed `0` means "no offset" (goldens, tests).
fn first_offset_us(seed: u64) -> u64 {
    if seed == 0 {
        return 0;
    }
    // splitmix64 finaliser.
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z % 3_600_000) * 1000
}

/// Node rows are visited in a fixed permutation (stride 7 mod rows, so no
/// visible top-down sweep). Falls back to the nearest stride coprime with
/// `rows` so it is always a permutation.
fn node_row(step: u32, rows: usize) -> usize {
    if rows == 0 {
        return 0; // no field (backdrop current stops being one): nothing to step
    }
    fn gcd(a: usize, b: usize) -> usize {
        if b == 0 {
            a
        } else {
            gcd(b, a % b)
        }
    }
    let stride = (1..=7).rev().find(|&s| gcd(s, rows) == 1).unwrap_or(1);
    (step as usize * stride) % rows
}

/// Regenerates node row `k` at `t_ms`: node (`j`, `k`) sits at panel
/// `x = 16j - 8`, `y = 8k - 4`, in 1/256 of 16 px.
fn fill_row(field: &mut SplineField, k: usize, t_ms: u32, rows16: u32) {
    let (cols, _) = field.grid();
    let y_q8 = 128 * k as i32 - 64;
    field.set_node_row(k, (0..cols as i32).map(|j| aurora::node_q8(256 * j - 128, y_q8, rows16, t_ms)));
}

impl App {
    /// Tells the app whether the aurora owns the panel (`IdlePolicy::saver_active`,
    /// via `idle_frame`). Entering builds the field and forces a whole-panel
    /// entry frame; leaving drops it and forces the navigator's full repaint
    /// (the framebuffer holds only keys, whatever the face that follows).
    pub fn set_saver(&mut self, active: bool) {
        self.set_saver_seeded(active, 0);
    }

    /// [`Self::set_saver`] with the entropy for the first start after boot
    /// (the platform clock in production, a literal in tests; `0` = start at
    /// field time 0). Later starts resume where the last aurora stopped.
    pub fn set_saver_seeded(&mut self, active: bool, seed: u64) {
        if active == self.saver.active() {
            return;
        }
        if self.saver.active {
            self.saver.resume_us = Some(self.saver.field_us);
        }
        self.saver.active = active;
        self.saver.forget_frame();
        self.idle_view_keys = None;
        self.backdrop.forget_frame();
        self.dirty = true;
        if active {
            let (w, h) = (self.framebuffer.width(), self.framebuffer.height());
            let key = [w, h].into_iter().fold(PaintKey::of(SEED_AURORA), |k, v| k.fold(u64::from(v)));
            let start_us = self.saver.resume_us.unwrap_or_else(|| first_offset_us(seed));
            let mut field = SplineField::blank(w, h, key, HOUSE_ACCENT);
            let (_, rows) = field.grid();
            for k in 0..rows {
                fill_row(&mut field, k, field_t_ms(start_us), h / 16 + 1);
            }
            self.backdrop.set_current(Backdrop::spline(field));
            self.saver.field_us = start_us;
            self.saver.last_us = self.now_us;
            self.saver.step = 0;
            self.saver.ivl_last_us = 0;
            self.saver.ivl_min_us = u32::MAX;
            self.saver.ivl_max_us = 0;
        } else {
            self.backdrop.reset_current();
            self.navigator.force_full_damage();
        }
    }

    /// Whether the aurora owns the panel.
    #[must_use]
    pub fn saver_active(&self) -> bool {
        self.saver.active()
    }

    /// The measured aurora step interval since entry (debug instrument).
    #[must_use]
    pub fn saver_step_interval(&self) -> SaverStepInterval {
        let s = &self.saver;
        SaverStepInterval { last_us: s.ivl_last_us, min_us: if s.ivl_min_us == u32::MAX { 0 } else { s.ivl_min_us }, max_us: s.ivl_max_us }
    }

    pub(super) fn render_saver(&mut self) -> RenderOutput<'_> {
        self.xfade_leave();
        let (w, h) = (self.framebuffer.width(), self.framebuffer.height());
        let speed = self.display_settings.borrow().current.saver_speed;
        let step_us = u64::from(speed.step_ms()) * 1000;
        let mut damage = Damage::none();
        let whole = Rectangle::new(Point::zero(), Size::new(w, h));
        if !self.saver.entered {
            self.saver.entered = true;
            self.saver.last_us = self.now_us;
            self.framebuffer.as_raw_u16_mut().fill(KEY_FIELD);
            self.compose_saver_rows(0, h);
            damage.push(whole);
        } else if self.now_us + STEP_SLACK_US >= self.saver.last_us + step_us {
            self.saver.note_interval(self.now_us - self.saver.last_us);
            self.saver.field_us = advance_field_us(self.saver.field_us, self.now_us - self.saver.last_us, speed);
            self.saver.last_us = self.now_us;
            let t_ms = field_t_ms(self.saver.field_us);
            let rows = self.backdrop.spline().map_or(0, |f| f.grid().1);
            let pairs = rows.div_ceil(2);
            let p = node_row(self.saver.step, pairs);
            self.saver.step = self.saver.step.wrapping_add(1);
            if let Some(field) = self.backdrop.spline_mut() {
                for k in [2 * p, 2 * p + 1] {
                    fill_row(field, k, t_ms, h / 16 + 1);
                }
            }
            let edge = p as u32 * CELL;
            let (y0, y1) = (edge.saturating_sub(CELL), (edge + CELL).min(h));
            if rows > 0 && y1 > y0 {
                let band = &mut self.framebuffer.as_raw_u16_mut()[(y0 * w) as usize..(y1 * w) as usize];
                band.fill(KEY_FIELD);
                self.compose_saver_rows(y0, y1);
                damage.push(Rectangle::new(Point::new(0, y0 as i32), Size::new(w, y1 - y0)));
            }
        }
        if !damage.rects().is_empty() {
            let mut sink = self.row_sink.take();
            if let Some(sink) = sink.as_deref_mut() {
                sink.open(&crate::render::finality::FrameOpen {
                    damage: &damage,
                    #[cfg(any(test, feature = "chase"))]
                    compose: None,
                });
            }
            self.close_frame(&mut sink, &damage);
            self.row_sink = sink;
        }
        // Due STEP_SLACK_US early, matching the render-side test above.
        self.next_redraw_at = Some(Instant::from_micros(self.saver.last_us + step_us.saturating_sub(STEP_SLACK_US)));
        self.dirty = false;
        RenderOutput { framebuffer: &self.framebuffer, damage }
    }

    /// Resolves rows `y0..y1` (keys) of the framebuffer: in place on a 565
    /// panel; on an 18-bit panel the blit-time compositor does it, so only
    /// the pending marker is set.
    fn compose_saver_rows(&mut self, y0: u32, y1: u32) {
        let w = self.framebuffer.width();
        self.backdrop.set_idle_frame(self.panel_art666, None);
        if !self.panel_art666 {
            let compositor = Compositor { backdrop: self.backdrop.current(), art: None, resolve: Resolve::InPlace };
            compositor.compose_565(self.framebuffer.as_raw_u16_mut(), w, y0, y1);
        }
    }
}

#[cfg(test)]
#[path = "saver_tests.rs"]
mod tests;

#[cfg(test)]
mod speed_tests {
    use super::*;
    use crate::render::aurora::{node_q8, AURORA_MAX_STEP, SWEEP_MS};

    #[test]
    fn first_offset_is_seeded_and_under_an_hour() {
        assert_eq!(first_offset_us(0), 0);
        let offs: alloc::vec::Vec<u64> = (1..50).map(first_offset_us).collect();
        assert!(offs.iter().all(|&o| o < 3_600_000_000));
        assert!(offs.windows(2).all(|w| w[0] != w[1]));
        assert_eq!(first_offset_us(7), first_offset_us(7));
    }

    #[test]
    fn the_field_clock_runs_at_the_multiplier() {
        for sp in SaverSpeed::ALL {
            let step_us = u64::from(sp.step_ms()) * 1000;
            let us = (0..100).fold(0, |t, _| advance_field_us(t, step_us, sp));
            assert_eq!(field_t_ms(us), 100 * sp.step_ms() * sp.multiplier(), "{sp:?}");
        }
        assert_eq!(SaverSpeed::Faster.multiplier(), SaverSpeed::MAX_MULTIPLIER);
    }

    /// Worst node-channel change over `field_ms` of field time, sampled on a
    /// fixed 100 ms FIELD grid for ten minutes (independent of Speed, so the
    /// same field advance always sees the same windows).
    fn worst_slew(field_ms: u32) -> u32 {
        let (cols, rows) = (22i32, 32i32);
        let mut worst = 0u32;
        let mut t0 = 0u32;
        while t0 < 600_000 {
            let t1 = t0 + field_ms;
            for k in 0..rows {
                for j in 0..cols {
                    let (x, y) = (256 * j - 128, 128 * k - 64);
                    let (a, b) = (node_q8(x, y, 16, t0), node_q8(x, y, 16, t1));
                    for ch in 0..3 {
                        worst = worst.max(u32::from(a[ch]).abs_diff(u32::from(b[ch])));
                    }
                }
            }
            t0 += 100;
        }
        worst
    }

    /// The slew bound is a seam guard: the largest change of any node channel
    /// over one sweep (the lag between a refreshed band and its stale
    /// neighbour). It was tuned at 1x (`SWEEP_MS` of field per sweep); at a
    /// sweep that advances `F` ms of field the guard scales to
    /// `F / SWEEP_MS * AURORA_MAX_STEP`. Re-checked in sube.21 against the
    /// OBSERVED pre-fix cadences too (Normal 112 ms, Faster 48 ms steps), and
    /// for the shipped cadences plus an 8x/16 ms candidate.
    #[test]
    fn slew_per_sweep_stays_within_the_scaled_bound_at_every_speed() {
        // (label, field ms advanced per sweep)
        let mut cases: alloc::vec::Vec<(alloc::string::String, u32)> =
            SaverSpeed::ALL.iter().map(|sp| (alloc::format!("{sp:?}"), sp.sweep_ms() * sp.multiplier())).collect();
        cases.push(("old Normal observed (112 ms, 2x)".into(), 16 * 112 * 2));
        cases.push(("old Faster observed (48 ms, 6x)".into(), 16 * 48 * 6));
        cases.push(("8x at 16 ms (candidate)".into(), 16 * 16 * 8));
        for (label, f) in cases {
            // Never below the tuned 1x bound: the sup is not linear below it.
            let bound = AURORA_MAX_STEP * f.max(SWEEP_MS) / SWEEP_MS;
            let worst = worst_slew(f);
            eprintln!("slew {label}: field/sweep {f} ms, worst {worst} of bound {bound}");
            if label.starts_with("old Faster") {
                // The sube.20 bound did not hold at the cadence the device actually ran.
                continue;
            }
            assert!(worst > 0, "{label}");
            assert!(worst <= bound, "{label}: worst {worst} > {bound}");
        }
        // Shipped speeds never exceed the old Normal design's sweep (3200 ms of field).
        for sp in SaverSpeed::ALL {
            assert!(sp.sweep_ms() * sp.multiplier() <= 3200, "{sp:?}");
        }
    }
}
