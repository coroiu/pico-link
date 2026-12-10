//! The aurora screensaver's render path (bead `pico-link-sube.7`; design
//! `.planning/design/2026-12-10-aurora-screensaver.md` sec 2 and 5).
//!
//! While the saver is active the app's backdrop IS the aurora field (an
//! [`ArtField`] whose nodes are rewritten one row per step), so every
//! blit-time consumer (`compose_rows666`, `compose_frame`, `backdrop()`)
//! reads it with no saver case. The framebuffer holds only [`KEY_FIELD`]
//! (the 565 path resolves it in place, band by band).
//!
//! Seam-free: a 16-row cell reads only the two node rows bounding it, so
//! rewriting node row `j` and repainting rows `16*(j-1)..16*(j+1)` leaves
//! the panel equal to a full compose of the current nodes.

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::app::{App, RenderOutput};
use crate::platform::Instant;
use core::time::Duration;
use crate::render::art_field::ArtField;
use crate::render::aurora::{self, AURORA_STEP_MS};
use crate::render::backdrop::{Backdrop, Compositor, Resolve, HOUSE_ACCENT, KEY_FIELD};
use crate::render::damage::Damage;
use crate::render::paint_key::PaintKey;

/// Cell edge of the node grid (`ArtField`'s `CELL`).
const CELL: u32 = 16;
const SEED_AURORA: u64 = 82;

/// Bookkeeping of the saver; the field itself lives in `App::backdrop`.
pub(super) struct SaverState {
    active: bool,
    /// The entry frame (whole panel) has been drawn.
    entered: bool,
    /// `now_us` when the saver started: `t = 0` of the field.
    start_us: u64,
    /// `now_us` of the last drawn frame (entry or step).
    last_us: u64,
    /// Steps taken since entry.
    step: u32,
}

impl SaverState {
    pub(super) const fn new() -> Self {
        Self { active: false, entered: false, start_us: 0, last_us: 0, step: 0 }
    }

    pub(super) const fn active(&self) -> bool {
        self.active
    }

    /// The next entry frame must repaint everything.
    pub(super) fn forget_frame(&mut self) {
        self.entered = false;
    }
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

fn fill_row(field: &mut ArtField, ny: usize, t_ms: u32) {
    let (cols, rows) = field.grid();
    let (c, r) = (cols as u32, rows as u32);
    field.set_node_row(ny, (0..c).map(|nx| aurora::node(nx, ny as u32, c, r, t_ms)));
}

impl App {
    /// Tells the app whether the aurora owns the panel (`IdlePolicy::saver_active`,
    /// via `idle_frame`). Entering builds the field and forces a whole-panel
    /// entry frame; leaving drops it and forces the navigator's full repaint
    /// (the framebuffer holds only keys, whatever the face that follows).
    pub fn set_saver(&mut self, active: bool) {
        if active == self.saver.active() {
            return;
        }
        self.saver.active = active;
        self.saver.forget_frame();
        self.idle_view_keys = None;
        self.backdrop.forget_frame();
        self.dirty = true;
        if active {
            let (w, h) = (self.framebuffer.width(), self.framebuffer.height());
            let key = [w, h].into_iter().fold(PaintKey::of(SEED_AURORA), |k, v| k.fold(u64::from(v)));
            let mut field = ArtField::blank(w, h, key, HOUSE_ACCENT);
            let (_, rows) = field.grid();
            for ny in 0..rows {
                fill_row(&mut field, ny, 0);
            }
            self.backdrop.set_current(Backdrop::field(field));
            self.saver.start_us = self.now_us;
            self.saver.last_us = self.now_us;
            self.saver.step = 0;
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

    pub(super) fn render_saver(&mut self) -> RenderOutput<'_> {
        let (w, h) = (self.framebuffer.width(), self.framebuffer.height());
        let step = Duration::from_millis(u64::from(AURORA_STEP_MS));
        let mut damage = Damage::none();
        let whole = Rectangle::new(Point::zero(), Size::new(w, h));
        if !self.saver.entered {
            self.saver.entered = true;
            self.saver.last_us = self.now_us;
            self.framebuffer.as_raw_u16_mut().fill(KEY_FIELD);
            self.compose_saver_rows(0, h);
            damage.push(whole);
        } else if self.now_us >= self.saver.last_us + u64::from(AURORA_STEP_MS) * 1000 {
            self.saver.last_us = self.now_us;
            let t_ms = u32::try_from((self.now_us - self.saver.start_us) / 1000).unwrap_or(u32::MAX);
            let rows = self.backdrop.field().map_or(0, |f| f.grid().1);
            let ny = node_row(self.saver.step, rows);
            self.saver.step = self.saver.step.wrapping_add(1);
            if let Some(field) = self.backdrop.field_mut() {
                fill_row(field, ny, t_ms);
            }
            let edge = ny as u32 * CELL;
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
        self.next_redraw_at = Some(Instant::from_micros(self.saver.last_us) + step);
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
