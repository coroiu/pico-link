//! The album-art layer and its line compositor (bead `pico-link-x6pg.2`;
//! design `.planning/design/2026-12-07-art-18bit.md` section 2).
//!
//! The RGB565 framebuffer stays the UI layer. The art is a separate layer: a
//! rectangle on the panel, borrowed pixels and a per-row keep (darkening)
//! factor. The [`Compositor`](super::backdrop::Compositor) draws it where the
//! framebuffer holds [`ART_KEY`] inside its rect, into the RGB565 framebuffer
//! or into 3-byte panel rows.
//!
//! Darkening happens at source precision *before* quantising, and the dither
//! is ordered: a pure function of (panel x, panel y, value), so a partial
//! repaint reproduces the full-frame pixels bit for bit. Platform-free: the
//! caller owns the output buffer and everything below it.
//!
//! A placement may frame the art ([`TileFrame`]: rounded corners and a hairline
//! ring). Framed pixels are mixed with the ground and quantised to 565 on both
//! outputs, so they agree bit for bit. Without a ground the art stays square.

// Coordinates and colour channels: x, y, w, h, r, g, b are the clear names.
#![allow(clippy::many_single_char_names)]

use core::ops::Range;

use embedded_graphics::prelude::Size;

use super::backdrop::{is_key, unkey, GroundRef, Rgb8, KEY_FIELD};
use super::idle_view::IdleArt;
use super::paint::Shape;

/// Framebuffer value meaning "the art layer shows here". Meaningful inside the
/// art rect, and outside it when the layer has a backdrop. No theme colour may
/// equal it (unit-tested below).
pub const ART_KEY: u16 = KEY_FIELD;

/// Widest art row staged through SRAM (panel width); wider rows read the
/// source in place.
pub(super) const ROW_SCRATCH: usize = 320;

/// Pixels staged per bulk copy by [`for_each_rgb8`].
const SEG: usize = 128;

/// Calls `f` with each of the `n` pixels from pixel `start` of `pixels`, on
/// the 8-bit scale, in order. The source is bulk-copied into an SRAM scratch
/// first (art lives in uncached PSRAM on the device); results are identical to
/// reading in place.
pub(super) fn for_each_rgb8(pixels: ArtPixels<'_>, start: usize, n: usize, mut f: impl FnMut([u32; 3])) {
    match pixels {
        ArtPixels::Rgb565(px) => {
            let mut scratch = [0u16; SEG];
            for chunk in px[start..start + n].chunks(SEG) {
                let line = &mut scratch[..chunk.len()];
                line.copy_from_slice(chunk);
                for &p in &*line {
                    let p = u32::from(p);
                    let (r, g, b) = (p >> 11, (p >> 5) & 0x3F, p & 0x1F);
                    f([(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]);
                }
            }
        }
        ArtPixels::Rgb888(px) => {
            let mut scratch = [0u8; 3 * SEG];
            for chunk in px[3 * start..3 * (start + n)].chunks(3 * SEG) {
                let line = &mut scratch[..chunk.len()];
                line.copy_from_slice(chunk);
                for p in line.chunks_exact(3) {
                    f([p[0].into(), p[1].into(), p[2].into()]);
                }
            }
        }
    }
}

/// `src` itself, or a copy of it in `scratch`. Art pixels live in uncached
/// PSRAM on the device, so one bulk copy beats an uncached load per pixel in
/// the compose loop. Output is identical either way.
#[inline]
pub(super) fn staged<'a, T: Copy>(src: &'a [T], scratch: &'a mut [T]) -> &'a [T] {
    prof!(Staged, src, scratch);
    match scratch.get_mut(..src.len()) {
        Some(dst) => {
            dst.copy_from_slice(src);
            dst
        }
        None => src,
    }
}

/// Row `[at, at + n)` of the Rgb888 art `px` for a compose loop that walks the
/// rows in order: the DMA-prefetched copy when the firmware provides one
/// ([`super::stage_dma`]; the row after it is `stride` bytes on), else [`staged`]. Same bytes either way.
#[inline]
pub(super) fn staged_rows<'a>(px: &'a [u8], at: usize, n: usize, stride: usize, scratch: &'a mut [u8]) -> &'a [u8] {
    #[cfg(feature = "staging-probe")]
    {
        // The probe's keys-row accounting sees only the `staged` path (the engine is compiled out).
        let _ = stride;
        return staged(&px[at..at + n], scratch);
    }
    #[cfg(not(feature = "staging-probe"))]
    match super::stage_dma::fetch(px, 0, at, n, stride) {
        Some(line) => line,
        None => staged(&px[at..at + n], scratch),
    }
}

/// Side of the square, tiling dither threshold matrix.
pub(crate) const DITHER_SIDE: usize = 8;

/// Ordered-dither thresholds, uniformly spread over `0..=255`, row-major. Only
/// this table and [`DITHER_SIDE`] define the pattern: to swap it (e.g. for a
/// 16x16 blue-noise tile) replace both, keeping the thresholds uniform in
/// `0..=255`. This one is 8x8 Bayer times 4.
#[rustfmt::skip]
pub(super) const DITHER: [u8; DITHER_SIDE * DITHER_SIDE] = [
      0, 128,  32, 160,   8, 136,  40, 168,
    192,  64, 224,  96, 200,  72, 232, 104,
     48, 176,  16, 144,  56, 184,  24, 152,
    240, 112, 208,  80, 248, 120, 216,  88,
     12, 140,  44, 172,   4, 132,  36, 164,
    204,  76, 236, 108, 196,  68, 228, 100,
     60, 188,  28, 156,  52, 180,  20, 148,
    252, 124, 220,  92, 244, 116, 212,  84,
];

pub(crate) fn dither_row(y: u32) -> &'static [u8] {
    let r = y as usize % DITHER_SIDE;
    &DITHER[r * DITHER_SIDE..(r + 1) * DITHER_SIDE]
}

/// Pixel format of an album image. The discriminants are the protocol's
/// `art_format` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ArtFormat {
    /// Native-endian `u16`, as the framebuffer.
    Rgb565 = 1,
    /// Bytes R, G, B per pixel.
    Rgb888 = 2,
}

impl ArtFormat {
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb565 => 2,
            Self::Rgb888 => 3,
        }
    }
}

