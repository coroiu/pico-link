//! The album-art layer and its line compositor (bead `pico-link-x6pg.2`;
//! design `.planning/design/2026-12-07-art-18bit.md` section 2).
//!
//! The RGB565 framebuffer stays the UI layer. The art is a separate layer: a
//! rectangle on the panel, borrowed pixels and a per-row keep (darkening)
//! factor. One compositor produces both outputs:
//!
//! - [`ArtLayer::compose_565`] writes the darkened, dithered art into the
//!   framebuffer's art rect (565-only panels, and the default);
//! - [`ArtLayer::compose_rows666`] produces 3-byte panel rows, taking art
//!   wherever the framebuffer holds [`ART_KEY`] and UI everywhere else.
//!
//! Darkening happens at source precision *before* quantising, and the dither
//! is ordered: a pure function of (panel x, panel y, value), so a partial
//! repaint reproduces the full-frame pixels bit for bit. Platform-free: the
//! caller owns the output buffer and everything below it.
//!
//! A placement may frame the art ([`TileFrame`]: rounded corners and a hairline
//! ring). Framed pixels are mixed with the ground and quantised to 565 on both
//! outputs, so they agree bit for bit. Without a ground the art stays square.
//!
//! A layer may carry a backdrop ([`ArtField`]). Both outputs then also fill
//! every [`ART_KEY`] pixel *outside* the art rect with the field: the UI layer
//! says "background shows here", the compositor decides what that is.

// Coordinates and colour channels: x, y, w, h, r, g, b are the clear names.
#![allow(clippy::many_single_char_names)]

use core::ops::Range;

use embedded_graphics::prelude::Size;

use super::art_field::ArtField;
use super::backdrop::{is_key, unkey, GroundRef, Rgb8, KEY_FIELD};
use super::idle_art::cover_keep;
use super::idle_view::IdleArt;
use super::paint::Shape;

/// Framebuffer value meaning "the art layer shows here". Meaningful inside the
/// art rect, and outside it when the layer has a backdrop. No theme colour may
/// equal it (unit-tested below).
pub const ART_KEY: u16 = KEY_FIELD;

/// Side of the square, tiling dither threshold matrix.
pub(super) const DITHER_SIDE: usize = 8;

/// Ordered-dither thresholds, uniformly spread over `0..=255`, row-major. Only
/// this table and [`DITHER_SIDE`] define the pattern: to swap it (e.g. for a
/// 16x16 blue-noise tile) replace both, keeping the thresholds uniform in
/// `0..=255`. This one is 8x8 Bayer times 4.
#[rustfmt::skip]
const DITHER: [u8; DITHER_SIDE * DITHER_SIDE] = [
      0, 128,  32, 160,   8, 136,  40, 168,
    192,  64, 224,  96, 200,  72, 232, 104,
     48, 176,  16, 144,  56, 184,  24, 152,
    240, 112, 208,  80, 248, 120, 216,  88,
     12, 140,  44, 172,   4, 132,  36, 164,
    204,  76, 236, 108, 196,  68, 228, 100,
     60, 188,  28, 156,  52, 180,  20, 148,
    252, 124, 220,  92, 244, 116, 212,  84,
];

pub(super) fn dither_row(y: u32) -> &'static [u8] {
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

/// How much of the art's brightness a banded row keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Keep {
    All,
    Half,
    Quarter,
    Eighth,
}

impl Keep {
    /// The factor is `1 / 2^shift`.
    pub(super) const fn shift(self) -> u32 {
        match self {
            Self::All => 0,
            Self::Half => 1,
            Self::Quarter => 2,
            Self::Eighth => 3,
        }
    }
}

/// The per-row keep factors of a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeepProfile {
    /// Split: the tile is never darkened.
    Full,
    /// Cover: text band with soft edge; `dim` halves the art above it
    /// (paused). `top_band` darkens the status bar's rows the same way.
    Cover { dim: bool, band_top: u32, top_band: bool },
    /// A smooth scrim: untouched above `top`, then fading linearly toward
    /// `toward`, reaching `alpha` (of 256) on row `last` and below.
    Ramp { top: u32, last: u32, alpha: u16, toward: Rgb8 },
}

