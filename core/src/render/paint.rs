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

use super::backdrop::{unkey, Compositor, Ground, Lift, Resolve, Rgb8, KEY_FIELD};
use super::canvas::Canvas;
use super::text::atlas::Glyph;
use super::text::{blend565, coverage_alpha, Anchor, BlendTarget, Icon, Ink};

/// What a shape is filled with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// A colour at an opacity.
    Ink(Ink),
    /// A raised surface of the ground.
    Lift(Lift),
    /// An opaque raised surface: always the ground under it, lifted, whatever
    /// the slot holds (art, ink or another lift). For a pill that must read
    /// the same on every ground, path and layout.
    Surface(Lift),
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

    #[cfg_attr(feature = "sram-compose", inline(always))]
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

    /// [`Self::coverage`] for core 1's compose kernels: its own copy in SRAM under
    /// its own symbol, so core 0's painter keeps calling the flash one and nothing
    /// core 0 runs moves (bead `pico-link-naq0`: placing `coverage` itself in SRAM
    /// moved a core-0 hot function and cost render time).
    #[cfg(feature = "sram-compose")]
    #[inline(never)]
    #[link_section = ".time_critical.pl_c1c_k"]
    pub(super) fn coverage_c1(&self, px: i32, py: i32, hole: Option<&Shape>) -> u32 {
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

/// The widest corner, in px, that [`Corner`] can tabulate.
const MAX_CORNER: i32 = 16;
const TABLE: usize = MAX_CORNER as usize + 1;

/// The distance in pixels of `at` from the nearer end of a run of `len`.
fn fold(at: i32, len: i32) -> i32 {
    at.min(len - 1 - at)
}

/// The coverage of one corner quadrant, computed once per paint call and
/// mirrored to the other three: the sample grid is symmetric within a pixel.
struct Corner([[u8; TABLE]; TABLE]);

impl Corner {
    /// Entries `0..side` in both axes.
    fn new(shape: &Shape, hole: Option<&Shape>, side: i32) -> Self {
        let mut table = [[0; TABLE]; TABLE];
        for (v, row) in (0..side).zip(table.iter_mut()) {
            for (u, slot) in (0..side).zip(row.iter_mut()) {
                #[allow(clippy::cast_possible_truncation)] // at most FULL.
                let n = shape.coverage(u, v, hole) as u8;
                *slot = n;
            }
        }
        Self(table)
    }

    fn get(&self, u: i32, v: i32) -> u32 {
        u32::from(self.0[v as usize][u as usize])
    }
}

/// The coverage of every pixel of a filled rounded rectangle.
struct Filled {
    shape: Shape,
    w: i32,
    h: i32,
    /// Side of the corner squares, in px; only they are partly covered.
    corner: i32,
    /// `None` for a corner too large to tabulate.
    table: Option<Corner>,
}

impl Filled {
    fn new(size: Size, radius_16: u16) -> Self {
        let shape = Shape::new(size, radius_16);
        let corner = (shape.r + 15) / 16;
        let table = (corner <= MAX_CORNER).then(|| Corner::new(&shape, None, corner));
        Self { shape, w: size.width as i32, h: size.height as i32, corner, table }
    }

    fn at(&self, x: i32, y: i32) -> u32 {
        let (u, v) = (fold(x, self.w), fold(y, self.h));
        if u >= self.corner || v >= self.corner {
            return FULL;
        }
        match &self.table {
            Some(table) => table.get(u, v),
            None => self.shape.coverage(x, y, None),
        }
    }
}

/// The coverage of every pixel of a stroked rounded rectangle.
struct Stroked {
    outer: Shape,
    hole: Shape,
    w: i32,
    h: i32,
    /// Side of the corner squares, in px.
    edge: i32,
    /// Rows or columns of a straight side that the stroke reaches.
    thick: i32,
    /// Entries `0..edge` are the corner; entry `edge` is the straight side,
    /// whose pixels are all alike along its length. `None` when too large to
    /// tabulate, or when the width puts samples exactly on the hole's edge,
    /// which is half open and so does not mirror.
    table: Option<Corner>,
}

impl Stroked {
    fn new(size: Size, radius_16: u16, width_16: u16) -> Self {
        let width = i32::from(width_16);
        let outer = Shape::new(size, radius_16);
        let hole = outer.inset(width);
        let edge = (outer.r.max(width) + 15) / 16;
        // Samples sit at 2, 6, 10 and 14 sixteenths of a pixel.
        let mirrors = width % 4 != 2;
        let table = (edge <= MAX_CORNER && mirrors).then(|| Corner::new(&outer, Some(&hole), edge + 1));
        Self { outer, hole, w: size.width as i32, h: size.height as i32, edge, thick: (width + 15) / 16, table }
    }

    fn at(&self, x: i32, y: i32) -> u32 {
        match &self.table {
            Some(table) => table.get(fold(x, self.w).min(self.edge), fold(y, self.h).min(self.edge)),
            None => self.outer.coverage(x, y, Some(&self.hole)),
        }
    }

    /// The columns of row `y` that the stroke cannot reach.
    fn hollow(&self, y: i32) -> Option<(i32, i32)> {
        let v = fold(y, self.h);
        let inset = if v >= self.edge {
            // Beside a straight side only the stroke itself is covered.
            if self.table.is_some() { self.thick } else { self.edge }
        } else if self.table.is_some() && v >= self.thick {
            // Below the top (or above the bottom) side, between the corners.
            self.edge
        } else {
            return None;
        };
        Some((inset, self.w - inset))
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
    let dst = match comp.resolve {
        Resolve::InPlace => *slot,
        // A fully opaque source does not depend on what is behind it.
        Resolve::Keys if alpha == u8::MAX => 0,
        Resolve::Keys => comp.sample565(x, y, *slot),
    };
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
            // Only bare field is lifted at the field's precision, or takes a
            // lift key: lifts never stack.
            let field = matches!(comp.backdrop.ground(), Ground::Field(_));
            let (base, on_field) = match comp.resolve {
                Resolve::InPlace => (*slot, field && *slot == comp.ground565(x, y, KEY_FIELD)),
                Resolve::Keys => {
                    let on_field = field && *slot == KEY_FIELD;
                    if coverage == FULL && on_field {
                        *slot = lift.key();
                        return;
                    }
                    (comp.sample565(x, y, *slot), on_field)
                }
            };
            let raised = if on_field { comp.ground565(x, y, lift.key()) } else { lift.over(base) };
            *slot = if coverage == FULL {
                raised
            } else {
                #[allow(clippy::cast_possible_truncation)] // below 255.
                let alpha = (coverage * 255 / FULL) as u8;
                blend565(base, widen(raised), alpha)
            };
        }
        Paint::Surface(lift) => {
            let field = matches!(comp.backdrop.ground(), Ground::Field(_));
            if coverage == FULL {
                // A lift key resolves to the lifted ground at blit time, never
                // to lifted art: the same pixel as the concrete value.
                *slot = if field && comp.resolve == Resolve::Keys { lift.key() } else { comp.ground565(x, y, lift.key()) };
                return;
            }
            let base = match comp.resolve {
                Resolve::InPlace => *slot,
                Resolve::Keys => comp.sample565(x, y, *slot),
            };
            #[allow(clippy::cast_possible_truncation)] // below 255.
            let alpha = (coverage * 255 / FULL) as u8;
            *slot = blend565(base, widen(comp.ground565(x, y, lift.key())), alpha);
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
    /// inside `r`. `hollow` gives, for a row inside `r`, a half-open range of
    /// its columns to skip.
    fn for_pixels(
        &mut self,
        r: Rectangle,
        hollow: impl Fn(i32) -> Option<(i32, i32)>,
        mut f: impl FnMut(&Compositor<'_>, &mut u16, Point, Point),
    ) {
        let stride = self.fb.width() as usize;
        let comp = self.comp;
        let clip = self.clip;
        let px = self.fb.as_raw_u16_mut();
        for band in clip.rects() {
            let area = r.intersection(band);
            let Some(last) = area.bottom_right() else { continue };
            for y in area.top_left.y..=last.y {
                let ly = y - r.top_left.y;
                let skip = hollow(ly);
                let mut x = area.top_left.x;
                while x <= last.x {
                    let lx = x - r.top_left.x;
                    if let Some((from, to)) = skip {
                        if lx >= from && lx < to {
                            x = r.top_left.x + to;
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
        if !self.needs(r) {
            return;
        }
        let shape = Filled::new(r.size, radius_16);
        match paint {
            Paint::Lift(lift) if self.comp.field_in_place() => self.lift_in_place(r, &shape, lift),
            Paint::Lift(_) | Paint::Surface(_) if self.comp.resolve == Resolve::Keys => self.fill_keys(r, &shape, paint),
            _ => self.fill_pixelwise(r, &shape, paint),
        }
    }

    /// The per-pixel fill: the reference every faster path must match.
    fn fill_pixelwise(&mut self, r: Rectangle, shape: &Filled, paint: Paint) {
        self.for_pixels(r, |_| None, |comp, slot, at, local| {
            paint_pixel(comp, slot, at.x as u32, at.y as u32, paint, shape.at(local.x, local.y));
        });
    }

    /// [`Self::fill_rrect`] always per pixel, for tests to compare against.
    #[cfg(test)]
    pub(super) fn fill_rrect_reference(&mut self, r: Rectangle, radius_16: u16, paint: Paint) {
        if !self.needs(r) {
            return;
        }
        let shape = Filled::new(r.size, radius_16);
        self.fill_pixelwise(r, &shape, paint);
    }

    /// A lift or surface fill over key pixels: the fully covered run of each
    /// row at once, the corner pixels one by one. Every run pixel is what
    /// [`paint_pixel`] writes at full coverage.
    fn fill_keys(&mut self, r: Rectangle, shape: &Filled, paint: Paint) {
        let comp = self.comp;
        let field = matches!(comp.backdrop.ground(), Ground::Field(_));
        // Without art a key resolves by its value alone on a flat ground.
        let pure = !field && comp.art.is_none();
        self.for_rows(r, |y, x0, x1, row| {
            let ly = y as i32 - r.top_left.y;
            let (from, to) = if fold(ly, shape.h) >= shape.corner { (0, shape.w) } else { (shape.corner, shape.w - shape.corner) };
            let from = (r.top_left.x + from).clamp(x0 as i32, x1 as i32) as u32;
            let to = (r.top_left.x + to).clamp(from as i32, x1 as i32) as u32;
            for x in (x0..from).chain(to..x1) {
                let coverage = shape.at(x as i32 - r.top_left.x, ly);
                paint_pixel(comp, &mut row[x as usize], x, y, paint, coverage);
            }
            let run = &mut row[from as usize..to as usize];
            match paint {
                Paint::Surface(lift) => {
                    // Constant: the lift key over a field, else the flat ground raised.
                    let v = if field { lift.key() } else { comp.ground565(0, y, lift.key()) };
                    run.fill(v);
                }
                Paint::Lift(lift) => {
                    let key = lift.key();
                    let mut memo: Option<(u16, u16)> = None;
                    for (x, slot) in (from..).zip(run) {
                        if field && *slot == KEY_FIELD {
                            *slot = key;
                        } else if pure {
                            *slot = match memo {
                                Some((i, o)) if i == *slot => o,
                                _ => {
                                    let o = lift.over(comp.sample565(x, y, *slot));
                                    memo = Some((*slot, o));
                                    o
                                }
                            };
                        } else {
                            *slot = lift.over(comp.sample565(x, y, *slot));
                        }
                    }
                }
                Paint::Ink(_) => unreachable!(),
            }
        });
    }

    /// A lift fill over resolved field pixels: the fully covered run of each
    /// row at once, the corner pixels one by one.
    fn lift_in_place(&mut self, r: Rectangle, shape: &Filled, lift: Lift) {
        let comp = self.comp;
        self.for_rows(r, |y, x0, x1, row| {
            let ly = y as i32 - r.top_left.y;
            let (from, to) = if fold(ly, shape.h) >= shape.corner { (0, shape.w) } else { (shape.corner, shape.w - shape.corner) };
            // `r` may start left of the panel; the clipped columns never do.
            let from = (r.top_left.x + from).clamp(x0 as i32, x1 as i32) as u32;
            let to = (r.top_left.x + to).clamp(from as i32, x1 as i32) as u32;
            for x in (x0..from).chain(to..x1) {
                let coverage = shape.at(x as i32 - r.top_left.x, ly);
                paint_pixel(comp, &mut row[x as usize], x, y, Paint::Lift(lift), coverage);
            }
            comp.lift_row565(y, from, to, lift, row);
        });
    }

    /// Strokes the inside edge of the rounded rectangle `r`, `width_16` (1/16
    /// px) wide.
    pub fn stroke_rrect(&mut self, r: Rectangle, radius_16: u16, width_16: u16, ink: Ink) {
        if !self.needs(r) {
            return;
        }
        let shape = Stroked::new(r.size, radius_16, width_16);
        self.for_pixels(r, |y| shape.hollow(y), |comp, slot, at, local| {
            paint_pixel(comp, slot, at.x as u32, at.y as u32, Paint::Ink(ink), shape.at(local.x, local.y));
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
        let w = r.size.width as i32;
        if px.len() != r.size.width as usize * r.size.height as usize || !self.needs(r) {
            return;
        }
        let shape = Filled::new(r.size, radius_16);
        self.for_pixels(r, |_| None, |comp, slot, at, local| {
            let source = unkey(px[(local.y * w + local.x) as usize]);
            let coverage = shape.at(local.x, local.y);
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

    /// Row by row over the clipped part of the box: uncovered pixels cost a
    /// nibble test, fully opaque ones a store.
    fn glyph(&mut self, glyph: &Glyph, top_left: Point, ink: Ink) {
        let alphas: [u8; 16] = core::array::from_fn(|coverage| coverage_alpha(coverage as u8, ink.alpha));
        // Full opacity does not depend on what is behind it.
        let solid = blend565(0, ink.rgb, u8::MAX);
        let bounds = Rectangle::new(top_left, Size::new(glyph.width.into(), glyph.height.into()));
        let comp = self.comp;
        self.for_rows(bounds, |y, x0, x1, row| {
            let bits = glyph.row((y as i32 - top_left.y) as usize);
            let first = (x0 as i32 - top_left.x) as usize;
            for ((col, x), slot) in (first..).zip(x0..x1).zip(&mut row[x0 as usize..x1 as usize]) {
                let Some(&byte) = bits.get(col / 2) else { break };
                let alpha = alphas[usize::from(if col % 2 == 0 { byte >> 4 } else { byte & 0x0F })];
                if alpha == u8::MAX {
                    *slot = solid;
                } else if alpha != 0 {
                    blend_over(comp, slot, x, y, ink.rgb, alpha);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
