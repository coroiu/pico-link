//! The art cross-fade kernel (bead `pico-link-u4vc.4`, P1a of the Cover
//! transition; design: Fern's DESIGN v1 section 5 and v2 section 8 on
//! `pico-link-u4vc`).
//!
//! Host-only for now: nothing references it from the app or the firmware. It
//! composes up to two art layers (old under new), each scaled by a nearest
//! 16.16 sampler into a destination rectangle and blended with an 0..=256
//! alpha, over a flat ground, then applies the placement's own scrim, then
//! dithers and packs, as the normal art path ([`ArtLayer`](super::art_layer::ArtLayer))
//! does. It is a PURE FUNCTION of (frame, panel x, panel y): the ordered
//! dither is indexed by panel position, so a partial repaint reproduces the
//! full frame bit for bit.
//!
//! Invariant X1: a frame whose only visible layer is the whole placement at
//! alpha 256, unscaled, is byte-equal to the normal art path (tested for both
//! outputs and both pixel formats).
//!
//! Not here, on purpose: the UI layer, the tile frame (rounded Split corners),
//! the cover-field ground, App state. `art_layer.rs` is untouched (new
//! functions only, the objdump-identity policy).
//!
//! # Row plan and cost (per output pixel, fixed point, no float, no divide)
//!
//! Each panel row is split into at most five spans: ground, one layer, both
//! layers, the other layer, ground. Per span type, counting the work in the
//! pixel loop (`mul` = 32-bit multiply, `alu` = add/shift/min/sub/or, `ld`
//! = source load, `st` = output store; `ph` = the dither phase `x & 7`):
//!
//! | span | mul | alu | ld | st | notes |
//! |---|---|---|---|---|---|
//! | ground | 0 | 1 | 0 | 3 (666) / 1 (565) | copy of an 8-px pattern built once per row |
//! | single, unit step (push) | 3 | 3 x 3 + ~2 | 3 (888) / 1 (565) | 3 / 1 | alpha, ground and scrim folded into ONE shade: `(s*keep' + add') >> 5`, dither add, `>> 5`, `min 63`, `<< 2` |
//! | single, 16.16 step (scale) | 3 | as above + 2 | as above | 3 / 1 | plus the DDA: `idx = pos >> 16; pos += step` |
//! | overlap, 16.16 steps | 6 | 3 x 4 + ~5 | 2 x (3 or 1) | 3 / 1 | `(o*wo + n*wn + base) >> 13` with the weights and the scrim folded per span; two DDAs |
//!
//! The 565 pixel format adds 3 shifts and 2 ors to unpack a source pixel
//! (666 path: 3 shifts, 1 replicate), and the 565 pack replaces `<< 2` by
//! three shifts and two ors plus `unkey`. Per row: one scrim shade, up to
//! two source-row copies (the segments of [`row_segments`]), the 8-px
//! ground pattern, five span set-ups (a few multiplies, no divide). Per
//! frame: two divides ([`XfadeLayer::new`] computes the 16.16 steps).

// Colour channels and coordinates keep their conventional names; the fixed
// point casts are range-checked by construction (see each bound).
#![allow(clippy::many_single_char_names, clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss, clippy::inline_always)]

use super::art_layer::{dither_row, ArtPixels, ArtPlacement, KeepProfile, TileFrame, DITHER_SIDE, ROW_SCRATCH};
use super::backdrop::{unkey, Rgb8};

/// Alpha of a fully visible layer.
const OPAQUE: u32 = 256;
/// `1.0` in the 16.16 sampler.
const ONE: u32 = 1 << 16;
/// The easing parameter at the end of a transition (Q15).
pub const P_ONE: u32 = 1 << 15;
/// Steps the goldens divide a transition into (Fern v2 section 9).
pub const STEPS: u32 = 32;

/// A destination rectangle in panel pixels. May extend past the clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DstRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// One image to composite: borrowed pixels, the size they hold, where they
/// land and how visible they are.
#[derive(Debug, Clone, Copy)]
pub struct XfadeLayer<'a> {
    pixels: ArtPixels<'a>,
    src_w: u32,
    dst: DstRect,
    alpha: u32,
    /// Source pixels per destination pixel, 16.16 (`(src << 16) / dst`).
    step_u: u32,
    step_v: u32,
}

impl<'a> XfadeLayer<'a> {
    /// `None` when the pixels are not `src_w` x `src_h`, the source is wider
    /// than one staged row ([`ROW_SCRATCH`] pixels) or taller than 4096, or
    /// the destination is empty. `alpha` is clamped to 0..=256.
    #[must_use]
    pub fn new(pixels: ArtPixels<'a>, src_w: u32, src_h: u32, dst: DstRect, alpha: u16) -> Option<Self> {
        let fits = src_w > 0 && src_h > 0 && src_w as usize <= ROW_SCRATCH && src_h <= 4096 && dst.w > 0 && dst.h > 0 && dst.w <= 4096 && dst.h <= 4096;
        let count = (src_w as usize).checked_mul(src_h as usize)?;
        (fits && pixels.holds(count)).then(|| Self {
            pixels,
            src_w,
            dst,
            alpha: u32::from(alpha).min(OPAQUE),
            step_u: (src_w << 16) / dst.w,
            step_v: (src_h << 16) / dst.h,
        })
    }

    /// The same layer at another opacity.
    #[must_use]
    pub fn with_alpha(mut self, alpha: u16) -> Self {
        self.alpha = u32::from(alpha).min(OPAQUE);
        self
    }
}

/// Everything one transition frame draws inside the placement's rectangle.
#[derive(Debug, Clone, Copy)]
pub struct XfadeFrame<'a> {
    /// The art placement: its rectangle is the clip, its keep profile the scrim.
    pub placement: ArtPlacement,
    /// The flat colour behind both layers (8-bit scale).
    pub ground: Rgb8,
    /// `[old, new]`: the new layer is composited over the old. Both must have
    /// the same pixel format.
    pub layers: [Option<XfadeLayer<'a>>; 2],
    /// Width of the panel rows the output covers.
    pub panel_w: u32,
}

/// What the row compositor reads of one layer on one panel row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LayerRow {
    /// Panel columns `x0..x1` of the clip that the layer covers on this row.
    x0: u32,
    x1: u32,
    /// 16.16 source column of panel column `x0`.
    pos0: u32,
    /// First source column the span reads (`pos0 >> 16`).
    u_lo: u32,
    /// Source row.
    v: u32,
    /// Pixel index of (`u_lo`, `v`) in the layer's pixels, and pixels staged.
    offset: usize,
    count: usize,
}