/// Borrowed image pixels, row-major, no padding.
#[derive(Debug, Clone, Copy)]
pub enum ArtPixels<'a> {
    Rgb565(&'a [u16]),
    Rgb888(&'a [u8]),
}

impl ArtPixels<'_> {
    #[must_use]
    pub const fn format(&self) -> ArtFormat {
        match self {
            Self::Rgb565(_) => ArtFormat::Rgb565,
            Self::Rgb888(_) => ArtFormat::Rgb888,
        }
    }

    /// Whether the slice holds exactly `count` pixels.
    #[must_use]
    pub fn holds(&self, count: usize) -> bool {
        match self {
            Self::Rgb565(p) => p.len() == count,
            Self::Rgb888(p) => Some(p.len()) == count.checked_mul(3),
        }
    }
}

/// The per-row keep factors of a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeepProfile {
    /// Split: the tile is never darkened.
    Full,
    /// A smooth scrim: untouched above `top`, then fading linearly toward
    /// `toward`, reaching `alpha` (of 256) on row `last` and below. `ceiling`
    /// is the most of the art any row keeps (paused Cover). A head scrim holds
    /// `head_alpha` on rows above `head_solid` and fades out by `head_end`
    /// (under the status bar).
    Scrim { top: u32, last: u32, alpha: u16, toward: Rgb8, ceiling: u16, head_solid: u32, head_end: u32, head_alpha: u16 },
}

impl KeepProfile {
    /// What panel row `panel_y` of the art is multiplied and offset by.
    fn shade(self, panel_y: u32) -> Shade {
        match self {
            Self::Full => Shade::new(256, [0; 3]),
            Self::Scrim { top, last, alpha, toward, ceiling, head_solid, head_end, head_alpha } => {
                let span = last.saturating_sub(top).max(1);
                let into = panel_y.saturating_sub(top).min(span);
                let foot = (u32::from(alpha) * into + span / 2) / span;
                let fade = head_end.saturating_sub(head_solid).max(1);
                let left = head_end.saturating_sub(panel_y).min(fade);
                let head = (u32::from(head_alpha) * left + fade / 2) / fade;
                Shade::new((256 - foot.max(head)).min(u32::from(ceiling)), toward)
            }
        }
    }
}

/// One row's darkening: `keep` (0..=256) of the art, the rest a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shade {
    keep: u32,
    add_r: u32,
    add_g: u32,
    add_b: u32,
}

impl Shade {
    fn new(keep: u32, [r, g, b]: Rgb8) -> Self {
        let rest = 256 - keep;
        Self { keep, add_r: u32::from(r) * rest, add_g: u32::from(g) * rest, add_b: u32::from(b) * rest }
    }

    /// An 8-bit scale colour, shaded, at 11-bit precision. Exact for the
    /// banded factors.
    #[inline]
    fn apply(self, [r, g, b]: [u32; 3]) -> [u32; 3] {
        [(r * self.keep + self.add_r) >> 5, (g * self.keep + self.add_g) >> 5, (b * self.keep + self.add_b) >> 5]
    }
}

/// How the art's rectangle is finished: corner radius (1/16 px) and a one-pixel
/// white ring inside its edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileFrame {
    pub radius_16: u16,
    pub ring_alpha: u8,
}

impl TileFrame {
    /// Plain square art.
    pub const SQUARE: Self = Self { radius_16: 0, ring_alpha: 0 };
    /// The Split tile: radius 6, white ring at 10%.
    pub const SPLIT: Self = Self { radius_16: 6 * 16, ring_alpha: 26 };
}

/// Coverage samples of a fully covered pixel ([`Shape::coverage`]).
const COVERED: u32 = 16;
/// The ring's width in 1/16 px.
const RING_16: i32 = 16;

/// What a [`TileFrame`] does to one pixel of the art rect.
pub(super) enum Framed {
    /// Outside the rounded corner: the ground shows.
    Outside,
    /// The 565 value of a partly covered or ringed pixel.
    Edge(u16),
}

/// Permille as an alpha of 256.
fn alpha256(permille: u32) -> u16 {
    ((permille.min(1000) * 256 + 500) / 1000) as u16
}

/// Where the art sits on the panel and how its rows are darkened. Holds no
/// pixels, so it can outlive the render call that decided it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtPlacement {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) keep: KeepProfile,
    pub(super) frame: TileFrame,
}

impl ArtPlacement {
    /// The same placement finished with `frame`.
    #[must_use]
    pub const fn framed(mut self, frame: TileFrame) -> Self {
        self.frame = frame;
        self
    }

    /// The same placement with its rows darkened by a smooth scrim instead:
    /// from nothing at row `rows.start` to `permille` of `toward` on the last
    /// row of `rows`.
    #[must_use]
    pub fn with_scrim(mut self, rows: Range<u32>, permille: u32, toward: Rgb8) -> Self {
        let (top, last, alpha) = (rows.start, rows.end.saturating_sub(1), alpha256(permille));
        self.keep = KeepProfile::Scrim { top, last, alpha, toward, ceiling: 256, head_solid: 0, head_end: 0, head_alpha: 0 };
        self
    }

    /// A scrimmed placement that also keeps at most half of the art on any
    /// row; rows the scrim already darkens further are unchanged.
    #[must_use]
    pub fn dimmed(mut self) -> Self {
        if let KeepProfile::Scrim { ceiling, .. } = &mut self.keep {
            *ceiling = 128;
        }
        self
    }

    /// A scrimmed placement whose top rows are darkened too: `permille` above
    /// `rows.start`, fading to nothing at `rows.end`.
    #[must_use]
    pub fn with_head_scrim(mut self, rows: Range<u32>, permille: u32) -> Self {
        if let KeepProfile::Scrim { head_solid, head_end, head_alpha, .. } = &mut self.keep {
            (*head_solid, *head_end, *head_alpha) = (rows.start, rows.end, alpha256(permille));
        }
        self
    }

    /// First panel column and row of the art.
    #[must_use]
    pub const fn top_left(&self) -> (u32, u32) {
        (self.x, self.y)
    }

    /// First panel row of the art.
    #[must_use]
    pub const fn top(&self) -> u32 {
        self.y
    }

    /// Number of panel rows the art covers.
    #[must_use]
    pub const fn rows(&self) -> u32 {
        self.h
    }

    /// Art width and height in panel pixels.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
}

