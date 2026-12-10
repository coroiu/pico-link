//! The aurora's ground (bead `pico-link-sube.13`; design
//! `.planning/design/2026-12-10-aurora-screensaver.md` sec 2): a mutable node
//! grid read back through a quadratic B-spline.
//!
//! Nodes sit every 16 px in x and 8 px in y (node (`j`, `k`) at panel
//! `x = 16j - 8`, `y = 8k - 4`, one ghost node past each edge). A pixel reads
//! three node columns and three node rows with non-negative weights, so the
//! result is C1 (no slope jump at a cell edge, which bilinear sampling shows as
//! a bright crease) and never brighter than the brightest node it reads.
//! Along a row the value is a quadratic in x, walked by two running sums; the
//! whole field is a pure function of (x, y), so a partial repaint is
//! bit-identical to a full one. Integer maths only.
//!
//! Separate from [`super::art_field::ArtField`] on purpose: the house and cover
//! fields stay immutable and bilinear, byte for byte.

// Coordinates and colour channels: x, y, w, h, r, g, b are the clear names.
#![allow(clippy::many_single_char_names)]

use alloc::vec;
use alloc::vec::Vec;

use super::art_field::Node;
use super::backdrop::Rgb8;
use super::paint_key::PaintKey;

/// Panel pixels between node columns (and the width of a run's cell).
const CELL: u32 = 16;
/// Panel pixels between node rows.
const ROW_PITCH: u32 = 8;

/// The aurora's node grid. 4.2 KB at 320x240.
#[derive(Debug, Clone)]
pub struct SplineField {
    nodes: Vec<Node>,
    cols: usize,
    rows: usize,
    key: PaintKey,
    accent: Rgb8,
}

/// `value` advanced `n` pixels along a run: the quadratic's closed form for the
/// running sums (wrapping, as the kernels' are).
#[inline]
pub(super) fn advance(value: [u32; 3], step: [u32; 3], step2: [u32; 3], n: u32) -> [u32; 3] {
    let tri = n * n.saturating_sub(1) / 2;
    core::array::from_fn(|c| value[c].wrapping_add(step[c].wrapping_mul(n)).wrapping_add(step2[c].wrapping_mul(tri)))
}

/// The step after `n` pixels.
#[inline]
pub(super) fn advance_step(step: [u32; 3], step2: [u32; 3], n: u32) -> [u32; 3] {
    core::array::from_fn(|c| step[c].wrapping_add(step2[c].wrapping_mul(n)))
}

impl SplineField {
    /// An all-black field for a `panel_w` x `panel_h` panel, to be filled by
    /// [`Self::set_node_row`]. Allocates once.
    #[must_use]
    pub(crate) fn blank(panel_w: u32, panel_h: u32, key: PaintKey, accent: Rgb8) -> Self {
        let (cols, rows) = (panel_w.div_ceil(CELL) as usize + 2, panel_h.div_ceil(ROW_PITCH) as usize + 2);
        Self { nodes: vec![Node::default(); cols * rows], cols, rows, key, accent }
    }