/// The source pixels one output row needs from one layer: a contiguous run,
/// so the caller can prefetch it as one (pointer, length) pair. A row has at
/// most two, one per layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSegment {
    /// 0 = old (under), 1 = new (over).
    pub layer: usize,
    /// Index of the first pixel in the layer's pixel slice.
    pub pixel_offset: usize,
    /// Pixels in the run.
    pub pixels: usize,
}

fn layer_row(l: &XfadeLayer<'_>, clip_x0: u32, clip_x1: u32, y: u32) -> Option<LayerRow> {
    let (dy, dh) = (i64::from(l.dst.y), i64::from(l.dst.h));
    let ry = i64::from(y) - dy;
    if l.alpha == 0 || ry < 0 || ry >= dh {
        return None;
    }
    let x0 = i64::from(l.dst.x).max(i64::from(clip_x0));
    let x1 = (i64::from(l.dst.x) + i64::from(l.dst.w)).min(i64::from(clip_x1));
    if x0 >= x1 {
        return None;
    }
    // ry < 4096 and step_v < 2^24, so the products fit in u32.
    let v = ((ry as u32) * l.step_v + l.step_v / 2) >> 16;
    let first = (x0 - i64::from(l.dst.x)) as u32;
    let pos0 = first * l.step_u + l.step_u / 2;
    let u_lo = pos0 >> 16;
    let u_hi = (pos0 + ((x1 - x0) as u32 - 1) * l.step_u) >> 16;
    Some(LayerRow {
        x0: x0 as u32,
        x1: x1 as u32,
        pos0,
        u_lo,
        v,
        offset: (v * l.src_w + u_lo) as usize,
        count: (u_hi - u_lo + 1) as usize,
    })
}

/// The source runs panel row `y` needs: the row-prefetch contract (at most
/// two segments per output row, one per visible layer).
#[must_use]
pub fn row_segments(frame: &XfadeFrame<'_>, y: u32) -> [Option<RowSegment>; 2] {
    let p = frame.placement;
    core::array::from_fn(|i| {
        let l = frame.layers[i].as_ref()?;
        if y < p.y || y >= p.y + p.h {
            return None;
        }
        let r = layer_row(l, p.x, p.x + p.w, y)?;
        Some(RowSegment { layer: i, pixel_offset: r.offset, pixels: r.count })
    })
}

// --- scrim --------------------------------------------------------------

/// The placement's scrim on panel row `y`: `keep` (0..=256) of what is below,
/// the rest `toward`. The same arithmetic as the normal path's per-row shade.
fn row_keep(keep: KeepProfile, y: u32) -> (u32, [u32; 3]) {
    match keep {
        KeepProfile::Full => (256, [0; 3]),
        KeepProfile::Scrim { top, last, alpha, toward, ceiling, head_solid, head_end, head_alpha } => {
            let span = last.saturating_sub(top).max(1);
            let into = y.saturating_sub(top).min(span);
            let foot = (u32::from(alpha) * into + span / 2) / span;
            let fade = head_end.saturating_sub(head_solid).max(1);
            let left = head_end.saturating_sub(y).min(fade);
            let head = (u32::from(head_alpha) * left + fade / 2) / fade;
            ((256 - foot.max(head)).min(u32::from(ceiling)), toward.map(u32::from))
        }
    }
}

/// One layer over the ground, then the scrim, folded to `q = (s*keep + add) >> 5`
/// (`s` the 8-bit source channel, `q` 11-bit). `alpha` 0 is the ground alone.
#[derive(Debug, Clone, Copy)]
struct Fold1 {
    keep: u32,
    add: [u32; 3],
}

impl Fold1 {
    fn new(alpha: u32, keep: u32, toward: [u32; 3], ground: [u32; 3]) -> Self {
        Self { keep: (alpha * keep) >> 8, add: core::array::from_fn(|c| ((ground[c] * (OPAQUE - alpha) * keep) >> 8) + toward[c] * (256 - keep)) }
    }

    #[inline(always)]
    fn q(self, s: [u32; 3]) -> [u32; 3] {
        [(s[0] * self.keep + self.add[0]) >> 5, (s[1] * self.keep + self.add[1]) >> 5, (s[2] * self.keep + self.add[2]) >> 5]
    }
}

/// New over old over the ground, then the scrim, folded to
/// `q = (o*wo + n*wn + base) >> 13` (weights at 2^16 scale).
#[derive(Debug, Clone, Copy)]
struct Fold2 {
    wo: u32,
    wn: u32,
    base: [u32; 3],
}

impl Fold2 {
    fn new(alpha_old: u32, alpha_new: u32, keep: u32, toward: [u32; 3], ground: [u32; 3]) -> Self {
        let (wg, wo, wn) = ((OPAQUE - alpha_old) * (OPAQUE - alpha_new), alpha_old * (OPAQUE - alpha_new), OPAQUE * alpha_new);
        Self {
            wo: (wo * keep) >> 8,
            wn: (wn * keep) >> 8,
            base: core::array::from_fn(|c| ((u64::from(ground[c]) * u64::from(wg) * u64::from(keep)) >> 8) as u32 + toward[c] * (256 - keep) * 256),
        }
    }

    #[inline(always)]
    fn q(self, o: [u32; 3], n: [u32; 3]) -> [u32; 3] {
        [(o[0] * self.wo + n[0] * self.wn + self.base[0]) >> 13, (o[1] * self.wo + n[1] * self.wn + self.base[1]) >> 13, (o[2] * self.wo + n[2] * self.wn + self.base[2]) >> 13]
    }
}

// --- output formats and source formats ------------------------------------

/// How an 11-bit colour is dithered and stored.
trait Pack {
    /// Output element: bytes (666) or 16-bit words (565).
    type Out: Copy + Default;
    /// Elements per pixel.
    const W: usize;
    /// Whether a 565 source widens red/blue by replication (the 666 path) or
    /// shifts (the 565 path), as the normal paths do.
    const WIDEN: bool;
    /// The dither threshold at the precision the store uses.
    fn th(threshold: u8) -> u32;
    fn store(out: &mut [Self::Out], x: usize, q: [u32; 3], t: u32);
}

struct Pack666;
struct Pack565;