/// One frame's art layer: a placement plus the borrowed image.
#[derive(Debug, Clone, Copy)]
pub struct ArtLayer<'a> {
    placement: ArtPlacement,
    pixels: ArtPixels<'a>,
}

/// Quantises one channel at 11-bit precision (8-bit value times 8) to `bits`
/// bits. A value already on the output grid passes through unchanged for any
/// threshold.
#[inline]
pub(super) fn quantise11(q: u32, bits: u32, threshold: u8) -> u32 {
    let frac = 11 - bits;
    let t = u32::from(threshold) >> (8 - frac);
    ((q + t) >> frac).min((1 << bits) - 1)
}

#[inline]
fn split565(p: u16) -> (u32, u32, u32) {
    let p = u32::from(p);
    (p >> 11, (p >> 5) & 0x3F, p & 0x1F)
}

/// 5 to 6 bits by bit replication, as the panel widens 16-bit writes.
#[inline]
const fn widen5(v: u32) -> u32 {
    (v << 1) | (v >> 4)
}

/// An 11-bit colour dithered to 565. May equal a key: [`unkey`] it wherever the
/// result can be read back as UI.
#[inline]
fn pack565([r, g, b]: [u32; 3], threshold: u8) -> u16 {
    ((quantise11(r, 5, threshold) << 11) | (quantise11(g, 6, threshold) << 5) | quantise11(b, 5, threshold)) as u16
}

/// Dithers an 11-bit colour to 6 bits per channel in D7..D2, `t` being the
/// dither threshold shifted to 6-bit precision (`threshold >> 3`).
#[inline(always)]
fn pack666_t(q: [u32; 3], t: u32, out: &mut [u8]) {
    for (o, c) in out.iter_mut().zip(q) {
        *o = (((c + t) >> 5).min(63) << 2) as u8;
    }
}

/// A UI pixel as the panel itself would store a 16-bit write.
#[inline]
pub(super) fn expand666(p: u16, out: &mut [u8]) {
    let (r, g, b) = split565(p);
    out[0] = (widen5(r) << 2) as u8;
    out[1] = (g << 2) as u8;
    out[2] = (widen5(b) << 2) as u8;
}

/// `Shape::coverage`, or with `sram-compose` core 1's own SRAM copy of it. A macro
/// so the build without the feature keeps the call it always had.
#[cfg(feature = "sram-compose")]
macro_rules! shape_coverage {
    ($s:expr, $x:expr, $y:expr, $hole:expr) => {
        $s.coverage_c1($x, $y, $hole)
    };
}
#[cfg(not(feature = "sram-compose"))]
macro_rules! shape_coverage {
    ($s:expr, $x:expr, $y:expr, $hole:expr) => {
        $s.coverage($x, $y, $hole)
    };
}

impl<'a> ArtLayer<'a> {
    /// `None` when the image does not match the placement's size.
    #[must_use]
    pub fn new(placement: ArtPlacement, art: &IdleArt<'a>) -> Option<Self> {
        let fits = u32::from(art.w) == placement.w && u32::from(art.h) == placement.h && art.pixels.holds((placement.w * placement.h) as usize);
        fits.then_some(Self { placement, pixels: art.pixels })
    }

    /// The panel columns of row `y` that the art rect covers on a `width`-wide
    /// panel; empty (at the right edge) for a row it does not reach.
    pub(super) fn tile_columns(&self, y: u32, width: u32) -> (u32, u32) {
        let p = self.placement;
        if y >= p.y && y < p.y + p.h && p.x + p.w <= width {
            (p.x, p.x + p.w)
        } else {
            (width, width)
        }
    }

    #[must_use]
    pub const fn placement(&self) -> ArtPlacement {
        self.placement
    }

    /// Source pixel `i` on the 8-bit scale, as the 565 output reads it.
    #[inline]
    fn source(&self, i: usize) -> [u32; 3] {
        match self.pixels {
            ArtPixels::Rgb565(px) => {
                let (r, g, b) = split565(px[i]);
                [r << 3, g << 2, b << 3]
            }
            ArtPixels::Rgb888(px) => [px[3 * i].into(), px[3 * i + 1].into(), px[3 * i + 2].into()],
        }
    }

    /// The columns (from the art's left edge) of art row `ly` that the frame
    /// may touch.
    fn edge_columns(&self, ly: u32) -> impl Iterator<Item = u32> {
        self.placement.edge_columns(ly)
    }
}

impl ArtPlacement {
    /// The columns (from the art's left edge) of art row `ly` that the frame
    /// may touch.
    pub(super) fn edge_columns(self, ly: u32) -> impl Iterator<Item = u32> {
        let p = self;
        let corner = u32::from(p.frame.radius_16).div_ceil(16).clamp(1, (p.w / 2).max(1));
        let (left, right) = if p.frame == TileFrame::SQUARE {
            (0..0, 0..0)
        } else if ly == 0 || ly + 1 == p.h {
            (0..p.w, 0..0)
        } else if ly < corner || ly + corner >= p.h {
            (0..corner, p.w - corner..p.w)
        } else {
            (0..1, p.w - 1..p.w)
        };
        left.chain(right)
    }
}

impl ArtLayer<'_> {

    /// What the frame makes of panel pixel (`x`, `y`) inside the art rect;
    /// `None` where it is plain art.
    #[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
    fn framed(&self, ground: GroundRef<'_>, x: u32, y: u32) -> Option<Framed> {
        let p = self.placement;
        p.framed_with(ground, x, y, || self.source(((y - p.y) * p.w + (x - p.x)) as usize))
    }
}

