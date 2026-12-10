//! The Split view's blurred cover field (bead `pico-link-24wp.26.3`; design
//! `.planning/design/2026-12-08-split-meter-impl.md` section 4, maths of record
//! `.planning/design/mockups/split_meter_mock.py`, `field_nodes` and
//! `cap_nodes`).
//!
//! Built once per image: 10x10 block means of the tile, two `[1,2,1]` tent
//! passes, then a node every 16 px that cover-fills the panel, scaled so no
//! node is brighter than [`FIELD_L_MAX`]. Sampling is bilinear between nodes,
//! a pure function of (x, y), so a partial repaint is bit-identical to a full
//! one. Integer maths only.
//!
//! Brightness bound: linearisation is convex, so an interpolated colour is
//! never more luminous than the brightest of its nodes. Only the ordered
//! dither at the panel's depth adds to it.

// Coordinates and colour channels: x, y, w, h, r, g, b are the clear names.
#![allow(clippy::many_single_char_names)]

use alloc::vec;
use alloc::vec::Vec;


use super::art_layer::{for_each_rgb8, staged, ArtPixels, ROW_SCRATCH};
use super::backdrop::{Rgb8, HOUSE_ACCENT};
use super::idle_view::IdleArt;
use super::paint_key::PaintKey;

/// The only brightness knob: the most linear luminance (0.0..=1.0 as
/// `0..=65535`) a node may have. Low is 0.035.
pub const FIELD_L_MAX: u16 = 2294;

/// [`FIELD_L_MAX`] of the house field (no art): 0.02.
pub const FIELD_L_MAX_HOUSE: u16 = 1311;

/// The house field's corner colours: TL, TR, BL, BR.
const HOUSE_CORNERS: [[u32; 3]; 4] = [[70, 64, 120], [40, 64, 104], [92, 58, 92], [128, 92, 72]];

/// The least linear luminance an accent may have: 4.5:1 against the field cap.
const ACCENT_L_MIN: u32 = 21791;
/// Saturation histogram bins; one covers four steps of `max - min`.
const SAT_BINS: usize = 64;

/// Panel pixels between nodes.
const CELL: u32 = 16;
/// Side of the block-mean grid.
const BLOCKS: usize = 10;
const SEED_FIELD: u64 = 78;
const SEED_HOUSE: u64 = 79;

/// A colour on the 8-bit scale with 8 fraction bits.
pub(crate) type Node = [u16; 3];

/// sRGB (8-bit) to linear light (`0..=65535`).
#[rustfmt::skip]
const LINEAR: [u16; 256] = [
    0, 20, 40, 60, 80, 99, 119, 139, 159, 179, 199, 219,
    241, 264, 288, 313, 340, 367, 396, 427, 458, 491, 526, 562,
    599, 637, 677, 718, 761, 805, 851, 898, 947, 997, 1048, 1101,
    1156, 1212, 1270, 1330, 1391, 1453, 1517, 1583, 1651, 1720, 1790, 1863,
    1937, 2013, 2090, 2170, 2250, 2333, 2418, 2504, 2592, 2681, 2773, 2866,
    2961, 3058, 3157, 3258, 3360, 3464, 3570, 3678, 3788, 3900, 4014, 4129,
    4247, 4366, 4488, 4611, 4736, 4864, 4993, 5124, 5257, 5392, 5530, 5669,
    5810, 5953, 6099, 6246, 6395, 6547, 6700, 6856, 7014, 7174, 7335, 7500,
    7666, 7834, 8004, 8177, 8352, 8528, 8708, 8889, 9072, 9258, 9445, 9635,
    9828, 10022, 10219, 10417, 10619, 10822, 11028, 11235, 11446, 11658, 11873, 12090,
    12309, 12530, 12754, 12980, 13209, 13440, 13673, 13909, 14146, 14387, 14629, 14874,
    15122, 15371, 15623, 15878, 16135, 16394, 16656, 16920, 17187, 17456, 17727, 18001,
    18277, 18556, 18837, 19121, 19407, 19696, 19987, 20281, 20577, 20876, 21177, 21481,
    21787, 22096, 22407, 22721, 23038, 23357, 23678, 24002, 24329, 24658, 24990, 25325,
    25662, 26001, 26344, 26688, 27036, 27386, 27739, 28094, 28452, 28813, 29176, 29542,
    29911, 30282, 30656, 31033, 31412, 31794, 32179, 32567, 32957, 33350, 33745, 34143,
    34544, 34948, 35355, 35764, 36176, 36591, 37008, 37429, 37852, 38278, 38706, 39138,
    39572, 40009, 40449, 40891, 41337, 41785, 42236, 42690, 43147, 43606, 44069, 44534,
    45002, 45473, 45947, 46423, 46903, 47385, 47871, 48359, 48850, 49344, 49841, 50341,
    50844, 51349, 51858, 52369, 52884, 53401, 53921, 54445, 54971, 55500, 56032, 56567,
    57105, 57646, 58190, 58737, 59287, 59840, 60396, 60955, 61517, 62082, 62650, 63221,
    63795, 64372, 64952, 65535,
];