impl Pack for Pack666 {
    type Out = u8;
    const W: usize = 3;
    const WIDEN: bool = true;
    #[inline(always)]
    fn th(threshold: u8) -> u32 {
        u32::from(threshold) >> 3
    }
    #[inline(always)]
    fn store(out: &mut [u8], x: usize, q: [u32; 3], t: u32) {
        let o = &mut out[3 * x..3 * x + 3];
        o[0] = (((q[0] + t) >> 5).min(63) << 2) as u8;
        o[1] = (((q[1] + t) >> 5).min(63) << 2) as u8;
        o[2] = (((q[2] + t) >> 5).min(63) << 2) as u8;
    }
}

impl Pack for Pack565 {
    type Out = u16;
    const W: usize = 1;
    const WIDEN: bool = false;
    #[inline(always)]
    fn th(threshold: u8) -> u32 {
        u32::from(threshold) >> 2
    }
    #[inline(always)]
    fn store(out: &mut [u16], x: usize, q: [u32; 3], t: u32) {
        let (r, g, b) = (((q[0] + t) >> 6).min(31), ((q[1] + (t >> 1)) >> 5).min(63), ((q[2] + t) >> 6).min(31));
        out[x] = unkey(((r << 11) | (g << 5) | b) as u16);
    }
}

/// A source pixel format.
trait Source {
    type Elem: Copy + Default;
    fn slice(pixels: ArtPixels<'_>, offset: usize, count: usize) -> Option<&[Self::Elem]>;
    /// Pixel `i` of a staged line on the 8-bit scale.
    fn rgb<P: Pack>(line: &[Self::Elem], i: usize) -> [u32; 3];
}

struct Src565;
struct Src888;

impl Source for Src565 {
    type Elem = u16;
    fn slice(pixels: ArtPixels<'_>, offset: usize, count: usize) -> Option<&[u16]> {
        match pixels {
            ArtPixels::Rgb565(px) => px.get(offset..offset + count),
            ArtPixels::Rgb888(_) => None,
        }
    }
    #[inline(always)]
    fn rgb<P: Pack>(line: &[u16], i: usize) -> [u32; 3] {
        let p = u32::from(line[i]);
        let (r, g, b) = (p >> 11, (p >> 5) & 0x3F, p & 0x1F);
        if P::WIDEN {
            [((r << 1) | (r >> 4)) << 2, g << 2, ((b << 1) | (b >> 4)) << 2]
        } else {
            [r << 3, g << 2, b << 3]
        }
    }
}

impl Source for Src888 {
    type Elem = u8;
    fn slice(pixels: ArtPixels<'_>, offset: usize, count: usize) -> Option<&[u8]> {
        match pixels {
            ArtPixels::Rgb888(px) => px.get(3 * offset..3 * (offset + count)),
            ArtPixels::Rgb565(_) => None,
        }
    }
    #[inline(always)]
    fn rgb<P: Pack>(line: &[u8], i: usize) -> [u32; 3] {
        [line[3 * i].into(), line[3 * i + 1].into(), line[3 * i + 2].into()]
    }
}

// --- the row compositor ---------------------------------------------------

/// Everything that is the same across the spans of one row.
struct RowCtx<'r> {
    th: &'r [u32; DITHER_SIDE],
    keep: u32,
    toward: [u32; 3],
    ground: [u32; 3],
}

#[inline(always)]
fn ground_span<P: Pack>(c: &RowCtx<'_>, a: u32, b: u32, out: &mut [P::Out]) {
    // The ground is constant, so its 8 dither phases are packed once.
    let q = Fold1::new(0, c.keep, c.toward, c.ground).q([0; 3]);
    let mut pat = [P::Out::default(); 3 * DITHER_SIDE];
    for ph in 0..DITHER_SIDE {
        P::store(&mut pat, ph, q, c.th[ph]);
    }
    for x in a as usize..b as usize {
        let ph = x & 7;
        out[P::W * x..P::W * (x + 1)].copy_from_slice(&pat[P::W * ph..P::W * (ph + 1)]);
    }
}

#[inline(always)]
fn single_span<S: Source, P: Pack>(c: &RowCtx<'_>, l: &XfadeLayer<'_>, r: &LayerRow, line: &[S::Elem], (a, b): (u32, u32), out: &mut [P::Out]) {
    let f = Fold1::new(l.alpha, c.keep, c.toward, c.ground);
    if l.step_u == ONE {
        // Unit step (push): the source column is the panel column plus a constant.
        let base = (a - r.x0) as usize;
        for x in a as usize..b as usize {
            P::store(out, x, f.q(S::rgb::<P>(line, base + x - a as usize)), c.th[x & 7]);
        }
    } else {
        let mut pos = r.pos0 + (a - r.x0) * l.step_u;
        for x in a as usize..b as usize {
            let i = ((pos >> 16) - r.u_lo) as usize;
            pos += l.step_u;
            P::store(out, x, f.q(S::rgb::<P>(line, i)), c.th[x & 7]);
        }
    }
}

#[inline(always)]
fn overlap_span<S: Source, P: Pack>(c: &RowCtx<'_>, ls: [&XfadeLayer<'_>; 2], rs: [&LayerRow; 2], lines: [&[S::Elem]; 2], (a, b): (u32, u32), out: &mut [P::Out]) {
    let f = Fold2::new(ls[0].alpha, ls[1].alpha, c.keep, c.toward, c.ground);
    let mut pos = [rs[0].pos0 + (a - rs[0].x0) * ls[0].step_u, rs[1].pos0 + (a - rs[1].x0) * ls[1].step_u];
    for x in a as usize..b as usize {
        let io = ((pos[0] >> 16) - rs[0].u_lo) as usize;
        let i_n = ((pos[1] >> 16) - rs[1].u_lo) as usize;
        pos[0] += ls[0].step_u;
        pos[1] += ls[1].step_u;
        P::store(out, x, f.q(S::rgb::<P>(lines[0], io), S::rgb::<P>(lines[1], i_n)), c.th[x & 7]);
    }
}