impl ArtPlacement {
    /// What the frame makes of panel pixel (`x`, `y`) inside the art rect,
    /// `source` being the art's 8-bit sample there; `None` where it is plain
    /// art.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn framed_with(self, ground: GroundRef<'_>, x: u32, y: u32, source: impl FnOnce() -> [u32; 3]) -> Option<Framed> {
        let p = self;
        if p.frame == TileFrame::SQUARE {
            return None;
        }
        let (lx, ly) = (x - p.x, y - p.y);
        let corner = u32::from(p.frame.radius_16).div_ceil(16);
        let in_corner = (lx < corner || lx + corner >= p.w) && (ly < corner || ly + corner >= p.h);
        if !(in_corner || lx == 0 || ly == 0 || lx + 1 == p.w || ly + 1 == p.h) {
            return None;
        }
        let outer = Shape::new(Size::new(p.w, p.h), p.frame.radius_16);
        let covered = shape_coverage!(outer, lx as i32, ly as i32, None);
        if covered == 0 {
            return Some(Framed::Outside);
        }
        let ring = if p.frame.ring_alpha == 0 { 0 } else { shape_coverage!(outer, lx as i32, ly as i32, Some(&outer.inset(RING_16))) };
        if covered == COVERED && ring == 0 {
            return None;
        }
        let art = p.keep.shade(y).apply(source());
        let behind = ground.q11_at(x, y);
        let (full, white) = (u32::from(u8::MAX) * COVERED, u32::from(u8::MAX) << 3);
        let lit = u32::from(p.frame.ring_alpha) * ring;
        let mixed = core::array::from_fn(|c| {
            let base = (behind[c] * (COVERED - covered) + art[c] * covered + COVERED / 2) / COVERED;
            (base * (full - lit) + white * lit + full / 2) / full
        });
        Some(Framed::Edge(unkey(pack565(mixed, dither_row(y)[x as usize % DITHER_SIDE]))))
    }
}

impl ArtLayer<'_> {

    /// The 565 value [`Self::compose_keys565`] writes for an [`ART_KEY`] pixel
    /// at (`x`, `y`); `None` where the ground shows instead.
    #[inline]
    pub(super) fn sample565(&self, ground: GroundRef<'_>, x: u32, y: u32) -> Option<u16> {
        let p = self.placement;
        if x < p.x || x >= p.x + p.w || y < p.y || y >= p.y + p.h {
            return None;
        }
        match self.framed(ground, x, y) {
            Some(Framed::Outside) => None,
            Some(Framed::Edge(v)) => Some(v),
            None => {
                let i = ((y - p.y) * p.w + (x - p.x)) as usize;
                Some(unkey(pack565(p.keep.shade(y).apply(self.source(i)), dither_row(y)[x as usize % DITHER_SIDE])))
            }
        }
    }

    /// Writes the art into the [`ART_KEY`] pixels of `row` (the whole panel
    /// row `y`) that lie inside the art rect.
    pub(super) fn compose_keys565(&self, ground: GroundRef<'_>, y: u32, row: &mut [u16]) {
        let (a, b) = self.tile_columns(y, row.len() as u32);
        if a == b {
            return;
        }
        let p = self.placement;
        let src = (y - p.y) as usize * p.w as usize;
        // The frame first: what it writes is no longer a key.
        for lx in self.edge_columns(y - p.y) {
            let x = p.x + lx;
            if row[x as usize] != ART_KEY {
                continue;
            }
            match self.framed(ground, x, y) {
                Some(Framed::Edge(v)) => row[x as usize] = v,
                Some(Framed::Outside) => row[x as usize] = ground.sample565(x, y, ART_KEY),
                None => {}
            }
        }
        let shade = p.keep.shade(y);
        let thresholds = dither_row(y);
        let n = (b - a) as usize;
        match self.pixels {
            ArtPixels::Rgb565(px) => {
                let mut scratch = [0u16; ROW_SCRATCH];
                let line = staged(&px[src..src + n], &mut scratch);
                for (i, o) in row[a as usize..b as usize].iter_mut().enumerate() {
                    if *o == ART_KEY {
                        let (r, g, b) = split565(line[i]);
                        *o = unkey(pack565(shade.apply([r << 3, g << 2, b << 3]), thresholds[(a as usize + i) % DITHER_SIDE]));
                    }
                }
            }
            ArtPixels::Rgb888(px) => {
                let mut scratch = [0u8; 3 * ROW_SCRATCH];
                let line = staged(&px[3 * src..3 * (src + n)], &mut scratch);
                for (i, o) in row[a as usize..b as usize].iter_mut().enumerate() {
                    if *o == ART_KEY {
                        let s = [line[3 * i].into(), line[3 * i + 1].into(), line[3 * i + 2].into()];
                        *o = unkey(pack565(shade.apply(s), thresholds[(a as usize + i) % DITHER_SIDE]));
                    }
                }
            }
        }
    }

    /// Fills `rows` panel rows starting at `y0` as 3 bytes per pixel (R, G, B,
    /// six significant bits in D7..D2) from the framebuffer `fb` (`width`
    /// pixels per row): art where `fb` holds [`ART_KEY`] inside the art rect,
    /// the UI pixel otherwise. With no ground the art stays square; frames use
    /// [`Compositor::compose_rows666`](super::backdrop::Compositor::compose_rows666).
    /// Returns the bytes written, or 0 if `out` is too
    /// small or the rows are not inside `fb`.
    pub fn compose_rows666(&self, fb: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        rows666(None, Some(self), fb, width, y0, rows, out)
    }

    /// Overwrites the [`ART_KEY`] pixels of one expanded row that lie inside
    /// the art rect.
    #[cfg_attr(feature = "sram-compose", link_section = ".time_critical.pl_c1c_k")]
    pub(super) fn keys_to_art666(&self, ground: Option<GroundRef<'_>>, y: u32, ui: &[u16], out: &mut [u8]) {
        prof!(KeysToArt);
        let p = self.placement;
        let (a, b) = self.tile_columns(y, ui.len() as u32);
        if a == b {
            return;
        }
        let (x, aw) = (p.x as usize, p.w as usize);
        let art_at = (y - p.y) as usize * aw;
        let shade = p.keep.shade(y);
        // The dither row as 6-bit thresholds (what `quantise11` shifts them to),
        // rotated to start at panel column `x`, so the loop indexes `& 7`.
        let thresholds = dither_row(y);
        let th: [u32; DITHER_SIDE] = core::array::from_fn(|i| u32::from(thresholds[(x + i) % DITHER_SIDE]) >> 3);
        let (cols, dst) = (&ui[x..x + aw], &mut out[3 * x..3 * (x + aw)]);
        let full = shade.keep == 256 && shade.add_r | shade.add_g | shade.add_b == 0;
        match self.pixels {
            ArtPixels::Rgb565(px) => {
                let mut scratch = [0u16; ROW_SCRATCH];
                let line = staged(&px[art_at..art_at + aw], &mut scratch);
                if full {
                    // keep 256: 11-bit value is the 6-bit one times 32, so the
                    // dither cannot change it; the pixel is its own expansion.
                    for ((&u, o), &s) in cols.iter().zip(dst.chunks_exact_mut(3)).zip(line) {
                        if u == ART_KEY {
                            expand666(s, o);
                        }
                    }
                } else {
                    for (i, ((&u, o), &s)) in cols.iter().zip(dst.chunks_exact_mut(3)).zip(line).enumerate() {
                        if u == ART_KEY {
                            let (r, g, b) = split565(s);
                            pack666_t(shade.apply([widen5(r) << 2, g << 2, widen5(b) << 2]), th[i & 7], o);
                        }
                    }
                }
            }
            ArtPixels::Rgb888(px) => {
                let mut scratch = [0u8; 3 * ROW_SCRATCH];
                let line = staged_rows(px, 3 * art_at, 3 * aw, 3 * aw, &mut scratch);
                if full {
                    for (i, ((&u, o), s)) in cols.iter().zip(dst.chunks_exact_mut(3)).zip(line.chunks_exact(3)).enumerate() {
                        if u == ART_KEY {
                            let t = th[i & 7];
                            for (o, &v) in o.iter_mut().zip(s) {
                                *o = ((((u32::from(v) << 3) + t) >> 5).min(63) << 2) as u8;
                            }
                        }
                    }
                } else {
                    for (i, ((&u, o), s)) in cols.iter().zip(dst.chunks_exact_mut(3)).zip(line.chunks_exact(3)).enumerate() {
                        if u == ART_KEY {
                            pack666_t(shade.apply([s[0].into(), s[1].into(), s[2].into()]), th[i & 7], o);
                        }
                    }
                }
            }
        }
        // The frame overwrites its pixels, at 565 precision where mixed.
        let Some(ground) = ground else { return };
        for lx in self.edge_columns(y - p.y) {
            let col = p.x + lx;
            let at = col as usize;
            if ui[at] != ART_KEY {
                continue;
            }
            match self.framed(ground, col, y) {
                Some(Framed::Edge(v)) => expand666(v, &mut out[3 * at..3 * at + 3]),
                Some(Framed::Outside) => ground.resolve666(y, col, col + 1, ui, out),
                None => {}
            }
        }
    }

    /// Test-only copy of the frame section of [`Self::keys_to_art666`] with the
    /// `Outside` corner resolve injected, so the frozen oracle checks it against
    /// its own copy (bead pico-link-737a).
    #[cfg(any(test, feature = "compose-oracle"))]
    pub(super) fn frame_to_art666(&self, ground: GroundRef<'_>, y: u32, ui: &[u16], out: &mut [u8], outside: impl Fn(u32, &mut [u8])) {
        let p = self.placement;
        let (a, b) = self.tile_columns(y, ui.len() as u32);
        if a == b {
            return;
        }
        for lx in self.edge_columns(y - p.y) {
            let col = p.x + lx;
            let at = col as usize;
            if ui[at] != ART_KEY {
                continue;
            }
            match self.framed(ground, col, y) {
                Some(Framed::Edge(v)) => expand666(v, &mut out[3 * at..3 * at + 3]),
                Some(Framed::Outside) => outside(col, out),
                None => {}
            }
        }
    }
}