/// Linear light of an 8.8 channel. Interpolating a convex curve errs high, so
/// the cap errs dark.
fn linear(v: u32) -> u32 {
    let (i, f) = ((v >> 8) as usize, v & 0xFF);
    let lo = u32::from(LINEAR[i.min(255)]);
    let hi = u32::from(LINEAR[(i + 1).min(255)]);
    lo + (((hi - lo) * f) >> 8)
}

/// Linear luminance (`0..=65535`) of a colour scaled by `k / 65536`.
pub(crate) fn luminance(node: Node, k: u32) -> u32 {
    let [r, g, b] = node.map(|c| linear((u32::from(c) * k) >> 16));
    (2126 * r + 7152 * g + 722 * b) / 10_000
}

/// Scales every node by the largest common factor that keeps all of them at or
/// below `l_max`; a field already dark enough is untouched.
fn cap(nodes: &mut [Node], l_max: u16) {
    let max = u32::from(l_max);
    let fits = |k: u32| nodes.iter().all(|&n| luminance(n, k) <= max);
    let (mut lo, mut hi) = (0u32, 1 << 16);
    if fits(hi) {
        return;
    }
    // `lo` always fits, `hi` never does.
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    for c in nodes.iter_mut().flatten() {
        *c = ((u32::from(*c) * lo) >> 16) as u16;
    }
}

/// Pixel count and RGB sums of the pixels in one saturation bin.
#[derive(Debug, Clone, Copy, Default)]
struct SatBin {
    count: u32,
    sum: [u32; 3],
}

/// Folds one 8-bit pixel into a block sum and the saturation histogram.
#[inline(always)]
fn tally(c: [u32; 3], sum: &mut [u32; 3], hist: &mut [SatBin]) {
    let sat = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    let bin = &mut hist[(sat >> 2) as usize];
    bin.count += 1;
    for ((s, b), v) in sum.iter_mut().zip(&mut bin.sum).zip(c) {
        *s += v;
        *b += v;
    }
}

