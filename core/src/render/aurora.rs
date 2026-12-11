//! The aurora screensaver's field: node colours as a pure function of
//! position and time. Integer only, no allocation. Palette and motion values
//! are Uma's (S7); changing them changes only the goldens.
//!
//! Two adjacent node rows (8 px apart) are regenerated per step; see
//! `.planning/design/2026-12-10-aurora-screensaver.md` sec 2.

use super::art_field::{luminance, Node};

/// Brightest node luminance (linear, `0..=65535`). Separate from
/// `FIELD_L_MAX`: nothing is drawn over the aurora. High on purpose: dim with
/// the backlight, not the pixels (less 565 banding, blacker sky).
pub const AURORA_L_MAX: u16 = 20000;
/// SLEW BOUND: largest change of any channel (8.8) of any node over
/// [`SWEEP_MS`]: 24 of 255 (was 8 before the slow structural LFOs, bead sube.14: the
/// steep ribbon edge turns a few node rows of drift into a big channel delta). A seam/step guard, not a speed; the measured worst
/// case is ~95% of it (5851 of 6144), and a test requires the motion never stops.
pub const AURORA_MAX_STEP: u32 = 24 * 256;
/// One step regenerates one pair of node rows (a 32-row band of the panel).
pub const AURORA_STEP_MS: u32 = 100;
/// Every node row is refreshed once per sweep (16 pairs at one per step).
pub const SWEEP_MS: u32 = 16 * AURORA_STEP_MS;

/// Palette stops (8-bit): ribbon edge green, teal, violet fringe.
const STOPS: [[u32; 3]; 3] = [[60, 230, 130], [20, 170, 185], [190, 70, 255]];
/// Night-sky floor (8-bit per channel), applied as a per-channel max.
const SKY: [u32; 3] = [1, 2, 7];
/// Mean lower edge of the ribbon, 1/256 of the grid height.
const EDGE_Y: i64 = 168;
/// Edge meander: (x phase per node, amplitude in Q8 node rows, drift phase/s).
const MEANDER: [(i32, i64, i32); 2] = [(3000, 380, 90), (7300, 140, -160)];
/// Second meander set (higher spatial frequency, opposite drift), cross-faded
/// with [`MEANDER`] by an LFO: changes the spatial frequency without the phase
/// velocity a continuously stretched frequency would add (slew bound).
const MEANDER_B: [(i32, i64, i32); 2] = [(4700, 360, -80), (10100, 150, 140)];
/// Third meander term, faded in and out by an LFO (same units as [`MEANDER`]).
const MEANDER3: (i32, i64, i32) = (11900, 300, 130);
/// Fade below the edge, Q8 node rows.
const FALL_LO: i64 = 512;
/// Glow height above the edge, Q8 node rows.
const FALL_HI: i64 = 2176;
/// Height above the edge that reaches violet, Q8 node rows.
const HUE_SPAN: i64 = 1088;
/// Ray folds: (x phase per node, drift phase/s).
const RAYS: [(i32, i32); 2] = [(19000, 230), (-11500, -170)];
/// Ray contrast, of 65536.
const RAY_DEPTH: i64 = 40000;
/// Glow shimmer: (x phase per node, drift phase/s).
const SHIMMER: (i32, i32) = (23500, 600);
/// Hue wobble: (x phase per node, amplitude in hue units, drift phase/s).
const HUE_WOBBLE: (i32, i64, i32) = (3100, 9000, 70);

/// Slow structural LFOs: periods in ms, deliberately pairwise incommensurate
/// (primes of seconds) so the combined shape does not repeat for hours. Order:
/// meander amplitude, meander frequency, edge height, third term, ray depth,
/// hue span, glow height, glow gain. Each has its own start phase so t=0 is not the all-mid point.
const LFO: [(u64, u32); 8] = [
    (241_000, 9000),
    (367_000, 41000),
    (331_000, 23000),
    (311_000, 52000),
    (173_000, 3000),
    (353_000, 30000),
    (43_000, 17000),
    (67_000, 36000),
];

/// LFO `i` at `t_ms`, in `-32768..=32768`.
fn lfo(i: usize, t_ms: u32) -> i64 {
    let (period, p0) = LFO[i];
    i64::from(sin(((u64::from(t_ms) * 65536 / period) as u32).wrapping_add(p0)))
}

/// Sine of `phase` (65536 = one turn) in `-32768..=32768`. Parabola with one
/// refinement pass: within 0.2% of a real sine, no table, no floats.
fn sin(phase: u32) -> i32 {
    let p = i64::from(phase & 0xFFFF);
    let (half, neg) = if p < 32768 { (p, false) } else { (p - 32768, true) };
    // 4x(H-x)/H, 0..=32768 at the middle.
    let y = 4 * half * (32768 - half) / 32768;
    // 0.775 y + 0.225 y^2
    let y = (775 * y + 225 * y * y / 32768) / 1000;
    (if neg { -y } else { y }) as i32
}

/// Phase advanced by `speed` units per second over `t_ms`.
fn drift(speed: i32, t_ms: u32) -> u32 {
    (i64::from(speed) * i64::from(t_ms) / 1000) as u32
}