#[cfg(any(test, feature = "compose-src"))]
/// The line loop of [`rows666_src`]. [`rows666`] keeps its own literal copy of
/// this loop: sharing one macro instance changed its register allocation, and the
/// production (knob OFF) path must stay byte-identical to what shipped.
macro_rules! rows666_loop {
    ($ground:expr, $art:expr, $src:expr, $out:expr, $w:expr, $width:expr, $y0:expr, $len:expr) => {{
        let (ground, art, src, out, w, width, y0, len) = ($ground, $art, $src, $out, $w, $width, $y0, $len);
        for (row, (ui, out)) in src.chunks_exact(w).zip(out.chunks_exact_mut(3 * w)).enumerate() {
            let y = y0 + row as u32;
            let (a, b) = art.map_or((width, width), |l| l.tile_columns(y, width));
            if let Some(ground) = ground {
                // Ground-owned columns are written by the resolve (bare runs skip
                // the expand pass); only the art rect is expanded up front.
                let (ai, bi) = (a as usize, b as usize);
                // Span of lift keys (keys that are not ART_KEY) inside the art rect,
                // found in the same pass as the expand (`lo > hi` = none).
                let (mut lo, mut hi) = (usize::MAX, 0usize);
                {
                    prof!(ExpandArt);
                    for (i, (&s, o)) in ui[ai..bi].iter().zip(out[3 * ai..3 * bi].chunks_exact_mut(3)).enumerate() {
                        // Art keys are overwritten by the art pass; skip the dead fill.
                        if s != ART_KEY {
                            expand666(s, o);
                            if is_key(s) {
                                lo = lo.min(i);
                                hi = i;
                            }
                        }
                    }
                }
                ground.resolve666_fresh(y, 0, a, ui, out);
                ground.resolve666_fresh(y, b, width, ui, out);
                // Inside the art rect, lift keys are still the ground's (span found
                // in the expand pass above); the art then overwrites its own keys.
                if lo <= hi {
                    ground.resolve666(y, a + lo as u32, a + hi as u32 + 1, ui, out);
                }
            } else {
                for (&s, o) in ui.iter().zip(out.chunks_exact_mut(3)) {
                    expand666(s, o);
                }
            }
            if let Some(art) = art {
                art.keys_to_art666(ground, y, ui, out);
            }
        }
        len * 3
    }};
}