/// Mean colour of each of the 10x10 blocks of a `w`x`h` image, filling the
/// accent's saturation histogram in the same pass.
fn block_means(pixels: ArtPixels<'_>, w: usize, h: usize, hist: &mut [SatBin]) -> Vec<Node> {
    prof!(BlockMeans);
    let edge = |i: usize, len: usize| i * len / BLOCKS;
    let mut means = vec![Node::default(); BLOCKS * BLOCKS];
    if (1..=ROW_SCRATCH).contains(&w) {
        // Each source row is staged once and walked block by block; sums are
        // order-independent, so the result is identical to the per-block walk.
        let mut s16 = [0u16; ROW_SCRATCH];
        let mut s8 = [0u8; 3 * ROW_SCRATCH];
        for by in 0..BLOCKS {
            let (y0, y1) = (edge(by, h), edge(by + 1, h));
            let mut sums = [[0u32; 3]; BLOCKS];
            for y in y0..y1 {
                match pixels {
                    ArtPixels::Rgb565(px) => {
                        let line = staged(&px[y * w..(y + 1) * w], &mut s16);
                        for (bx, sum) in sums.iter_mut().enumerate() {
                            for &p in &line[edge(bx, w)..edge(bx + 1, w)] {
                                let p = u32::from(p);
                                let (r, g, b) = (p >> 11, (p >> 5) & 0x3F, p & 0x1F);
                                tally([(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)], sum, hist);
                            }
                        }
                    }
                    ArtPixels::Rgb888(px) => {
                        let line = staged(&px[3 * y * w..3 * (y + 1) * w], &mut s8);
                        for (bx, sum) in sums.iter_mut().enumerate() {
                            for p in line[3 * edge(bx, w)..3 * edge(bx + 1, w)].chunks_exact(3) {
                                tally([p[0].into(), p[1].into(), p[2].into()], sum, hist);
                            }
                        }
                    }
                }
            }
            for (bx, sum) in sums.iter().enumerate() {
                let count = ((edge(bx + 1, w) - edge(bx, w)) * (y1 - y0)).max(1) as u32;
                means[by * BLOCKS + bx] = sum.map(|s| ((s << 8) / count) as u16);
            }
        }
        return means;
    }
    for (i, mean) in means.iter_mut().enumerate() {
        let (bx, by) = (i % BLOCKS, i / BLOCKS);
        let (x0, x1) = (edge(bx, w), edge(bx + 1, w));
        let (y0, y1) = (edge(by, h), edge(by + 1, h));
        let mut sum = [0u32; 3];
        let mut add = |c: [u32; 3]| {
            let sat = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
            let bin = &mut hist[(sat >> 2) as usize];
            bin.count += 1;
            for ((s, b), v) in sum.iter_mut().zip(&mut bin.sum).zip(c) {
                *s += v;
                *b += v;
            }
        };
        for y in y0..y1 {
            for_each_rgb8(pixels, y * w + x0, x1 - x0, &mut add);
        }
        let count = ((x1 - x0) * (y1 - y0)).max(1) as u32;
        *mean = sum.map(|s| ((s << 8) / count) as u16);
    }
    means
}

/// The accent of an image: the mean of its most saturated 30% of pixels, at
/// full value and a bounded saturation, desaturated until it reads on the
/// field. Grey, black and white images get [`HOUSE_ACCENT`].
#[allow(clippy::cast_precision_loss)] // channel sums to a mean
fn accent_of(hist: &[SatBin]) -> Rgb8 {
    let total: u64 = hist.iter().map(|b| u64::from(b.count)).sum();
    let mut taken = 0u64;
    let mut sum = [0u64; 3];
    for bin in hist.iter().rev() {
        if taken * 10 >= total * 3 {
            break;
        }
        taken += u64::from(bin.count);
        for (s, &c) in sum.iter_mut().zip(&bin.sum) {
            *s += u64::from(c);
        }
    }
    let mean = sum.map(|s| s as f32 / taken.max(1) as f32);
    let max = mean[0].max(mean[1]).max(mean[2]);
    let min = mean[0].min(mean[1]).min(mean[2]);
    if max < 0.08 * 255.0 || max - min < 0.10 * max {
        return HOUSE_ACCENT;
    }
    // At a fixed hue and V = 1, each channel is `1 - s * t`.
    let t = mean.map(|c| (max - c) / (max - min));
    let mut s = ((max - min) / max).clamp(0.35, 0.58);
    loop {
        let rgb = t.map(|t| ((1.0 - s * t) * 255.0 + 0.5) as u8);
        if s <= 0.0 || luminance(rgb.map(|c| u16::from(c) << 8), 1 << 16) >= ACCENT_L_MIN {
            return rgb;
        }
        s = (s - 0.02).max(0.0);
    }
}

/// One `[1,2,1]` pass along each axis, edges clamped.
fn tent(grid: &mut [Node]) {
    for step in [BLOCKS, 1] {
        let src = grid.to_vec();
        for (i, out) in grid.iter_mut().enumerate() {
            let at = if step == 1 { i % BLOCKS } else { i / BLOCKS };
            let prev = if at == 0 { i } else { i - step };
            let next = if at == BLOCKS - 1 { i } else { i + step };
            for (c, o) in out.iter_mut().enumerate() {
                *o = ((u32::from(src[prev][c]) + 2 * u32::from(src[i][c]) + u32::from(src[next][c]) + 2) / 4) as u16;
            }
        }
    }
}