impl KeepProfile {
    /// What panel row `panel_y` of the art is multiplied and offset by.
    fn shade(self, panel_y: u32) -> Shade {
        let banded = |k: Keep| Shade::new(256 >> k.shift(), [0; 3]);
        match self {
            Self::Full => banded(Keep::All),
            Self::Cover { dim, band_top, top_band } => banded(cover_keep(panel_y, band_top, dim, top_band)),
            Self::Ramp { top, last, alpha, toward } => {
                let span = last.saturating_sub(top).max(1);
                let into = panel_y.saturating_sub(top).min(span);
                let a = (u32::from(alpha).min(256) * into + span / 2) / span;
                Shade::new(256 - a, toward)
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
enum Framed {
    /// Outside the rounded corner: the ground shows.
    Outside,
    /// The 565 value of a partly covered or ringed pixel.
    Edge(u16),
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
        let alpha = ((permille.min(1000) * 256 + 500) / 1000) as u16;
        self.keep = KeepProfile::Ramp { top: rows.start, last: rows.end.saturating_sub(1), alpha, toward };
        self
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
}

/// One frame's art layer: a placement plus the borrowed image.
#[derive(Debug, Clone, Copy)]
pub struct ArtLayer<'a> {
    placement: ArtPlacement,
    pixels: ArtPixels<'a>,
    backdrop: Option<&'a ArtField>,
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

#[inline]
fn pack666(q: [u32; 3], threshold: u8, out: &mut [u8]) {
    for (o, c) in out.iter_mut().zip(q) {
        *o = (quantise11(c, 6, threshold) << 2) as u8;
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

impl<'a> ArtLayer<'a> {
    /// `None` when the image does not match the placement's size.
    #[must_use]
    pub fn new(placement: ArtPlacement, art: &IdleArt<'a>) -> Option<Self> {
        let fits = u32::from(art.w) == placement.w && u32::from(art.h) == placement.h && art.pixels.holds((placement.w * placement.h) as usize);
        fits.then_some(Self { placement, pixels: art.pixels, backdrop: None })
    }

    /// The same layer with `field` behind everything outside the art rect.
    #[must_use]
    pub(crate) fn with_backdrop(mut self, field: Option<&'a ArtField>) -> Self {
        self.backdrop = field;
        self
    }

    #[must_use]
    pub(super) const fn backdrop(&self) -> Option<&'a ArtField> {
        self.backdrop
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

    /// Writes the darkened, dithered art into rows `y0..y1` of a 565
    /// framebuffer `width` pixels wide. Outside the art rect, pixels are left
    /// alone unless there is a backdrop, which replaces [`ART_KEY`] ones.
    pub(super) fn compose_565(&self, fb: &mut [u16], width: u32, y0: u32, y1: u32) {
        let p = self.placement;
        if let Some(ground) = self.backdrop.map(GroundRef::Field) {
            for y in y0..y1 {
                let start = y as usize * width as usize;
                let Some(row) = fb.get_mut(start..start + width as usize) else { break };
                let (a, b) = self.tile_columns(y, width);
                ground.resolve565(y, 0, a, row);
                ground.resolve565(y, b, width, row);
            }
        }
        let (w, aw) = (width as usize, p.w as usize);
        for y in y0.max(p.y)..y1.min(p.y + p.h) {
            let at = y as usize * w + p.x as usize;
            let Some(out) = fb.get_mut(at..at + aw) else { return };
            let src = (y - p.y) as usize * aw;
            let shade = p.keep.shade(y);
            let thresholds = dither_row(y);
            let columns = out.iter_mut().zip(thresholds.iter().cycle().skip(p.x as usize % DITHER_SIDE));
            match self.pixels {
                // Undarkened 565 art is already on the output grid.
                ArtPixels::Rgb565(px) if shade.keep == 256 => out.copy_from_slice(&px[src..src + aw]),
                ArtPixels::Rgb565(px) => {
                    for ((o, &t), &s) in columns.zip(&px[src..src + aw]) {
                        let (r, g, b) = split565(s);
                        *o = pack565(shade.apply([r << 3, g << 2, b << 3]), t);
                    }
                }
                ArtPixels::Rgb888(px) => {
                    for ((o, &t), s) in columns.zip(px[3 * src..3 * (src + aw)].chunks_exact(3)) {
                        *o = pack565(shade.apply([s[0].into(), s[1].into(), s[2].into()]), t);
                    }
                }
            }
            let Some(ground) = self.backdrop.map(GroundRef::Field) else { continue };
            for lx in self.edge_columns(y - p.y) {
                let x = p.x + lx;
                match self.framed(ground, x, y) {
                    Some(Framed::Edge(v)) => out[lx as usize] = v,
                    Some(Framed::Outside) => out[lx as usize] = ground.sample565(x, y, KEY_FIELD),
                    None => {}
                }
            }
        }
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
        let p = self.placement;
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

    /// What the frame makes of panel pixel (`x`, `y`) inside the art rect;
    /// `None` where it is plain art.
    fn framed(&self, ground: GroundRef<'_>, x: u32, y: u32) -> Option<Framed> {
        let p = self.placement;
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
        let covered = outer.coverage(lx as i32, ly as i32, None);
        if covered == 0 {
            return Some(Framed::Outside);
        }
        let ring = if p.frame.ring_alpha == 0 { 0 } else { outer.coverage(lx as i32, ly as i32, Some(&outer.inset(RING_16))) };
        if covered == COVERED && ring == 0 {
            return None;
        }
        let art = p.keep.shade(y).apply(self.source((ly * p.w + lx) as usize));
        let behind = ground.q11_at(x, y);
        let (full, white) = (u32::from(u8::MAX) * COVERED, u32::from(u8::MAX) << 3);
        let lit = u32::from(p.frame.ring_alpha) * ring;
        let mixed = core::array::from_fn(|c| {
            let base = (behind[c] * (COVERED - covered) + art[c] * covered + COVERED / 2) / COVERED;
            (base * (full - lit) + white * lit + full / 2) / full
        });
        Some(Framed::Edge(unkey(pack565(mixed, dither_row(y)[x as usize % DITHER_SIDE]))))
    }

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
        for (i, o) in row[a as usize..b as usize].iter_mut().enumerate() {
            if *o == ART_KEY {
                *o = unkey(pack565(shade.apply(self.source(src + i)), thresholds[(a as usize + i) % DITHER_SIDE]));
            }
        }
    }

    /// Fills `rows` panel rows starting at `y0` as 3 bytes per pixel (R, G, B,
    /// six significant bits in D7..D2) from the framebuffer `fb` (`width`
    /// pixels per row): art where `fb` holds [`ART_KEY`] inside the art rect,
    /// the backdrop (if any) where it holds it outside, the UI pixel
    /// otherwise. Returns the bytes written, or 0 if `out` is too
    /// small or the rows are not inside `fb`.
    pub fn compose_rows666(&self, fb: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
        rows666(self.backdrop.map(GroundRef::Field), Some(self), fb, width, y0, rows, out)
    }

    /// Overwrites the [`ART_KEY`] pixels of one expanded row that lie inside
    /// the art rect.
    fn keys_to_art666(&self, ground: Option<GroundRef<'_>>, y: u32, ui: &[u16], out: &mut [u8]) {
        let p = self.placement;
        let (a, b) = self.tile_columns(y, ui.len() as u32);
        if a == b {
            return;
        }
        let (x, aw) = (p.x as usize, p.w as usize);
        let art_at = (y - p.y) as usize * aw;
        let shade = p.keep.shade(y);
        let thresholds = dither_row(y);
        let columns = ui[x..x + aw].iter().zip(out[3 * x..3 * (x + aw)].chunks_exact_mut(3)).zip(thresholds.iter().cycle().skip(x % DITHER_SIDE));
        match self.pixels {
            ArtPixels::Rgb565(px) => {
                for (((&u, o), &t), &s) in columns.zip(&px[art_at..art_at + aw]) {
                    if u == ART_KEY {
                        let (r, g, b) = split565(s);
                        pack666(shade.apply([widen5(r) << 2, g << 2, widen5(b) << 2]), t, o);
                    }
                }
            }
            ArtPixels::Rgb888(px) => {
                for (((&u, o), &t), s) in columns.zip(px[3 * art_at..3 * (art_at + aw)].chunks_exact(3)) {
                    if u == ART_KEY {
                        pack666(shade.apply([s[0].into(), s[1].into(), s[2].into()]), t, o);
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
        for (&s, o) in ui.iter().zip(out.chunks_exact_mut(3)) {
            expand666(s, o);
        }
        let (a, b) = art.map_or((width, width), |l| l.tile_columns(y, width));
        if let Some(ground) = ground {
            ground.resolve666(y, 0, a, ui, out);
            ground.resolve666(y, b, width, ui, out);
            // Inside the art rect, lift keys are still the ground's. One walk
            // over their span; the art then overwrites its own keys.
            let inside = &ui[a as usize..b as usize];
            let lift = |&u: &u16| u != ART_KEY && is_key(u);
            if let (Some(first), Some(last)) = (inside.iter().position(lift), inside.iter().rposition(lift)) {
                ground.resolve666(y, a + first as u32, a + last as u32 + 1, ui, out);
            }
        }
        if let Some(art) = art {
            art.keys_to_art666(ground, y, ui, out);
        }
    }
    len * 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeSet;
    use alloc::vec;
    use alloc::vec::Vec;

    const W: u32 = 320;
    const H: u32 = 240;
    const N: usize = (W * H) as usize;

    fn cover(dim: bool) -> ArtPlacement {
        ArtPlacement { x: 0, y: 0, w: W, h: H, keep: KeepProfile::Cover { dim, band_top: super::super::idle_art::COVER_BAND_TOP, top_band: false }, frame: TileFrame::SQUARE }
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

    #[test]
    fn no_theme_colour_is_a_key_colour() {
        // Read the palette from the source so a newly added colour is covered.
        let src = include_str!("theme.rs");
        let mut seen = 0;
        for tail in src.split("Rgb565::new(").skip(1) {
            let mut n = tail.split(')').next().unwrap().split(',').map(|v| v.trim().parse::<u16>().expect("literal channel"));
            let (r, g, b) = (n.next().unwrap(), n.next().unwrap(), n.next().unwrap());
            assert!(!is_key((r << 11) | (g << 5) | b), "theme colour ({r}, {g}, {b}) collides with a paint key");
            seen += 1;
        }
        assert!(seen >= 12, "palette not found in theme.rs ({seen})");
        assert!(!src.contains("Rgb565::MAGENTA") && !src.contains("CSS_"), "named colours would escape this check");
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

            let mut whole = vec![0u16; N];
            l.compose_565(&mut whole, W, 0, H);
            let mut band = vec![0u16; N];
            l.compose_565(&mut band, W, 207, 230);
            let rows = 207 * W as usize..230 * W as usize;
            assert_eq!(band[rows.clone()], whole[rows]);
            assert!(band[..207 * W as usize].iter().all(|&p| p == 0));
        }
    }

    #[test]
    fn keep_factors_follow_the_cover_rows() {
        let l = |dim| cover(dim).keep;
        let kept = |p: KeepProfile, y| p.shade(y).keep;
        for (y, playing, paused) in [(0, Keep::All, Keep::Half), (155, Keep::All, Keep::Half), (156, Keep::Half, Keep::Half), (158, Keep::Half, Keep::Half), (159, Keep::Quarter, Keep::Quarter), (161, Keep::Quarter, Keep::Quarter), (162, Keep::Eighth, Keep::Eighth), (239, Keep::Eighth, Keep::Eighth)] {
            let want = |k: Keep| 256 >> k.shift();
            assert_eq!((kept(l(false), y), kept(l(true), y)), (want(playing), want(paused)), "row {y}");
        }
        assert_eq!(kept(KeepProfile::Full, 200), 256);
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

            let mut fb = vec![0u16; N];
            l.compose_565(&mut fb, W, 0, H);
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
            let mut fb = vec![0u16; N];
            l.compose_565(&mut fb, W, 0, H);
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