/// The 666 line compositor behind [`ArtLayer::compose_rows666`] and
/// [`Compositor::compose_rows666`](super::backdrop::Compositor::compose_rows666):
/// UI pixels expanded, key pixels resolved from `art` inside its rect and from
/// `ground` otherwise.
pub(super) fn rows666(ground: Option<GroundRef<'_>>, art: Option<&ArtLayer<'_>>, fb: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
    let w = width as usize;
    let len = (rows as usize).saturating_mul(w);
    let start = (y0 as usize).saturating_mul(w);
    let (Some(src), Some(out)) = (fb.get(start..start.saturating_add(len)), out.get_mut(..len.saturating_mul(3))) else {
        return 0;
    };
    if len == 0 {
        return 0;
    }
    for (row, (ui, out)) in src.chunks_exact(w).zip(out.chunks_exact_mut(3 * w)).enumerate() {
        let y = y0 + row as u32;
        let (a, b) = art.map_or((width, width), |l| l.tile_columns(y, width));
        if let Some(ground) = ground {
            // Ground-owned columns are written by the resolve (bare runs skip
            // the expand pass); only the art rect is expanded up front.
            let (ai, bi) = (a as usize, b as usize);
            // Span of lift keys (keys that are not ART_KEY) inside the art rect,
            // found in the same pass as the expand (`lo > hi` = none).
            let (mut lo, mut hi) = (usize::MAX, 0usize);
            {
                prof!(ExpandArt);
                for (i, (&s, o)) in ui[ai..bi].iter().zip(out[3 * ai..3 * bi].chunks_exact_mut(3)).enumerate() {
                    // Art keys are overwritten by the art pass; skip the dead fill.
                    if s != ART_KEY {
                        expand666(s, o);
                        if is_key(s) {
                            lo = lo.min(i);
                            hi = i;
                        }
                    }
                }
            }
            ground.resolve666_fresh(y, 0, a, ui, out);
            ground.resolve666_fresh(y, b, width, ui, out);
            // Inside the art rect, lift keys are still the ground's (span found
            // in the expand pass above); the art then overwrites its own keys.
            if lo <= hi {
                ground.resolve666(y, a + lo as u32, a + hi as u32 + 1, ui, out);
            }
        } else {
            for (&s, o) in ui.iter().zip(out.chunks_exact_mut(3)) {
                expand666(s, o);
            }
        }
        if let Some(art) = art {
            art.keys_to_art666(ground, y, ui, out);
        }
    }
    len * 3
}

/// [`rows666`] given only the source rows: `src` holds exactly the `rows`
/// panel rows from `y0` (`rows * width` pixels), nothing else of the
/// framebuffer. Core 1 composes from a slice of just the rows core 0 has
/// released (bead `pico-link-naq0`), so no reference to the rest of the
/// framebuffer exists while core 0 draws there. Returns 0 if `src` is not
/// exactly that long or `out` is too small. Same loop as [`rows666`]'s (a
/// test checks the two byte-equal), kept as a separate copy so that function's
/// code stays unchanged.
#[cfg(any(test, feature = "compose-src"))]
#[cfg_attr(feature = "sram-compose", inline(never), link_section = ".time_critical.pl_c1c_rows666")]
pub(super) fn rows666_src(ground: Option<GroundRef<'_>>, art: Option<&ArtLayer<'_>>, src: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
    let w = width as usize;
    let len = (rows as usize).saturating_mul(w);
    let Some(out) = out.get_mut(..len.saturating_mul(3)) else { return 0 };
    if src.len() != len || len == 0 {
        return 0;
    }
    rows666_loop!(ground, art, src, out, w, width, y0, len)
}

/// The UI over one full panel row whose [`ART_KEY`] pixels already hold art
/// in `out` (the cover transition's blended covers): UI pixels expanded, lift
/// keys resolved from `ground`, art left alone. Same bytes as [`rows666`] for
/// a Cover row whose art layer produced that art.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
pub(super) fn row666_over(ground: GroundRef<'_>, ui: &[u16], y: u32, out: &mut [u8]) {
    span666_over(ground, ui, y, 0, ui.len(), out);
}

/// [`row666_over`] for columns `from..to` of the row only; `ui` and `out` are
/// still the whole row. The cover transition's Split tile.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
pub(super) fn span666_over(ground: GroundRef<'_>, ui: &[u16], y: u32, from: usize, to: usize, out: &mut [u8]) {
    const KEYS: u64 = (ART_KEY as u64) * 0x0001_0001_0001_0001;
    // Span of lift keys (`lo > hi` = none).
    let mut lifts = (usize::MAX, 0usize);
    // SAFETY: any four initialised u16 are a valid u64; `align_to` only hands
    // out the aligned middle of the slice.
    let (head, quads, tail) = unsafe { ui[from..to].align_to::<u64>() };
    let first = from + head.len();
    over_span(ui, from, first, out, &mut lifts);
    // Cover is mostly art: one compare skips four pixels.
    let mut at = 0;
    while let Some(skip) = quads[at..].iter().position(|&q| q != KEYS) {
        let start = at + skip;
        let len = quads[start..].iter().position(|&q| q == KEYS).unwrap_or(quads.len() - start);
        at = start + len;
        over_span(ui, first + 4 * start, first + 4 * at, out, &mut lifts);
    }
    over_span(ui, to - tail.len(), to, out, &mut lifts);
    // Lift keys are the ground's, one run at a time: `resolve666` would also
    // overwrite art keys inside its range.
    let (lo, hi) = lifts;
    let lift = |s: u16| s != ART_KEY && is_key(s);
    let mut x = lo;
    while x <= hi {
        let end = ui[x..=hi].iter().position(|&s| !lift(s)).map_or(hi + 1, |n| x + n);
        if end > x {
            ground.resolve666(y, x as u32, end as u32, ui, out);
        }
        x = end + 1;
    }
}

