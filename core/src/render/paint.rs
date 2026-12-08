//! The paint primitives on [`Canvas`] (bead `pico-link-isko.7`; design
//! `.planning/design/2026-12-08-field-impl.md` section 4.2): rounded
//! rectangles, strokes, icons and images, all clipped, all blending against
//! what the compositor would show behind a key pixel.
//!
//! Anti-aliased painting is not idempotent: paint only onto pixels cleared in
//! the same frame (the damage pass's clip guarantees it).

// Coordinates and colour channels: x, y, w, h, r, g, b are the clear names.
#![allow(clippy::many_single_char_names)]

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::backdrop::{unkey, Compositor, Ground, Lift, Rgb8, KEY_FIELD};
use super::canvas::Canvas;
use super::text::{blend565, Anchor, BlendTarget, Icon, Ink};

/// What a shape is filled with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// A colour at an opacity.
    Ink(Ink),
    /// A raised surface of the ground.
    Lift(Lift),
}

/// Samples per pixel of a rounded corner (4x4).
const FULL: u32 = 16;

/// A rounded rectangle in 1/16 px, relative to the painted rect's top left.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    r: i32,
}

impl Shape {
    pub(super) fn new(size: Size, radius_16: u16) -> Self {
        let (x1, y1) = (size.width as i32 * 16, size.height as i32 * 16);
        Self { x0: 0, y0: 0, x1, y1, r: i32::from(radius_16).min(x1 / 2).min(y1 / 2) }
    }

    /// The shape `by` inside this one.
    pub(super) fn inset(self, by: i32) -> Self {
        Self { x0: self.x0 + by, y0: self.y0 + by, x1: self.x1 - by, y1: self.y1 - by, r: (self.r - by).max(0) }
    }

    fn holds(&self, x: i32, y: i32) -> bool {
        if x < self.x0 || x >= self.x1 || y < self.y0 || y >= self.y1 {
            return false;
        }
        let dx = (self.x0 + self.r - x).max(x - (self.x1 - self.r)).max(0);
        let dy = (self.y0 + self.r - y).max(y - (self.y1 - self.r)).max(0);
        dx * dx + dy * dy <= self.r * self.r
    }

    /// How many of pixel (`px`, `py`)'s samples are inside this shape and
    /// outside `hole`.
    pub(super) fn coverage(&self, px: i32, py: i32, hole: Option<&Shape>) -> u32 {
        let mut n = 0;
        for j in 0..4 {
            for i in 0..4 {
                let (x, y) = (px * 16 + 4 * i + 2, py * 16 + 4 * j + 2);
                n += u32::from(self.holds(x, y) && !hole.is_some_and(|h| h.holds(x, y)));
            }
        }
        n
    }
}

/// The 8-bit colour of an RGB565 value, by bit replication.
fn widen(v: u16) -> Rgb8 {
    let (r, g, b) = (v >> 11, (v >> 5) & 0x3F, v & 0x1F);
    #[allow(clippy::cast_possible_truncation)] // each is at most 255.
    let out = [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8];
    out
}

/// `ink` at `alpha` over the pixel `slot` at (`x`, `y`).
fn blend_over(comp: &Compositor<'_>, slot: &mut u16, x: u32, y: u32, rgb: Rgb8, alpha: u8) {
    // A fully opaque source does not depend on what is behind it.
    let dst = if alpha == u8::MAX { 0 } else { comp.sample565(x, y, *slot) };
    *slot = blend565(dst, rgb, alpha);
}

/// Paints `coverage` (of [`FULL`]) of one pixel.
fn paint_pixel(comp: &Compositor<'_>, slot: &mut u16, x: u32, y: u32, paint: Paint, coverage: u32) {
    if coverage == 0 {
        return;
    }
    match paint {
        Paint::Ink(ink) => {
            #[allow(clippy::cast_possible_truncation)] // at most 255.
            let alpha = ((coverage * u32::from(ink.alpha) + FULL / 2) / FULL) as u8;
            if alpha != 0 {
                blend_over(comp, slot, x, y, ink.rgb, alpha);
            }
        }
        Paint::Lift(lift) => {
            // Only bare field takes a lift key: lifts never stack.
            let on_field = *slot == KEY_FIELD && matches!(comp.backdrop.ground(), Ground::Field(_));
            if coverage == FULL && on_field {
                *slot = lift.key();
                return;
            }
            let base = comp.sample565(x, y, *slot);
            let raised = if on_field { comp.sample565(x, y, lift.key()) } else { lift.over(base) };
            *slot = if coverage == FULL {
                raised
            } else {
                #[allow(clippy::cast_possible_truncation)] // below 255.
                let alpha = (coverage * 255 / FULL) as u8;
                blend565(base, widen(raised), alpha)
            };
        }
    }
}

impl<'a> Canvas<'a> {
    /// The cover thumbnail of the backdrop, if it carries one: row-major,
    /// [`THUMB_SIDE`](super::backdrop::THUMB_SIDE) square. Borrowed from the
    /// backdrop, not the canvas, so it can be passed to [`Self::image565`].
    #[must_use]
    pub fn thumbnail(&self) -> Option<&'a [u16]> {
        self.comp.backdrop.thumbnail()
    }
}