/// Composes panel row `y` into `out` (a whole panel row; only the clip
/// columns are written).
fn row<S: Source, P: Pack>(f: &XfadeFrame<'_>, y: u32, scratch: [&mut [S::Elem]; 2], out: &mut [P::Out]) {
    let p = f.placement;
    if y < p.y || y >= p.y + p.h {
        return;
    }
    let (keep, toward) = row_keep(p.keep, y);
    let thr = dither_row(y);
    let th: [u32; DITHER_SIDE] = core::array::from_fn(|i| P::th(thr[i]));
    let ctx = RowCtx { th: &th, keep, toward, ground: f.ground.map(u32::from) };
    let rows: [Option<LayerRow>; 2] = core::array::from_fn(|i| f.layers[i].as_ref().and_then(|l| layer_row(l, p.x, p.x + p.w, y)));
    // Stage each layer's run once, through the one copy seam.
    let [s0, s1] = scratch;
    let mut staged = [0usize; 2];
    for (i, (r, s)) in rows.iter().zip([s0 as &mut [S::Elem], s1]).enumerate() {
        if let (Some(r), Some(l)) = (r, f.layers[i].as_ref()) {
            if let Some(src) = S::slice(l.pixels, r.offset, r.count) {
                s[..src.len()].copy_from_slice(src);
                staged[i] = src.len();
            }
        }
    }
    // Span boundaries: the clip edges and each layer's covered columns.
    let mut xs = [p.x, p.x + p.w, 0, 0, 0, 0];
    let mut n = 2;
    for r in rows.iter().flatten() {
        xs[n] = r.x0;
        xs[n + 1] = r.x1;
        n += 2;
    }
    xs[..n].sort_unstable();
    let [l0, l1] = [&*s0, &*s1];
    let lines = [&l0[..staged[0]], &l1[..staged[1]]];
    for w in xs[..n].windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        let covers = |r: &Option<LayerRow>| -> Option<LayerRow> { (*r).filter(|r| r.x0 <= a && b <= r.x1) };
        match (covers(&rows[0]), covers(&rows[1])) {
            (None, None) => ground_span::<P>(&ctx, a, b, out),
            (Some(r), None) => single_span::<S, P>(&ctx, f.layers[0].as_ref().unwrap_or_else(|| unreachable!()), &r, lines[0], (a, b), out),
            (None, Some(r)) => single_span::<S, P>(&ctx, f.layers[1].as_ref().unwrap_or_else(|| unreachable!()), &r, lines[1], (a, b), out),
            (Some(ro), Some(rn)) => {
                let (Some(lo), Some(ln)) = (f.layers[0].as_ref(), f.layers[1].as_ref()) else { unreachable!() };
                overlap_span::<S, P>(&ctx, [lo, ln], [&ro, &rn], lines, (a, b), out);
            }
        }
    }
}

/// The frame's single pixel format, or `None` for mixed formats. A frame
/// with no layer is ground only and takes either.
fn format_of(f: &XfadeFrame<'_>) -> Option<bool> {
    let mut wide = None;
    for l in f.layers.iter().flatten() {
        let is565 = matches!(l.pixels, ArtPixels::Rgb565(_));
        if *wide.get_or_insert(is565) != is565 {
            return None;
        }
    }
    Some(wide.unwrap_or(false))
}

/// Whether the frame can be composed at all: a square-cornered placement
/// inside a `panel_w` panel and a single source format.
fn usable(f: &XfadeFrame<'_>) -> Option<bool> {
    let p = f.placement;
    (p.frame == TileFrame::SQUARE && f.panel_w > 0 && p.x + p.w <= f.panel_w).then(|| format_of(f)).flatten()
}

fn run<P: Pack>(f: &XfadeFrame<'_>, wide: bool, y0: u32, rows: u32, out: &mut [P::Out]) {
    let stride = P::W * f.panel_w as usize;
    if wide {
        let mut s = ([0u16; ROW_SCRATCH], [0u16; ROW_SCRATCH]);
        for (r, line) in out.chunks_exact_mut(stride).take(rows as usize).enumerate() {
            row::<Src565, P>(f, y0 + r as u32, [&mut s.0, &mut s.1], line);
        }
    } else {
        let mut s = ([0u8; 3 * ROW_SCRATCH], [0u8; 3 * ROW_SCRATCH]);
        for (r, line) in out.chunks_exact_mut(stride).take(rows as usize).enumerate() {
            row::<Src888, P>(f, y0 + r as u32, [&mut s.0, &mut s.1], line);
        }
    }
}

/// Composes panel rows `y0..y0 + rows` as 3 bytes per pixel (R, G, B, six
/// bits in D7..D2), `panel_w` pixels per row, writing only the clip
/// columns of the clip rows. Returns the bytes the rows span, or 0 if `out` is too
/// small, the frame mixes pixel formats, the placement is framed or does not
/// fit the panel.
#[must_use]
pub fn compose_rows666(frame: &XfadeFrame<'_>, y0: u32, rows: u32, out: &mut [u8]) -> usize {
    let Some(len) = 3usize.checked_mul(frame.panel_w as usize).and_then(|n| n.checked_mul(rows as usize)) else { return 0 };
    let (Some(wide), Some(out)) = (usable(frame), out.get_mut(..len)) else { return 0 };
    run::<Pack666>(frame, wide, y0, rows, out);
    len
}

/// Composes panel row `y` as RGB565 into `row` (`panel_w` pixels), writing only
/// the clip columns. No written pixel equals the key colour. Returns the
/// pixels written to (`panel_w`), or 0 as [`compose_rows666`].
#[must_use]
pub fn compose_row565(frame: &XfadeFrame<'_>, y: u32, row: &mut [u16]) -> usize {
    let (Some(wide), Some(row)) = (usable(frame), row.get_mut(..frame.panel_w as usize)) else { return 0 };
    run::<Pack565>(frame, wide, y, 1, row);
    row.len()
}

// --- frame parameters: a pure function of a step index ----------------------

/// The two transitions the design compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// Old slides out left and fades, new slides in from the right and fades
    /// in; unscaled, so every pixel is one layer.
    Push,
    /// Old shrinks (1 -> 0.5, anchored left, vertically centred) and fades,
    /// new grows (0.5 -> 1, anchored right) and fades in; both scales sum to 1.5.
    Scale,
}

/// Ease-out cubic `1 - (1 - k/steps)^3` in Q15 (0..=[`P_ONE`]); exact at both ends.
#[must_use]
pub fn ease_out_cubic_q15(k: u32, steps: u32) -> u32 {
    let k = k.min(steps.max(1));
    let left = P_ONE - (u64::from(k) * u64::from(P_ONE) / u64::from(steps.max(1))) as u32;
    let cubed = (((u64::from(left) * u64::from(left)) >> 15) * u64::from(left)) >> 15;
    P_ONE - cubed as u32
}

/// Where each layer goes at one step, and its alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionStep {
    pub old: (DstRect, u16),
    pub new: (DstRect, u16),
}