/// Where panel coordinate `p` falls on the block grid when the tile covers a
/// `side`-long square centred on an axis `len` long: the lower block and the
/// weight (`0..=256`) of the one after it.
fn block_at(p: u32, len: u32, side: u32) -> (usize, u32) {
    let from_square = 2 * p + side - len;
    let q8 = (from_square * (BLOCKS as u32) * 256 / (2 * side)).saturating_sub(128).min((BLOCKS as u32 - 1) * 256);
    let i = (q8 >> 8).min(BLOCKS as u32 - 2);
    (i as usize, q8 - i * 256)
}

/// A blurred field (of one image, or the house one) on one panel size. About
/// 2 KB.
#[derive(Debug, Clone)]
pub struct ArtField {
    nodes: Vec<Node>,
    cols: usize,
    rows: usize,
    key: PaintKey,
    accent: Rgb8,
}

impl ArtField {
    /// What [`Self::build`] would produce, without building it.
    #[must_use]
    pub fn key_of(art: &IdleArt<'_>, track_id: u32, panel_w: u32, panel_h: u32) -> PaintKey {
        [art.generation, track_id, u32::from(art.w), u32::from(art.h), panel_w, panel_h, u32::from(FIELD_L_MAX)]
            .into_iter()
            .fold(PaintKey::of(SEED_FIELD), |k, v| k.fold(u64::from(v)))
    }

    /// Reads the whole image once. `art.pixels` must hold `art.w * art.h`
    /// pixels.
    #[must_use]
    pub fn build(art: &IdleArt<'_>, track_id: u32, panel_w: u32, panel_h: u32) -> Self {
        let mut hist = [SatBin::default(); SAT_BINS];
        let grid = block_means(art.pixels, usize::from(art.w), usize::from(art.h), &mut hist);
        Self::from_grid(grid, panel_w, panel_h, FIELD_L_MAX, Self::key_of(art, track_id, panel_w, panel_h), accent_of(&hist))
    }

    /// The field shown without art: a bilinear blend of four fixed corner
    /// colours, blurred and capped like a cover.
    #[must_use]
    pub fn house(panel_w: u32, panel_h: u32) -> Self {
        // Block centres, in twentieths of the side.
        let grid = (0..BLOCKS * BLOCKS)
            .map(|i| {
                let (u, v) = ((i % BLOCKS) as u32 * 2 + 1, (i / BLOCKS) as u32 * 2 + 1);
                let [tl, tr, bl, br] = HOUSE_CORNERS;
                core::array::from_fn(|c| {
                    let top = tl[c] * (20 - u) + tr[c] * u;
                    let bottom = bl[c] * (20 - u) + br[c] * u;
                    ((top * (20 - v) + bottom * v) * 256 / 400) as u16
                })
            })
            .collect();
        let key = [panel_w, panel_h, u32::from(FIELD_L_MAX_HOUSE)].into_iter().fold(PaintKey::of(SEED_HOUSE), |k, v| k.fold(u64::from(v)));
        Self::from_grid(grid, panel_w, panel_h, FIELD_L_MAX_HOUSE, key, HOUSE_ACCENT)
    }

    fn from_grid(mut grid: Vec<Node>, panel_w: u32, panel_h: u32, l_max: u16, key: PaintKey, accent: Rgb8) -> Self {
        tent(&mut grid);
        tent(&mut grid);

        let side = panel_w.max(panel_h).max(1);
        // At least one cell each way, however small the panel.
        let (cols, rows) = ((panel_w / CELL).max(1) as usize + 1, (panel_h / CELL).max(1) as usize + 1);
        let mut nodes = Vec::with_capacity(cols * rows);
        for ny in 0..rows as u32 {
            let (y, fy) = block_at(ny * CELL, panel_h, side);
            for nx in 0..cols as u32 {
                let (x, fx) = block_at(nx * CELL, panel_w, side);
                let at = y * BLOCKS + x;
                let mut node = Node::default();
                for (c, o) in node.iter_mut().enumerate() {
                    let g = |i: usize| u32::from(grid[i][c]);
                    let top = g(at) * (256 - fx) + g(at + 1) * fx;
                    let bottom = g(at + BLOCKS) * (256 - fx) + g(at + BLOCKS + 1) * fx;
                    // Fits: 65280 * 256 * 256 is below u32::MAX.
                    *o = ((top * (256 - fy) + bottom * fy) >> 16) as u16;
                }
                nodes.push(node);
            }
        }
        cap(&mut nodes, l_max);

        Self { nodes, cols, rows, key, accent }
    }