/// Expands the UI pixels of columns `from..to` and widens `lifts` to the lift
/// keys among them.
#[cfg_attr(target_os = "none", link_section = ".time_critical.pl_xf")]
#[inline(never)]
fn over_span(ui: &[u16], from: usize, to: usize, out: &mut [u8], lifts: &mut (usize, usize)) {
    let (mut lo, mut hi) = *lifts;
    for (i, (&s, o)) in ui[from..to].iter().zip(out[3 * from..3 * to].chunks_exact_mut(3)).enumerate() {
        if s != ART_KEY {
            expand666(s, o);
            if is_key(s) {
                lo = lo.min(from + i);
                hi = from + i;
            }
        }
    }
    *lifts = (lo, hi);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::theme::ink;
    use embedded_graphics::prelude::IntoStorage;
    use alloc::collections::BTreeSet;
    use crate::render::backdrop::{Backdrop, Compositor, Resolve};
    use alloc::vec;
    use alloc::vec::Vec;

    const W: u32 = 320;
    const H: u32 = 240;
    const N: usize = (W * H) as usize;

    /// A full panel keeping 1/8 of the art below the top row.
    fn cover(dim: bool) -> ArtPlacement {
        let p = ArtPlacement { x: 0, y: 0, w: W, h: H, keep: KeepProfile::Full, frame: TileFrame::SQUARE }.with_scrim(0..2, 875, [0; 3]);
        if dim {
            p.dimmed()
        } else {
            p
        }
    }

    /// Rows `y0..y1` of the layer composed into an all-key 565 frame.
    fn compose565(l: &ArtLayer<'_>, y0: u32, y1: u32) -> Vec<u16> {
        let backdrop = Backdrop::flat(embedded_graphics::pixelcolor::Rgb565::new(0, 0, 0));
        let mut fb = vec![ART_KEY; N];
        Compositor { backdrop: &backdrop, art: Some(*l), resolve: Resolve::Keys }.compose_565(&mut fb, W, y0, y1);
        fb
    }

    fn layer(placement: ArtPlacement, pixels: ArtPixels<'_>) -> ArtLayer<'_> {
        ArtLayer::new(placement, &IdleArt { pixels, w: placement.w as u16, h: placement.h as u16, generation: 1 }).expect("sizes match")
    }

    fn noise565(n: usize) -> Vec<u16> {
        (0..n).map(|i| (i.wrapping_mul(2_654_435_761) >> 7) as u16).collect()
    }

    fn noise888(n: usize) -> Vec<u8> {
        (0..n * 3).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect()
    }

    fn full666(l: &ArtLayer<'_>, fb: &[u16]) -> Vec<u8> {
        let mut out = vec![0u8; fb.len() * 3];
        assert_eq!(l.compose_rows666(fb, W, 0, H, &mut out), out.len());
        out
    }

    /// The pre-optimisation formula, per pixel: `quantise11` of the shaded
    /// source with the dither threshold of panel column `x + i`.
    fn offset_dither_matches_per_pixel(x: u32, rgb888: bool, scrim: bool) {
        let (w, h) = (40u32, 8u32);
        let base = ArtPlacement { x, y: 0, w, h, keep: KeepProfile::Full, frame: TileFrame::SQUARE };
        let placement = if scrim { base.with_scrim(0..h, 500, [10, 20, 30]) } else { base };
        let (p565, p888) = (noise565((w * h) as usize), noise888((w * h) as usize));
        let pixels = if rgb888 { ArtPixels::Rgb888(&p888) } else { ArtPixels::Rgb565(&p565) };
        let l = layer(placement, pixels);
        let fb = vec![ART_KEY; (W * h) as usize];
        let mut out = vec![0u8; (W * h * 3) as usize];
        assert_eq!(l.compose_rows666(&fb, W, 0, h, &mut out), out.len());
        for y in 0..h {
            let shade = placement.keep.shade(y);
            for i in 0..w {
                let src = (y * w + i) as usize;
                let q = if rgb888 {
                    shade.apply([p888[3 * src].into(), p888[3 * src + 1].into(), p888[3 * src + 2].into()])
                } else {
                    let (r, g, b) = split565(p565[src]);
                    shade.apply([widen5(r) << 2, g << 2, widen5(b) << 2])
                };
                let t = dither_row(y)[((x + i) % 8) as usize];
                let at = 3 * ((y * W + x + i) as usize);
                for c in 0..3 {
                    let want = (quantise11(q[c], 6, t) << 2) as u8;
                    assert_eq!(out[at + c], want, "x={x} 888={rgb888} scrim={scrim} y={y} i={i} c={c}");
                }
            }
        }
    }

    #[test]
    fn art666_dither_phase_follows_the_panel_column() {
        for x in [0, 3, 8, 13] {
            offset_dither_matches_per_pixel(x, false, true);
        }
        for x in [0, 3] {
            offset_dither_matches_per_pixel(x, true, false);
        }
        for x in [0, 5] {
            offset_dither_matches_per_pixel(x, true, true);
        }
    }

    #[test]
    fn no_theme_colour_is_a_key_colour() {
        let pack = |[r, g, b]: [u8; 3]| (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3);
        let background = crate::render::theme::BACKGROUND.into_storage();
        for v in [background, pack(ink::INK), pack(ink::WARN), pack(ink::ERR), pack(ink::OK), pack(ink::ON_ERR)] {
            assert!(!is_key(v), "theme colour {v:#06x} collides with a paint key");
        }
    }

    #[test]
    fn dither_thresholds_are_uniform_at_every_depth_used() {
        for drop in [2, 3] {
            let mut count = vec![0usize; 256 >> drop];
            for &t in &DITHER {
                count[usize::from(t >> drop)] += 1;
            }
            assert!(count.iter().all(|&c| c == DITHER.len() / count.len()), "{count:?}");
        }
    }

    #[test]
    fn a_value_on_the_output_grid_is_untouched_when_not_darkened() {
        for &t in &DITHER {
            for v in 0..32 {
                assert_eq!(quantise11((v << 3) << 3, 5, t), v);
            }
            for v in 0..64 {
                assert_eq!(quantise11((v << 2) << 3, 6, t), v, "888 pre-dithered to 6 bits passes through");
            }
        }
    }

    #[test]
    fn partial_composes_equal_the_same_rows_of_a_full_compose() {
        let (p5, p8) = (noise565(N), noise888(N));
        let mut ui = vec![ART_KEY; N];
        ui[210 * W as usize..211 * W as usize].fill(0x1234);
        for pixels in [ArtPixels::Rgb565(&p5), ArtPixels::Rgb888(&p8)] {
            let l = layer(cover(false), pixels);
            let full = full666(&l, &ui);
            let mut part = vec![0u8; 23 * W as usize * 3];
            assert_eq!(l.compose_rows666(&ui, W, 207, 23, &mut part), part.len());
            assert_eq!(part, full[207 * W as usize * 3..230 * W as usize * 3]);

            let whole = compose565(&l, 0, H);
            let band = compose565(&l, 207, 230);
            let rows = 207 * W as usize..230 * W as usize;
            assert_eq!(band[rows.clone()], whole[rows]);
            assert!(band[..207 * W as usize].iter().all(|&p| p == ART_KEY));
        }
    }

    #[test]
    fn a_dimmed_scrim_halves_only_what_it_left_brighter_and_a_head_scrim_darkens_the_top() {
        let base = cover(false).with_scrim(118..240, 930, [6, 6, 8]);
        let kept = |p: ArtPlacement, y: u32| p.keep.shade(y).keep;
        for y in 0..H {
            assert_eq!(kept(base.dimmed(), y), kept(base, y).min(128), "row {y}");
        }
        let headed = base.with_head_scrim(24..36, 750);
        assert_eq!((kept(headed, 0), kept(headed, 24), kept(headed, 36), kept(headed, 100)), (64, 64, 256, 256));
        assert!((24..36).all(|y| kept(headed, y) < kept(headed, y + 1)));
        assert_eq!(kept(headed, 239), kept(base, 239));
    }

    #[test]
    fn the_scrim_falls_smoothly_from_nothing_to_its_target() {
        let scrim = cover(false).with_scrim(118..240, 930, [6, 6, 8]).keep;
        let keeps: Vec<u32> = (0..H).map(|y| scrim.shade(y).keep).collect();
        assert!(keeps[..=118].iter().all(|&k| k == 256));
        assert_eq!(keeps[239], 256 - 238);
        assert!(keeps.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] <= 3), "{keeps:?}");
        // Fully scrimmed white lands near the target colour, not black.
        let q = Shade::new(0, [6, 6, 8]).apply([255; 3]);
        assert_eq!(q, [6 << 3, 6 << 3, 8 << 3]);
    }

    /// Per-channel sums over one dither tile at the top-left of row 200.
    fn tile<T: Copy>(f: impl Fn(usize, usize) -> T) -> Vec<T> {
        (200..200 + DITHER_SIDE).flat_map(|y| (0..DITHER_SIDE).map(move |x| (x, y))).map(|(x, y)| f(x, y)).collect()
    }

    /// The `pico-link-2gaa` regression: darkening to 1/8 must not turn a grey
    /// ramp into coloured steps.
    #[test]
    fn darkened_greys_stay_neutral_with_equal_level_counts() {
        let ui = vec![ART_KEY; N];
        let mut levels: [BTreeSet<u8>; 3] = Default::default();
        for v in 0..=255u8 {
            let px = vec![v; N * 3];
            let l = layer(cover(false), ArtPixels::Rgb888(&px));
            let out = full666(&l, &ui);
            let t = tile(|x, y| {
                let i = (y * W as usize + x) * 3;
                [out[i], out[i + 1], out[i + 2]]
            });
            for p in &t {
                assert!(p[0] == p[1] && p[1] == p[2], "666 grey {v} is tinted: {p:?}");
                for c in 0..3 {
                    levels[c].insert(p[c]);
                }
            }

            let fb = compose565(&l, 0, H);
            let sums = tile(|x, y| split565(fb[y * W as usize + x])).iter().fold((0, 0, 0), |s, p| (s.0 + p.0 * 8, s.1 + p.1 * 4, s.2 + p.2 * 8));
            // The tile mean is exactly v/8 in every channel.
            let want = u32::from(v) * 8;
            assert_eq!(sums, (want, want, want), "565 grey {v}");
        }
        assert_eq!(levels[0].len(), levels[1].len());
        assert_eq!(levels[1].len(), levels[2].len());
        assert!(levels[0].len() >= 9, "{}", levels[0].len());
    }

    #[test]
    fn darkening_never_leaks_across_channels() {
        let ui = vec![ART_KEY; N];
        for (c, colour) in [0xF800u16, 0x07E0, 0x001F].into_iter().enumerate() {
            let px = vec![colour; N];
            let l = layer(cover(true), ArtPixels::Rgb565(&px));
            let out = full666(&l, &ui);
            assert!(out.chunks_exact(3).all(|p| (0..3).all(|i| i == c || p[i] == 0)));
            let fb = compose565(&l, 0, H);
            assert!(fb.iter().all(|&p| p & !colour == 0));
        }
    }

    #[test]
    fn rows666_takes_art_at_the_key_and_ui_elsewhere() {
        let placement = ArtPlacement { x: 12, y: 12, w: 160, h: 160, keep: KeepProfile::Full, frame: TileFrame::SQUARE };
        let px5 = vec![0xFFFFu16; 160 * 160];
        let px8: Vec<u8> = [0x40u8, 0x80, 0xC0].repeat(160 * 160);
        let mut ui = vec![0x0841u16; N];
        let at = |x: usize, y: usize| y * W as usize + x;
        for y in 12..172 {
            ui[at(12, y)..at(172, y)].fill(ART_KEY);
        }
        ui[at(20, 20)] = 0xF800; // UI over art
        ui[at(300, 20)] = ART_KEY; // outside the art rect the key is just a colour
        for (pixels, art) in [(ArtPixels::Rgb565(&px5), [252, 252, 252]), (ArtPixels::Rgb888(&px8), [0x40, 0x80, 0xC0])] {
            let out = full666(&layer(placement, pixels), &ui);
            let got = |x: usize, y: usize| [out[at(x, y) * 3], out[at(x, y) * 3 + 1], out[at(x, y) * 3 + 2]];
            assert_eq!(got(12, 12), art);
            assert_eq!(got(171, 171), art);
            assert_eq!(got(20, 20), [252, 0, 0]);
            assert_eq!(got(300, 20), [252, 0, 252]);
            assert_eq!(got(11, 100), [8, 8, 8]);
            assert_eq!(got(172, 100), [8, 8, 8]);
        }
    }

    #[test]
    fn rows666_refuses_a_short_buffer_or_rows_off_the_panel() {
        let px = noise565(N);
        let l = layer(cover(false), ArtPixels::Rgb565(&px));
        let ui = vec![ART_KEY; N];
        let mut out = vec![0u8; 8 * W as usize * 3];
        assert_eq!(l.compose_rows666(&ui, W, 0, 8, &mut out[1..]), 0);
        assert_eq!(l.compose_rows666(&ui, W, 236, 8, &mut out), 0);
        assert_eq!(l.compose_rows666(&ui, W, u32::MAX, 8, &mut out), 0);
        assert_eq!(l.compose_rows666(&ui, W, 232, 8, &mut out), out.len());
    }

    #[test]
    fn a_wrong_size_or_short_image_makes_no_layer() {
        let px = noise888(N);
        let art = |pixels, w| IdleArt { pixels, w, h: 240, generation: 1 };
        assert!(ArtLayer::new(cover(false), &art(ArtPixels::Rgb888(&px[1..]), 320)).is_none());
        assert!(ArtLayer::new(cover(false), &art(ArtPixels::Rgb888(&px), 240)).is_none());
        assert!(ArtLayer::new(cover(false), &art(ArtPixels::Rgb888(&px), 320)).is_some());
        assert_eq!((ArtPixels::Rgb888(&px).format(), ArtFormat::Rgb888.bytes_per_pixel()), (ArtFormat::Rgb888, 3));
    }
}