/// Frame `k` of `steps` of `variant` inside `clip`. At `k == 0` the old image
/// fills the clip alone; at `k == steps` the new one does (X1).
#[must_use]
pub fn transition_step(variant: Variant, k: u32, steps: u32, clip: DstRect) -> TransitionStep {
    let p = ease_out_cubic_q15(k, steps);
    let fade_in = ((p + 64) >> 7) as u16;
    let (old_alpha, new_alpha) = (256 - fade_in, fade_in);
    let (w, h) = (clip.w, clip.h);
    let (old, new) = match variant {
        Variant::Push => {
            let d = ((u64::from(w) * u64::from(p)) >> 15) as i32;
            (DstRect { x: clip.x - d, ..clip }, DstRect { x: clip.x + w as i32 - d, ..clip })
        }
        Variant::Scale => {
            let shrink = |q: u32, n: u32| n - ((u64::from(n) * u64::from(q)) >> 16) as u32;
            let (ow, oh) = (shrink(p, w), shrink(p, h));
            let (nw, nh) = (shrink(P_ONE - p, w), shrink(P_ONE - p, h));
            (
                DstRect { x: clip.x, y: clip.y + ((h - oh) >> 1) as i32, w: ow, h: oh },
                DstRect { x: clip.x + (w - nw) as i32, y: clip.y + ((h - nh) >> 1) as i32, w: nw, h: nh },
            )
        }
    };
    TransitionStep { old: (old, old_alpha), new: (new, new_alpha) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::art_layer::{ArtLayer, ART_KEY};
    use crate::render::backdrop::Backdrop;
    use crate::render::idle_view::IdleArt;
    use embedded_graphics::pixelcolor::Rgb565;

    fn lcg(seed: &mut u32) -> u32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *seed >> 8
    }

    /// A deterministic busy image: gradients, stripes and noise.
    fn art888(w: u32, h: u32, seed: u32) -> Vec<u8> {
        let mut s = seed;
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let n = (lcg(&mut s) & 15) as u32;
                v.extend([((x * 255 / w) + n).min(255) as u8, ((y * 255 / h) + n).min(255) as u8, if (x / 8 + y / 8) % 2 == 0 { 200 } else { 30 }]);
            }
        }
        v
    }

    fn art565(w: u32, h: u32, seed: u32) -> Vec<u16> {
        art888(w, h, seed).chunks_exact(3).map(|p| (u16::from(p[0] >> 3) << 11) | (u16::from(p[1] >> 2) << 5) | u16::from(p[2] >> 3)).collect()
    }

    fn placement(w: u32, h: u32) -> ArtPlacement {
        use crate::render::idle_view::{IdleLayout, IdleViewContent, LevelMeter};
        let view = IdleViewContent {
            layout: IdleLayout::Cover,
            track_id: 0,
            title: String::new(),
            artist: None,
            playing: true,
            muted: false,
            progress: None,
            art666: true,
            meter: LevelMeter::Off,
            bar: None,
            codec: None,
            toast: None,
            mic_live: false,
        };
        let px = vec![0u8; (w * h * 3) as usize];
        let art = IdleArt { pixels: ArtPixels::Rgb888(&px), w: w as u16, h: h as u16, generation: 0 };
        view.art_layer(w, h, Some(&art)).expect("cover layer").placement()
    }

    fn clip_of(p: ArtPlacement) -> DstRect {
        DstRect { x: p.x as i32, y: p.y as i32, w: p.w, h: p.h }
    }

    fn frame<'a>(p: ArtPlacement, ground: Rgb8, old: Option<XfadeLayer<'a>>, new: Option<XfadeLayer<'a>>) -> XfadeFrame<'a> {
        XfadeFrame { placement: p, ground, layers: [old, new], panel_w: p.x + p.w }
    }

    fn layer<'a>(px: ArtPixels<'a>, p: ArtPlacement, dst: DstRect, alpha: u16) -> XfadeLayer<'a> {
        XfadeLayer::new(px, p.w, p.h, dst, alpha).expect("layer")
    }

    fn normal666(p: ArtPlacement, px: ArtPixels<'_>) -> Vec<u8> {
        let art = IdleArt { pixels: px, w: p.w as u16, h: p.h as u16, generation: 0 };
        let l = ArtLayer::new(p, &art).expect("art layer");
        let fb = vec![ART_KEY; (p.w * p.h) as usize];
        let mut out = vec![0u8; (p.w * p.h * 3) as usize];
        assert_eq!(l.compose_rows666(&fb, p.w, 0, p.h, &mut out), out.len());
        out
    }

    fn normal565(p: ArtPlacement, px: ArtPixels<'_>) -> Vec<u16> {
        let art = IdleArt { pixels: px, w: p.w as u16, h: p.h as u16, generation: 0 };
        let l = ArtLayer::new(p, &art).expect("art layer");
        let backdrop = Backdrop::flat(Rgb565::new(0, 0, 0));
        let ground = backdrop.ground_ref();
        let mut out = Vec::new();
        for y in 0..p.h {
            let mut row = vec![ART_KEY; p.w as usize];
            l.compose_keys565(ground, y, &mut row);
            out.extend(row);
        }
        out
    }

    fn full666(f: &XfadeFrame<'_>) -> Vec<u8> {
        let h = f.placement.y + f.placement.h;
        let mut out = vec![0x77u8; (3 * f.panel_w * h) as usize];
        assert_eq!(compose_rows666(f, 0, h, &mut out), out.len());
        out
    }

    fn full565(f: &XfadeFrame<'_>) -> Vec<u16> {
        let h = f.placement.y + f.placement.h;
        let mut out = Vec::new();
        for y in 0..h {
            let mut row = vec![0x1234u16; f.panel_w as usize];
            assert_eq!(compose_row565(f, y, &mut row), row.len());
            out.extend(row);
        }
        out
    }

    const PANELS: [(u32, u32); 2] = [(320, 240), (240, 240)];

    /// X1: the p = 1 frame is the normal Cover frame, for both variants, both
    /// outputs and both source formats, and the p = 0 frame is the old image.
    #[test]
    fn end_frames_equal_the_normal_cover_frame() {
        for (w, h) in PANELS {
            let p = placement(w, h);
            let (old8, new8) = (art888(w, h, 1), art888(w, h, 2));
            let (old5, new5) = (art565(w, h, 1), art565(w, h, 2));
            for variant in [Variant::Push, Variant::Scale] {
                for (name, o, n) in [("888", ArtPixels::Rgb888(&old8), ArtPixels::Rgb888(&new8)), ("565", ArtPixels::Rgb565(&old5), ArtPixels::Rgb565(&new5))] {
                    for k in [0, STEPS] {
                        let s = transition_step(variant, k, STEPS, clip_of(p));
                        let f = frame(p, [6, 6, 8], Some(layer(o, p, s.old.0, s.old.1)), Some(layer(n, p, s.new.0, s.new.1)));
                        let want = if k == 0 { o } else { n };
                        assert!(full666(&f) == normal666(p, want), "{w}x{h} {variant:?} {name} k={k}: 666 differs");
                        assert!(full565(&f) == normal565(p, want), "{w}x{h} {variant:?} {name} k={k}: 565 differs");
                    }
                }
            }
        }
    }

    /// X1 holds for the other scrim shapes too: paused (dimmed) and a head scrim.
    #[test]
    fn x1_holds_for_dimmed_head_scrim_and_no_scrim() {
        let (w, h) = (320, 240);
        let base = placement(w, h);
        let px = art888(w, h, 9);
        for p in [base.dimmed(), base.with_head_scrim(14..30, 780), base.dimmed().with_head_scrim(14..30, 780)] {
            let f = frame(p, [6, 6, 8], None, Some(layer(ArtPixels::Rgb888(&px), p, clip_of(p), 256)));
            assert!(full666(&f) == normal666(p, ArtPixels::Rgb888(&px)));
            assert!(full565(&f) == normal565(p, ArtPixels::Rgb888(&px)));
        }
    }

    /// A partial compose is the same rows of a full compose, mid-transition,
    /// with overlap and ground spans present.
    #[test]
    fn partial_compose_equals_rows_of_the_full_compose() {
        for (w, h) in PANELS {
            let p = placement(w, h);
            let (old, new) = (art888(w, h, 3), art888(w, h, 4));
            for variant in [Variant::Push, Variant::Scale] {
                for k in [3, 8, 16, 24] {
                    let s = transition_step(variant, k, STEPS, clip_of(p));
                    let f = frame(p, [6, 6, 8], Some(layer(ArtPixels::Rgb888(&old), p, s.old.0, s.old.1)), Some(layer(ArtPixels::Rgb888(&new), p, s.new.0, s.new.1)));
                    let (all, all5) = (full666(&f), full565(&f));
                    let stride = 3 * w as usize;
                    for (y0, rows) in [(0u32, 1u32), (1, 7), (13, 5), (h - 3, 3), (h / 2, 8)] {
                        let mut part = vec![0u8; rows as usize * stride];
                        assert_eq!(compose_rows666(&f, y0, rows, &mut part), part.len());
                        assert!(part == all[y0 as usize * stride..(y0 + rows) as usize * stride], "{w}x{h} {variant:?} k={k} y0={y0} rows={rows}");
                        for r in 0..rows {
                            let mut row = vec![0u16; w as usize];
                            assert_eq!(compose_row565(&f, y0 + r, &mut row), w as usize);
                            assert!(row == all5[(y0 + r) as usize * w as usize..(y0 + r + 1) as usize * w as usize]);
                        }
                    }
                }
            }
        }
    }

    /// The dither is indexed by PANEL x: a placement at x != 0 composes as a
    /// pure function of panel position. A shift by a whole dither period (8)
    /// is the same picture; a shift by 5 still partial == full.
    #[test]
    fn placement_at_nonzero_x_keeps_the_dither_phase() {
        let p0 = placement(240, 240);
        let (old, new) = (art888(240, 240, 8), art888(240, 240, 9));
        let at = |x: u32| {
            let p = ArtPlacement { x, ..p0 };
            let c = DstRect { x: x as i32, ..clip_of(p0) };
            let s = transition_step(Variant::Scale, 11, STEPS, c);
            let f = XfadeFrame {
                placement: p,
                ground: [6, 6, 8],
                layers: [Some(layer(ArtPixels::Rgb888(&old), p0, s.old.0, s.old.1)), Some(layer(ArtPixels::Rgb888(&new), p0, s.new.0, s.new.1))],
                panel_w: x + p0.w,
            };
            (full666(&f), f)
        };
        let (base, _) = at(0);
        let (moved, _) = at(8);
        let (rows, stride, mstride) = (p0.y + p0.h, 3 * 240usize, 3 * 248usize);
        for y in 0..rows as usize {
            assert!(base[y * stride..(y + 1) * stride] == moved[y * mstride + 24..y * mstride + 24 + stride], "row {y}");
        }
        let (all, f) = at(5);
        let mut part = vec![0x77u8; 3 * 245 * 9];
        assert_eq!(compose_rows666(&f, 100, 9, &mut part), part.len());
        assert!(part == all[100 * 3 * 245..109 * 3 * 245]);
    }

    /// A zero-width panel is refused, not a panic.
    #[test]
    fn zero_width_panel_is_refused() {
        let p = placement(240, 240);
        let f = XfadeFrame { placement: p, ground: [0, 0, 0], layers: [None, None], panel_w: 0 };
        assert_eq!(compose_rows666(&f, 0, 1, &mut [0u8; 8]), 0);
        let mut row = [0u16; 4];
        assert_eq!(compose_row565(&f, 0, &mut row), 0);
    }

    /// Frames are pure: composing twice gives the same bytes.
    #[test]
    fn compose_is_deterministic() {
        let p = placement(320, 240);
        let (old, new) = (art888(320, 240, 5), art888(320, 240, 6));
        let s = transition_step(Variant::Scale, 12, STEPS, clip_of(p));
        let f = frame(p, [6, 6, 8], Some(layer(ArtPixels::Rgb888(&old), p, s.old.0, s.old.1)), Some(layer(ArtPixels::Rgb888(&new), p, s.new.0, s.new.1)));
        assert!(full666(&f) == full666(&f));
    }

    /// A layer at alpha 0 is the ground, whatever its pixels are.
    #[test]
    fn alpha_zero_layer_is_the_ground() {
        let p = placement(320, 240);
        let px = art888(320, 240, 7);
        let none = frame(p, [40, 50, 60], None, None);
        let zero = frame(p, [40, 50, 60], Some(layer(ArtPixels::Rgb888(&px), p, clip_of(p), 0)), Some(layer(ArtPixels::Rgb888(&px), p, clip_of(p), 0)));
        assert!(full666(&none) == full666(&zero));
        assert!(full565(&none) == full565(&zero));
        // And the ground really is the ground colour at a row above the scrim.
        let mut row = vec![0u8; 3 * 320];
        assert_eq!(compose_rows666(&none, 2, 1, &mut row), row.len());
        assert!(row.chunks_exact(3).all(|c| c == [40 & 0xFC, 50 & 0xFC, 60 & 0xFC] || c[0] >> 2 >= 9));
        let mut mid = vec![0u8; 3];
        let tiny = frame(p, [40, 50, 60], None, None);
        let mut line = vec![0u8; 3 * 320];
        assert_eq!(compose_rows666(&tiny, 0, 1, &mut line), line.len());
        mid.copy_from_slice(&line[0..3]);
        // 8-bit 40/50/60 on a 6-bit panel: 10, 12.5, 15 (dither between 12 and 13).
        assert_eq!(mid[0] >> 2, 10);
        assert!(matches!(mid[1] >> 2, 12 | 13));
        assert_eq!(mid[2] >> 2, 15);
    }

    /// Solid colours: the blend is monotonic in alpha, exact at both ends, on
    /// both outputs, and an overlap pixel is monotonic in the new alpha.
    #[test]
    fn fade_is_monotonic_and_exact_at_the_ends() {
        let p = placement(320, 240).with_scrim(0..1, 0, [0, 0, 0]); // no darkening
        let p = ArtPlacement { keep: KeepProfile::Full, ..p };
        let white = vec![255u8; 320 * 240 * 3];
        let black = vec![0u8; 320 * 240 * 3];
        let mut last = [0u32; 3];
        for a in 0..=256u16 {
            let f = frame(p, [0, 0, 0], None, Some(layer(ArtPixels::Rgb888(&white), p, clip_of(p), a)));
            let mut row = vec![0u8; 3 * 320];
            assert_eq!(compose_rows666(&f, 100, 1, &mut row), row.len());
            // Average over the dither period.
            let mut sum = [0u32; 3];
            for px in row.chunks_exact(3).take(64) {
                for c in 0..3 {
                    sum[c] += u32::from(px[c] >> 2);
                }
            }
            assert!((0..3).all(|c| sum[c] >= last[c]), "alpha {a}: not monotonic");
            last = sum;
            if a == 0 {
                assert_eq!(sum, [0; 3]);
            }
            if a == 256 {
                assert_eq!(sum, [63 * 64; 3]);
            }
        }
        let mut last = 0u32;
        for a in 0..=256u16 {
            let f = frame(p, [0, 0, 0], Some(layer(ArtPixels::Rgb888(&black), p, clip_of(p), 256)), Some(layer(ArtPixels::Rgb888(&white), p, clip_of(p), a)));
            let mut row = vec![0u16; 320];
            assert_eq!(compose_row565(&f, 100, &mut row), 320);
            let sum: u32 = row.iter().take(64).map(|&v| u32::from(v >> 11) + u32::from((v >> 5) & 0x3F) + u32::from(v & 0x1F)).sum();
            assert!(sum >= last, "overlap alpha {a}: not monotonic");
            last = sum;
        }
        assert_eq!(last, (31 + 63 + 31) * 64);
    }

    /// The folded kernel against a plain two-step model, per pixel, in the
    /// scaled overlap (tolerance: the folds truncate, 11-bit q, 2 = 1/4 level).
    #[test]
    fn folded_blend_matches_the_two_step_model() {
        let p = placement(320, 240);
        let (old, new) = (art888(320, 240, 11), art888(320, 240, 12));
        for variant in [Variant::Push, Variant::Scale] {
            for k in [2, 6, 10, 20] {
                let s = transition_step(variant, k, STEPS, clip_of(p));
                let f = frame(p, [6, 6, 8], Some(layer(ArtPixels::Rgb888(&old), p, s.old.0, s.old.1)), Some(layer(ArtPixels::Rgb888(&new), p, s.new.0, s.new.1)));
                let out = full666(&f);
                let mut worst = 0i32;
                let (mut bad, mut total) = (0u32, 0u32);
                let mut seen_overlap = false;
                for y in (0..p.h).step_by(3) {
                    let (keep, toward) = row_keep(p.keep, y);
                    let thr = dither_row(y);
                    for x in 0..p.w {
                        let sample = |l: &(DstRect, u16), px: &[u8]| -> Option<[i64; 3]> {
                            let d = l.0;
                            let (rx, ry) = (i64::from(x) - i64::from(d.x), i64::from(y) - i64::from(d.y));
                            if l.1 == 0 || rx < 0 || ry < 0 || rx >= i64::from(d.w) || ry >= i64::from(d.h) {
                                return None;
                            }
                            // The kernel's own 16.16 nearest rule (the sampler has its own test below).
                            let (su, sv) = ((i64::from(p.w) << 16) / i64::from(d.w), (i64::from(p.h) << 16) / i64::from(d.h));
                            let u = ((rx * su + su / 2) >> 16) as usize;
                            let v = ((ry * sv + sv / 2) >> 16) as usize;
                            let at = 3 * (v * p.w as usize + u);
                            Some([px[at].into(), px[at + 1].into(), px[at + 2].into()])
                        };
                        let mut c = [6i64, 6, 8].map(|g| g * 256);
                        let (so, sn) = (sample(&s.old, &old), sample(&s.new, &new));
                        seen_overlap |= so.is_some() && sn.is_some();
                        for (smp, a) in [(so, i64::from(s.old.1)), (sn, i64::from(s.new.1))] {
                            if let Some(v) = smp {
                                for ch in 0..3 {
                                    c[ch] = (c[ch] * (256 - a) + v[ch] * 256 * a) / 256;
                                }
                            }
                        }
                        for ch in 0..3 {
                            let q = (c[ch] * i64::from(keep) + i64::from(toward[ch]) * (256 - i64::from(keep)) * 256) >> 13;
                            let t = i64::from(thr[x as usize % 8]) >> 3;
                            let want = ((q + t) >> 5).min(63);
                            let got = i64::from(out[3 * (y * f.panel_w + x) as usize + ch] >> 2);
                            let d = (want - got).abs() as i32;
                            worst = worst.max(d);
                            total += 1;
                            bad += u32::from(d > 1);
                        }
                    }
                }
                assert!(worst <= 1, "{variant:?} k={k}: worst 6-bit difference {worst} ({bad}/{total} over 1)");
                if variant == Variant::Scale && k > 2 {
                    assert!(seen_overlap, "scale k={k} has an overlap span");
                }
            }
        }
    }

    /// Nearest sampling picks the source pixel under the destination pixel
    /// centre: a 2x shrink reads every second source pixel.
    #[test]
    fn nearest_sampler_maps_pixel_centres() {
        let p = ArtPlacement { keep: KeepProfile::Full, ..placement(320, 240) };
        // Source column index in the red channel (x), row index in green (y).
        let mut px = Vec::new();
        for y in 0..240u32 {
            for x in 0..320u32 {
                px.extend([(x % 64 * 4) as u8, (y % 64 * 4) as u8, 0]);
            }
        }
        let dst = DstRect { x: 40, y: 30, w: 160, h: 120 };
        let f = frame(p, [0, 0, 0], None, Some(layer(ArtPixels::Rgb888(&px), p, dst, 256)));
        let out = full666(&f);
        for dy in 0..120u32 {
            for dx in 0..160u32 {
                let at = 3 * ((30 + dy) * 320 + 40 + dx) as usize;
                // Source pixel (2dx+1, 2dy+1) (the centre rounds to the odd one at 2x).
                let (su, sv) = (2 * dx + 1, 2 * dy + 1);
                let want = [(su % 64 * 4) as u8 >> 2, (sv % 64 * 4) as u8 >> 2];
                assert!(out[at] >> 2 == want[0] && out[at + 1] >> 2 == want[1], "dst ({dx},{dy})");
            }
        }
        // Outside the destination rect it is the ground (black).
        assert_eq!(&out[3 * (10 * 320 + 5)..3 * (10 * 320 + 5) + 3], &[0, 0, 0]);
    }

    /// A row needs at most two source runs, each inside its source row, and
    /// they cover what the compositor reads.
    #[test]
    fn row_segments_are_two_runs_inside_the_source() {
        let p = placement(320, 240);
        let (old, new) = (art888(320, 240, 21), art888(320, 240, 22));
        for variant in [Variant::Push, Variant::Scale] {
            for k in 0..=STEPS {
                let s = transition_step(variant, k, STEPS, clip_of(p));
                let f = frame(p, [6, 6, 8], Some(layer(ArtPixels::Rgb888(&old), p, s.old.0, s.old.1)), Some(layer(ArtPixels::Rgb888(&new), p, s.new.0, s.new.1)));
                for y in 0..240 {
                    for seg in row_segments(&f, y).into_iter().flatten() {
                        let (row0, col0) = (seg.pixel_offset / 320, seg.pixel_offset % 320);
                        assert!(seg.pixels >= 1 && col0 + seg.pixels <= 320, "{variant:?} k={k} y={y} {seg:?}");
                        assert!(row0 < 240);
                    }
                }
                if variant == Variant::Push && k > 0 && k < STEPS {
                    // Push: the two runs together are one row (old columns d.., new 0..d).
                    let segs: Vec<_> = row_segments(&f, 100).into_iter().flatten().collect();
                    let total: usize = segs.iter().map(|s| s.pixels).sum();
                    assert!(total <= 320 + 2, "push k={k}: {total} pixels per row");
                }
            }
        }
        // Outside the clip rows nothing is read.
        let tall = ArtPlacement { y: 10, h: 100, ..p };
        let f = XfadeFrame { placement: tall, ..frame(p, [0; 3], None, Some(layer(ArtPixels::Rgb888(&new), p, clip_of(tall), 256))) };
        assert!(row_segments(&f, 5).iter().all(Option::is_none));
    }

    #[test]
    fn rejects_what_it_cannot_compose() {
        let p = placement(320, 240);
        let px = art888(320, 240, 1);
        let px5 = art565(320, 240, 1);
        let mixed = frame(p, [0; 3], Some(layer(ArtPixels::Rgb888(&px), p, clip_of(p), 256)), Some(layer(ArtPixels::Rgb565(&px5), p, clip_of(p), 256)));
        let mut out = vec![0u8; 3 * 320 * 240];
        assert_eq!(compose_rows666(&mixed, 0, 240, &mut out), 0);
        let ok = frame(p, [0; 3], None, Some(layer(ArtPixels::Rgb888(&px), p, clip_of(p), 256)));
        assert_eq!(compose_rows666(&ok, 0, 240, &mut out[..100]), 0);
        let framed = XfadeFrame { placement: p.framed(TileFrame::SPLIT), ..ok };
        assert_eq!(compose_rows666(&framed, 0, 240, &mut out), 0);
        // Wrong pixel count / empty destination.
        assert!(XfadeLayer::new(ArtPixels::Rgb888(&px[..10]), 320, 240, clip_of(p), 256).is_none());
        assert!(XfadeLayer::new(ArtPixels::Rgb888(&px), 320, 240, DstRect { w: 0, ..clip_of(p) }, 256).is_none());
        let mut row = vec![0u16; 10];
        assert_eq!(compose_row565(&ok, 0, &mut row), 0);
    }

    #[test]
    fn easing_runs_from_zero_to_one_monotonically() {
        assert_eq!(ease_out_cubic_q15(0, STEPS), 0);
        assert_eq!(ease_out_cubic_q15(STEPS, STEPS), P_ONE);
        let mut last = 0;
        for k in 0..=STEPS {
            let e = ease_out_cubic_q15(k, STEPS);
            assert!(e >= last);
            last = e;
        }
        // Ease-out: 1 - (31/32)^3 of the travel in the first of 32 steps (about 9%).
        assert!((2_900..3_100).contains(&ease_out_cubic_q15(1, STEPS)), "{}", ease_out_cubic_q15(1, STEPS));
    }

    #[test]
    fn transition_geometry_ends_where_it_should() {
        let clip = DstRect { x: 0, y: 0, w: 320, h: 240 };
        for variant in [Variant::Push, Variant::Scale] {
            let a = transition_step(variant, 0, STEPS, clip);
            let z = transition_step(variant, STEPS, STEPS, clip);
            assert_eq!((a.old.0, a.old.1, a.new.1), (clip, 256, 0), "{variant:?} start");
            assert_eq!((z.new.0, z.new.1, z.old.1), (clip, 256, 0), "{variant:?} end");
            let mut last = (256, 0);
            for k in 0..=STEPS {
                let s = transition_step(variant, k, STEPS, clip);
                assert_eq!(s.old.1 + s.new.1, 256);
                assert!(s.old.1 <= last.0 && s.new.1 >= last.1, "fade monotonic");
                last = (s.old.1, s.new.1);
            }
        }
        // Odd sizes still end at the full clip.
        let odd = DstRect { x: 3, y: 5, w: 241, h: 99 };
        assert_eq!(transition_step(Variant::Scale, STEPS, STEPS, odd).new.0, odd);
    }
}