/// Colour of node (`nx`, `ny`) of a `cols` x `rows` grid, `t_ms` after the
/// saver started. 8.8 per channel. See [`node_q8`].
#[must_use]
pub fn node(nx: u32, ny: u32, cols: u32, rows: u32, t_ms: u32) -> [u16; 3] {
    let _ = cols;
    node_q8(256 * nx as i32, 256 * ny as i32, rows, t_ms)
}

/// Colour at a position given in 1/256 of a 16 px unit (`x_q8`, `y_q8`; node
/// (`nx`, `ny`) of the 16 px grid is at `256 * nx`, `256 * ny`), `t_ms` after the
/// saver started; `rows16` is the height of the 16 px grid (`h / 16 + 1`), which
/// fixes where the ribbon sits whatever grid the caller samples on. 8.8 per
/// channel. A ribbon: a meandering bright lower edge, a long glow above it with
/// ray folds, green to teal to violet with height.
#[must_use]
pub fn node_q8(x_q8: i32, y_q8: i32, rows16: u32, t_ms: u32) -> [u16; 3] {
    let rows = rows16;
    // Slow modulation (Q8 scales): meander amplitude 0.6x..1.7x, meander
    // frequency (cross-fade of two sets), edge height +-14/256, third term 0..1, ray depth, hue span.
    let amp_q8 = 300 + 130 * lfo(0, t_ms) / 32768;
    let mix_q8 = 128 + 128 * lfo(1, t_ms) / 32768;
    let edge = EDGE_Y + 14 * lfo(2, t_ms) / 32768;
    let third_q8 = 128 + 128 * lfo(3, t_ms) / 32768;
    let ray_depth = RAY_DEPTH + 22000 * lfo(4, t_ms) / 32768;
    let fall_hi = FALL_HI + 340 * lfo(6, t_ms) / 32768;
    let gain_q8 = 240 + 24 * lfo(7, t_ms) / 32768;
    let hue_span = HUE_SPAN + 350 * lfo(5, t_ms) / 32768;
    let ph = |f: i32, sp: i32| (((i64::from(f) * i64::from(x_q8)) >> 8) as u32).wrapping_add(drift(sp, t_ms));
    let mut yc = edge * i64::from(rows);
    for ((fa, aa, sa), (fb, ab, sb)) in MEANDER.into_iter().zip(MEANDER_B) {
        let m = (256 - mix_q8) * aa * i64::from(sin(ph(fa, sa))) + mix_q8 * ab * i64::from(sin(ph(fb, sb)));
        yc += m / 256 * amp_q8 / 256 / 32768;
    }
    let (fx3, a3, sp3) = MEANDER3;
    yc += a3 * amp_q8 / 256 * third_q8 / 256 * i64::from(sin(ph(fx3, sp3))) / 32768;
    let d = i64::from(y_q8) - yc;
    let (dd, prof) = if d >= 0 {
        let p = if d >= FALL_LO { 0 } else { (32768 + i64::from(sin((16384 + d * 32768 / FALL_LO) as u32))) / 2 };
        (0, p)
    } else {
        let dd = -d;
        let p = if dd >= fall_hi {
            0
        } else {
            let u = (65536 - dd * 65536 / fall_hi) as u64;
            ((u * u) >> 17) as i64
        };
        (dd, p)
    };
    let rs: i64 = RAYS.iter().map(|&(fx, sp)| i64::from(sin(ph(fx, sp)))).sum::<i64>() / 2;
    let ray = 65536 - ray_depth + ray_depth * (rs + 32768) / 65536;
    // Glow: slow breathing (height, gain) plus a gentle shimmer that grows
    // with height above the edge, so the bright edge itself stays steady.
    let shim = 20 * i64::from(sin(ph(SHIMMER.0, SHIMMER.1))) / 32768 * dd.min(fall_hi) / fall_hi;
    let intensity = ((((prof * ray) >> 15) * gain_q8 / 256 * (256 + shim) / 256).clamp(0, 65536)) as u32; // 0..=65536

    let (hx, ha, hs) = HUE_WOBBLE;
    let h = dd * 65536 / hue_span + ha * i64::from(sin(ph(hx, hs))) / 32768;
    let h = h.clamp(0, 65535) as u32 * 2; // 0..=131070 over two palette spans
    let (i, f) = ((h >> 16) as usize, h & 0xFFFF);
    let mut out = [0u16; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let col = (STOPS[i][c] * (65536 - f) + STOPS[(i + 1).min(2)][c] * f) >> 16; // 0..=255
        *o = ((col * intensity) >> 8).max(SKY[c] * 256).min(65280) as u16;
    }
    capped(out)
}

/// Scales one node down (continuously) until it fits [`AURORA_L_MAX`].
fn capped(n: Node) -> Node {
    let max = u32::from(AURORA_L_MAX);
    if luminance(n, 1 << 16) <= max {
        return n;
    }
    let (mut lo, mut hi) = (0u32, 1u32 << 16);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if luminance(n, mid) <= max {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    n.map(|c| ((u32::from(c) * lo) >> 16) as u16)
}

#[cfg(test)]
mod tests;