    /// An all-black field of the node grid [`Self::house`] would have on this
    /// panel, to be filled by [`Self::set_node_row`]. Allocates once.
    #[must_use]
    pub(crate) fn blank(panel_w: u32, panel_h: u32, key: PaintKey, accent: Rgb8) -> Self {
        let (cols, rows) = ((panel_w / CELL).max(1) as usize + 1, (panel_h / CELL).max(1) as usize + 1);
        Self { nodes: vec![Node::default(); cols * rows], cols, rows, key, accent }
    }

    /// Replaces node row `ny` (cell edges at `y = 16 * ny`). Allocation-free.
    /// Missing items leave the old node; extra items are ignored; an
    /// out-of-range row is a no-op.
    pub(crate) fn set_node_row(&mut self, ny: usize, row: impl Iterator<Item = Node>) {
        let cols = self.cols;
        if let Some(dst) = self.nodes.get_mut(ny * cols..(ny + 1) * cols) {
            for (d, n) in dst.iter_mut().zip(row) {
                *d = n;
            }
        }
    }

    /// `(cols, rows)` of the node grid.
    #[must_use]
    pub(crate) const fn grid(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    #[must_use]
    pub const fn key(&self) -> PaintKey {
        self.key
    }

    /// The accent that goes with this field.
    #[must_use]
    pub const fn accent(&self) -> Rgb8 {
        self.accent
    }

    /// The value [`Self::for_row`] puts at (`x`, `y`), without setting up a
    /// run: text edges sample single pixels.
    #[inline]
    #[must_use]
    pub fn at(&self, x: u32, y: u32) -> [u32; 3] {
        let cy = ((y / CELL) as usize).min(self.rows - 2);
        let fy = y.saturating_sub(cy as u32 * CELL).min(CELL);
        let cx = ((x / CELL) as usize).min(self.cols - 2);
        let dx = (x - cx as u32 * CELL) as i32;
        let top = cy * self.cols + cx;
        let bottom = top + self.cols;
        let (tl, tr, bl, br) = (self.nodes[top], self.nodes[top + 1], self.nodes[bottom], self.nodes[bottom + 1]);
        let channel = |c: usize| {
            let a = (u32::from(tl[c]) * (CELL - fy) + u32::from(bl[c]) * fy) as i32;
            let b = (u32::from(tr[c]) * (CELL - fy) + u32::from(br[c]) * fy) as i32;
            ((a * CELL as i32 + (b - a) * dx) >> 13) as u32
        };
        [channel(0), channel(1), channel(2)]
    }

    /// Calls `put(x, value)` for panel row `y`, columns `x0..x1`, with each
    /// channel at 11-bit precision (8-bit value times 8). Needs no row buffer.
    #[inline]
    pub fn for_row(&self, y: u32, x0: u32, x1: u32, mut put: impl FnMut(u32, [u32; 3])) {
        self.for_cells(y, x0, x1, |x, len, [mut r, mut g, mut bl], [dr, dg, db]| {
            for x in x..x + len {
                put(x, [r >> 13, g >> 13, bl >> 13]);
                r = r.wrapping_add(dr);
                g = g.wrapping_add(dg);
                bl = bl.wrapping_add(db);
            }
        });
    }

    /// Splits columns `x0..x1` of panel row `y` at the cell edges and calls
    /// `run(x, len, value, step)` for each piece. `value >> 13` is the 11-bit
    /// colour at `x`; adding `step` (wrapping: it may be negative) moves one
    /// column right. This is what the per-pixel loops are written over.
    #[inline]
    pub(super) fn for_cells(&self, y: u32, x0: u32, x1: u32, mut run: impl FnMut(u32, u32, [u32; 3], [u32; 3])) {
        let cols = self.cols;
        let cy = ((y / CELL) as usize).min(self.rows - 2);
        let fy = y.saturating_sub(cy as u32 * CELL).min(CELL);
        // The node rows above and below, one node per cell edge.
        let Some((top, bottom)) = self.nodes.get(cy * cols..(cy + 2) * cols).map(|rows| rows.split_at(cols)) else { return };
        // A cell edge interpolated down to this row (8.8 times 16).
        let column = |(a, b): (&Node, &Node)| {
            let mut v = [0u32; 3];
            for c in 0..3 {
                v[c] = u32::from(a[c]) * (CELL - fy) + u32::from(b[c]) * fy;
            }
            v
        };
        let first = ((x0 / CELL) as usize).min(cols - 2);
        let mut a = column((&top[first], &bottom[first]));
        let mut x = x0;
        for cx in first..cols - 1 {
            if x >= x1 {
                break;
            }
            let b = column((&top[cx + 1], &bottom[cx + 1]));
            let left = cx as u32 * CELL;
            // The last cell takes whatever lies beyond it too.
            let end = if cx == cols - 2 { x1 } else { x1.min(left + CELL) };
            let dx = x - left;
            // 8.8 times 256; the steps may be negative, the sums never are.
            let mut acc = [0u32; 3];
            let mut step = [0u32; 3];
            for c in 0..3 {
                step[c] = b[c].wrapping_sub(a[c]);
                acc[c] = (a[c] * CELL).wrapping_add(step[c].wrapping_mul(dx));
            }
            run(x, end - x, acc, step);
            (x, a) = (end, b);
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod block_means_equivalence {
    use super::*;

    #[test]
    fn staged_block_means_match_the_per_block_walk() {
        let mut s = 7u32;
        for (w, h) in [(240usize, 240usize), (100, 80), (13, 9), (320, 50)] {
            let px: Vec<u16> = (0..w * h)
                .map(|_| {
                    s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (s >> 16) as u16
                })
                .collect();
            let mut hist = [SatBin::default(); SAT_BINS];
            let got = block_means(ArtPixels::Rgb565(&px), w, h, &mut hist);
            // Reference: the per-pixel, per-block walk through the generic reader.
            let mut rhist = [SatBin::default(); SAT_BINS];
            let edge = |i: usize, len: usize| i * len / BLOCKS;
            for by in 0..BLOCKS {
                for bx in 0..BLOCKS {
                    let (x0, x1, y0, y1) = (edge(bx, w), edge(bx + 1, w), edge(by, h), edge(by + 1, h));
                    let mut sum = [0u32; 3];
                    for y in y0..y1 {
                        for_each_rgb8(ArtPixels::Rgb565(&px), y * w + x0, x1 - x0, |c| tally(c, &mut sum, &mut rhist));
                    }
                    let count = ((x1 - x0) * (y1 - y0)).max(1) as u32;
                    assert_eq!(got[by * BLOCKS + bx], sum.map(|s| ((s << 8) / count) as u16), "{w}x{h} block {bx},{by}");
                }
            }
            for (a, b) in hist.iter().zip(&rhist) {
                assert_eq!((a.count, a.sum), (b.count, b.sum), "{w}x{h} hist");
            }
        }
    }

    #[test]
    fn staged_block_means_match_the_per_block_walk_rgb888() {
        let mut s = 11u32;
        for (w, h) in [(240usize, 240usize), (100, 80), (13, 9), (320, 50)] {
            let px: Vec<u8> = (0..w * h * 3)
                .map(|_| {
                    s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (s >> 16) as u8
                })
                .collect();
            let mut hist = [SatBin::default(); SAT_BINS];
            let got = block_means(ArtPixels::Rgb888(&px), w, h, &mut hist);
            let mut rhist = [SatBin::default(); SAT_BINS];
            let edge = |i: usize, len: usize| i * len / BLOCKS;
            for by in 0..BLOCKS {
                for bx in 0..BLOCKS {
                    let (x0, x1, y0, y1) = (edge(bx, w), edge(bx + 1, w), edge(by, h), edge(by + 1, h));
                    let mut sum = [0u32; 3];
                    for y in y0..y1 {
                        for_each_rgb8(ArtPixels::Rgb888(&px), y * w + x0, x1 - x0, |c| tally(c, &mut sum, &mut rhist));
                    }
                    let count = ((x1 - x0) * (y1 - y0)).max(1) as u32;
                    assert_eq!(got[by * BLOCKS + bx], sum.map(|s| ((s << 8) / count) as u16), "{w}x{h} block {bx},{by}");
                }
            }
            for (a, b) in hist.iter().zip(&rhist) {
                assert_eq!((a.count, a.sum), (b.count, b.sum), "{w}x{h} hist");
            }
        }
    }
}