impl Canvas<'_> {
    /// The accent of the backdrop under this canvas.
    #[must_use]
    pub fn accent(&self) -> Rgb8 {
        self.comp.backdrop.accent()
    }

    /// Calls `f` for every clipped pixel of `r` with its slot and its position
    /// inside `r`. With `edge`, rows further than `edge` from the top and
    /// bottom visit only the columns within `edge` of the sides.
    fn for_pixels(&mut self, r: Rectangle, edge: Option<i32>, mut f: impl FnMut(&Compositor<'_>, &mut u16, Point, Point)) {
        let (w, h) = (r.size.width as i32, r.size.height as i32);
        let stride = self.fb.width() as usize;
        let comp = self.comp;
        let clip = self.clip;
        let px = self.fb.as_raw_u16_mut();
        for band in clip.rects() {
            let area = r.intersection(band);
            let Some(last) = area.bottom_right() else { continue };
            for y in area.top_left.y..=last.y {
                let ly = y - r.top_left.y;
                let hollow = edge.filter(|&e| ly >= e && ly < h - e);
                let mut x = area.top_left.x;
                while x <= last.x {
                    let lx = x - r.top_left.x;
                    if let Some(e) = hollow {
                        if lx >= e && lx < w - e {
                            x = r.top_left.x + w - e;
                            continue;
                        }
                    }
                    // The clip is inside the framebuffer, so both are valid.
                    f(comp, &mut px[y as usize * stride + x as usize], Point::new(x, y), Point::new(lx, ly));
                    x += 1;
                }
            }
        }
    }

    /// Fills the rounded rectangle `r` (`radius_16` in 1/16 px).
    pub fn fill_rrect(&mut self, r: Rectangle, radius_16: u16, paint: Paint) {
        let shape = Shape::new(r.size, radius_16);
        let corner = (shape.r + 15) / 16;
        let (w, h) = (r.size.width as i32, r.size.height as i32);
        self.for_pixels(r, None, |comp, slot, at, local| {
            let in_corner = (local.x < corner || local.x >= w - corner) && (local.y < corner || local.y >= h - corner);
            let coverage = if in_corner { shape.coverage(local.x, local.y, None) } else { FULL };
            paint_pixel(comp, slot, at.x as u32, at.y as u32, paint, coverage);
        });
    }

    /// Strokes the inside edge of the rounded rectangle `r`, `width_16` (1/16
    /// px) wide.
    pub fn stroke_rrect(&mut self, r: Rectangle, radius_16: u16, width_16: u16, ink: Ink) {
        let outer = Shape::new(r.size, radius_16);
        let hole = outer.inset(i32::from(width_16));
        let edge = (outer.r.max(i32::from(width_16)) + 15) / 16;
        self.for_pixels(r, Some(edge), |comp, slot, at, local| {
            let coverage = outer.coverage(local.x, local.y, Some(&hole));
            paint_pixel(comp, slot, at.x as u32, at.y as u32, Paint::Ink(ink), coverage);
        });
    }

    /// Draws an icon. [`Anchor::LeftBaseline`] puts the icon's own origin (see
    /// [`Icon`]) at `at`; the centre and right anchors place its ink box
    /// horizontally against `at.x`, and [`Anchor::CenterMiddle`] centres the
    /// ink box on `at`.
    pub fn icon(&mut self, glyph: Icon, at: Point, anchor: Anchor, ink: Ink) {
        let Some(g) = glyph.glyph() else { return };
        let (x_off, y_off) = (i32::from(g.x_off), i32::from(g.y_off));
        let (w, h) = (i32::from(g.width), i32::from(g.height));
        let origin = match anchor {
            Anchor::LeftBaseline => at,
            Anchor::CenterBaseline => Point::new(at.x - x_off - w / 2, at.y),
            Anchor::RightBaseline => Point::new(at.x - x_off - w, at.y),
            Anchor::CenterMiddle => Point::new(at.x - x_off - w / 2, at.y - y_off - h / 2),
        };
        glyph.draw(self, origin, ink);
    }

    /// Draws an `r.size` image of row-major RGB565 pixels with rounded
    /// corners. Does nothing if `px` is not exactly that size.
    pub fn image565(&mut self, r: Rectangle, px: &[u16], radius_16: u16) {
        let (w, h) = (r.size.width as i32, r.size.height as i32);
        if px.len() != r.size.width as usize * r.size.height as usize {
            return;
        }
        let shape = Shape::new(r.size, radius_16);
        let corner = (shape.r + 15) / 16;
        self.for_pixels(r, None, |comp, slot, at, local| {
            let source = unkey(px[(local.y * w + local.x) as usize]);
            let in_corner = (local.x < corner || local.x >= w - corner) && (local.y < corner || local.y >= h - corner);
            let coverage = if in_corner { shape.coverage(local.x, local.y, None) } else { FULL };
            if coverage == FULL {
                *slot = source;
            } else if coverage != 0 {
                #[allow(clippy::cast_possible_truncation)] // below 255.
                let alpha = (coverage * 255 / FULL) as u8;
                blend_over(comp, slot, at.x as u32, at.y as u32, widen(source), alpha);
            }
        });
    }
}

/// Text and icons on a canvas: clipped, and blended against what the
/// compositor would show behind a key pixel.
impl BlendTarget for Canvas<'_> {
    fn blend(&mut self, x: i32, y: i32, rgb: Rgb8, alpha: u8) {
        if !self.clip.contains(Point::new(x, y)) {
            return;
        }
        let stride = self.fb.width() as usize;
        let slot = &mut self.fb.as_raw_u16_mut()[y as usize * stride + x as usize];
        blend_over(self.comp, slot, x as u32, y as u32, rgb, alpha);
    }

    fn needs(&self, r: Rectangle) -> bool {
        Canvas::needs(self, r)
    }
}

#[cfg(test)]
mod tests;
