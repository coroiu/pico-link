//! The aurora screensaver's field: node colours as a pure function of
//! position and time. Integer only, no allocation. Palette, speeds and
//! envelope below are placeholders (Uma owns the values); changing them
//! changes only the goldens.
//!
//! One node row is regenerated per step; see
//! `.planning/design/2026-12-10-aurora-screensaver.md` sec 2.

use super::art_field::{luminance, Node};

/// Brightest node luminance (linear, `0..=65535`). Separate from
/// `FIELD_L_MAX`: nothing is drawn over the aurora.
pub const AURORA_L_MAX: u16 = 9000;
/// Largest change of any channel (8.8) of any node over [`SWEEP_MS`]: 3 of 255.
pub const AURORA_MAX_STEP: u32 = 3 * 256;
/// One step regenerates one node row.
pub const AURORA_STEP_MS: u32 = 100;
/// Every node row is refreshed once per sweep (16 rows at one per step).
pub const SWEEP_MS: u32 = 16 * AURORA_STEP_MS;

/// Palette stops (8-bit): green, teal, violet.
const STOPS: [[u32; 3]; 3] = [[40, 255, 110], [30, 190, 200], [150, 80, 230]];
/// Band (x frequency, y frequency, drift speed), phase units (65536 = one
/// turn) per node, per node row, per second.
const BANDS: [(i32, i32, i32); 3] = [(2600, 900, 40), (-1700, 1500, -65), (900, -600, 50)];
/// Hue drift, phase units per second.
const HUE_SPEED: i32 = 30;
/// Envelope: the bright band covers this fraction (of 65536) of the height.
const ENV_SPAN: u32 = 55700;

/// Sine of `phase` (65536 = one turn) in `-32768..=32768`. Parabola with one
/// refinement pass: within 0.2% of a real sine, no table, no floats.
fn sin(phase: u32) -> i32 {
    let p = (phase & 0xFFFF) as i64;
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
/// saver started. 8.8 per channel.
#[must_use]
pub fn node(nx: u32, ny: u32, cols: u32, rows: u32, t_ms: u32) -> [u16; 3] {
    let _ = cols;
    // Bands: mean of three sines, 0..=65536.
    let mut sum = 0i32;
    for (fx, fy, speed) in BANDS {
        let ph = (fx.wrapping_mul(nx as i32) as u32).wrapping_add(fy.wrapping_mul(ny as i32) as u32).wrapping_add(drift(speed, t_ms));
        sum += sin(ph);
    }
    let w = (sum / 3 + 32768).clamp(0, 65536) as u32;

    // Vertical envelope: a half sine over the top of the panel, dark below.
    let u = ny * 65536 / rows.saturating_sub(1).max(1);
    let hump = if u >= ENV_SPAN { 0 } else { sin(u * 32768 / ENV_SPAN).max(0) as u32 };
    let intensity = (w * hump) >> 15; // 0..=65536

    // Hue from a slow wave over x and y.
    let hue_ph = (nx * 1500).wrapping_add(ny * 700).wrapping_add(drift(HUE_SPEED, t_ms));
    let h = ((sin(hue_ph) + 32768) as u32).min(65535) * 2; // 0..=131070 over two palette spans
    let (i, f) = ((h >> 16) as usize, h & 0xFFFF);
    let mut out = [0u16; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let col = (STOPS[i][c] * (65536 - f) + STOPS[(i + 1).min(2)][c] * f) >> 16; // 0..=255
        *o = ((col * intensity) >> 8).min(65280) as u16;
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