    /// Replaces node row `k` (at panel `y = 8k - 4`). Allocation-free. Missing
    /// items leave the old node; extra items are ignored; an out-of-range row
    /// is a no-op.
    pub(crate) fn set_node_row(&mut self, k: usize, row: impl Iterator<Item = Node>) {
        let cols = self.cols;
        if let Some(dst) = self.nodes.get_mut(k * cols..(k + 1) * cols) {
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

    /// Node row triple of panel row `y`, with the three weights (sum 128).
    #[inline]
    fn rows_at(&self, y: u32) -> (usize, [u32; 3]) {
        // `rows = ceil(h / 8) + 2`, so `i + 2` is in range for every panel row.
        let (i, m) = (((y / ROW_PITCH) as usize).min(self.rows - 3), y % ROW_PITCH);
        (i, [(8 - m) * (8 - m), 64 + 16 * m - 2 * m * m, m * m])
    }

    /// Column `j` blended down to panel row `y` (8.7 per channel).
    #[inline]
    fn column(&self, i: usize, w: [u32; 3], j: usize) -> [u32; 3] {
        let (a, b, c) = (&self.nodes[i * self.cols + j], &self.nodes[(i + 1) * self.cols + j], &self.nodes[(i + 2) * self.cols + j]);
        core::array::from_fn(|ch| (w[0] * u32::from(a[ch]) + w[1] * u32::from(b[ch]) + w[2] * u32::from(c[ch]) + 128) >> 8)
    }

    /// The accumulator at (`x`, `y`): `>> 13` is the 11-bit value. The closed
    /// form of what [`Self::for_cells2`] walks.
    #[inline(never)]
    #[must_use]
    pub fn acc_at(&self, x: u32, y: u32) -> [u32; 3] {
        let (i, w) = self.rows_at(y);
        let cx = ((x / CELL) as usize).min(self.cols - 3);
        let n = x - cx as u32 * CELL;
        let (v0, v1, v2) = (self.column(i, w, cx), self.column(i, w, cx + 1), self.column(i, w, cx + 2));
        core::array::from_fn(|c| {
            let (a, b, q) = (v0[c] as i32, v1[c] as i32, v2[c] as i32);
            (256 * (a + b) + 32 * (b - a) * n as i32 + (a - 2 * b + q) * (n * n) as i32) as u32
        })
    }

    /// The 11-bit value at (`x`, `y`), without setting up a run: text edges
    /// sample single pixels.
    #[inline]
    #[must_use]
    pub fn at(&self, x: u32, y: u32) -> [u32; 3] {
        self.acc_at(x, y).map(|v| v >> 13)
    }

    /// Calls `put(x, value)` for panel row `y`, columns `x0..x1`, with each
    /// channel at 11-bit precision. Needs no row buffer.
    #[inline]
    pub fn for_row(&self, y: u32, x0: u32, x1: u32, mut put: impl FnMut(u32, [u32; 3])) {
        self.for_cells2(y, x0, x1, |x, len, mut value, mut step, step2| {
            for x in x..x + len {
                put(x, value.map(|v| v >> 13));
                for c in 0..3 {
                    value[c] = value[c].wrapping_add(step[c]);
                    step[c] = step[c].wrapping_add(step2[c]);
                }
            }
        });
    }

    /// Splits columns `x0..x1` of panel row `y` at the 16 px cell edges and
    /// calls `run(x, len, value, step, step2)` for each piece. `value >> 13` is
    /// the 11-bit colour at `x`; per pixel, `value += step; step += step2`
    /// (wrapping: both may be negative). A piece is at most one cell (16 px, the
    /// last one may be longer); callers split it into `RUN_MAX` runs.
    #[inline]
    pub(super) fn for_cells2(&self, y: u32, x0: u32, x1: u32, mut run: impl FnMut(u32, u32, [u32; 3], [u32; 3], [u32; 3])) {
        let (i, w) = self.rows_at(y);
        let cols = self.cols;
        // The three node rows of this panel row, one slice each: `cols` long, so
        // indexing them by a column below `cols` needs no further check.
        let (ra, rb, rc) = (&self.nodes[i * cols..(i + 1) * cols], &self.nodes[(i + 1) * cols..(i + 2) * cols], &self.nodes[(i + 2) * cols..(i + 3) * cols]);
        let column = |j: usize| -> [u32; 3] {
            let (a, b, c) = (&ra[j], &rb[j], &rc[j]);
            core::array::from_fn(|ch| (w[0] * u32::from(a[ch]) + w[1] * u32::from(b[ch]) + w[2] * u32::from(c[ch]) + 128) >> 8)
        };
        let first = ((x0 / CELL) as usize).min(cols - 3);
        let (mut v0, mut v1) = (column(first), column(first + 1));
        let mut x = x0;
        for cx in first..cols - 2 {
            if x >= x1 {
                break;
            }
            let v2 = column(cx + 2);
            let left = cx as u32 * CELL;
            // The last cell takes whatever lies beyond it too.
            let end = if cx == cols - 3 { x1 } else { x1.min(left + CELL) };
            let n0 = x - left;
            let mut acc = [0u32; 3];
            let mut step = [0u32; 3];
            let mut step2 = [0u32; 3];
            for c in 0..3 {
                let (a, b, q) = (v0[c] as i32, v1[c] as i32, v2[c] as i32);
                let curv = a - 2 * b + q;
                step2[c] = (2 * curv) as u32;
                if n0 == 0 {
                    // A run from the cell's left edge (every cell but a partial first one).
                    acc[c] = (256 * (a + b)) as u32;
                    step[c] = (32 * (b - a) + curv) as u32;
                } else {
                    acc[c] = (256 * (a + b) + 32 * (b - a) * n0 as i32 + curv * (n0 * n0) as i32) as u32;
                    step[c] = (32 * (b - a) + curv * (2 * n0 as i32 + 1)) as u32;
                }
            }
            run(x, end - x, acc, step, step2);
            (x, v0, v1) = (end, v1, v2);
        }
    }
}

#[cfg(test)]
mod tests;
