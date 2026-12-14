extern crate std;

use alloc::vec::Vec;

use super::*;

const GRIDS: [(u32, u32); 2] = [(16, 16), (21, 16)];
const TEN_MIN: u32 = 600_000;

fn field(cols: u32, rows: u32, t: u32) -> Vec<[u16; 3]> {
    (0..rows).flat_map(|ny| (0..cols).map(move |nx| node(nx, ny, cols, rows, t))).collect()
}

#[test]
fn sine_is_close_and_odd() {
    assert_eq!(sin(0), 0);
    assert_eq!(sin(16384), 32768);
    assert_eq!(sin(49152), -32768);
    for p in (0..65536).step_by(97) {
        assert_eq!(sin(p), -sin(p + 32768));
    }
}

#[test]
fn node_is_deterministic_and_moves() {
    for (c, r) in GRIDS {
        for t in [0, 5_000, 60_000] {
            assert_eq!(field(c, r, t), field(c, r, t));
        }
        assert_ne!(field(c, r, 0), field(c, r, 60_000));
    }
}

/// Exact node values. Sky probes are exact by construction; lit probes are
/// pinned from the implementation.
#[test]
fn node_golden_table() {
    let probe = |t| [(3, 2), (4, 10), (12, 9), (15, 15)].map(|(x, y)| node(x, y, 16, 16, t));
    for t in [0, 5_000, 60_000] {
        assert_eq!(probe(t)[0], [256, 512, 1792], "t={t}");
        assert_eq!(probe(t)[3], [256, 512, 1792], "t={t}");
    }
    assert_eq!(probe(0)[1..3], [[13981, 9256, 22755], [2681, 16176, 14532]]);
    assert_eq!(probe(60_000)[1..3], [[15862, 7070, 22570], [1226, 6497, 5304]]);
}

#[test]
fn minimum_motion() {
    for (c, r) in GRIDS {
        let mut least = u32::MAX;
        let mut t = 0;
        while t + SWEEP_MS <= TEN_MIN {
            let (a, b) = (field(c, r, t), field(c, r, t + SWEEP_MS));
            let max = a.iter().zip(&b).flat_map(|(p, q)| (0..3).map(move |ch| u32::from(p[ch]).abs_diff(u32::from(q[ch])))).max().unwrap();
            least = least.min(max);
            t += 400;
        }
        assert!(least >= 256, "{c}x{r}: motion stalls, least window max {least}");
        // Floor 512 (half of the 1024 the design budgets per sweep), not 1024/2 written as arithmetic.
        assert!(least >= 512, "{c}x{r}: too slow, {least}");
    }
}

#[test]
fn slew_per_sweep_is_bounded() {
    for (c, r) in GRIDS {
        let mut worst = 0u32;
        let mut t = 0;
        while t + SWEEP_MS <= TEN_MIN {
            let (a, b) = (field(c, r, t), field(c, r, t + SWEEP_MS));
            for (p, q) in a.iter().zip(&b) {
                for ch in 0..3 {
                    worst = worst.max(u32::from(p[ch]).abs_diff(u32::from(q[ch])));
                }
            }
            t += 400;
        }
        assert!(worst <= AURORA_MAX_STEP, "{c}x{r}: worst {worst} > {AURORA_MAX_STEP}");
        assert!(worst > 0);
    }
}

#[test]
fn luminance_is_bounded() {
    for (c, r) in GRIDS {
        let mut t = 0;
        let mut peak = 0;
        while t <= TEN_MIN {
            for n in field(c, r, t) {
                let l = luminance(n, 1 << 16);
                peak = peak.max(l);
                assert!(l <= u32::from(AURORA_L_MAX), "t={t} {n:?} l={l}");
            }
            t += 1_000;
        }
        assert!(peak > 0);
    }
}

#[test]
fn node_q8_on_the_16_px_grid_is_node() {
    for (nx, ny, t) in [(3u32, 2u32, 0u32), (4, 10, 5_000), (12, 9, 60_000)] {
        assert_eq!(node_q8(256 * nx as i32, 256 * ny as i32, 16, t), node(nx, ny, 16, 16, t));
    }
}

#[test]
fn spline_nodes_stay_under_the_luminance_cap() {
    // 22 x 32 spline grid of a 320x240 panel.
    let mut t = 0;
    while t <= TEN_MIN {
        for k in 0..32i32 {
            for j in 0..22i32 {
                let n = node_q8(256 * j - 128, 128 * k - 64, 16, t);
                assert!(luminance(n, 1 << 16) <= u32::from(AURORA_L_MAX), "t={t} ({j},{k})");
            }
        }
        t += 7_000;
    }
}

/// Edge row (first node above the ribbon's bright core) per column, a crude
/// shape profile: the row of peak luminance in each column.
fn profile(t: u32) -> Vec<i32> {
    (0..21u32)
        .map(|nx| (0..16u32).max_by_key(|&ny| luminance(node(nx, ny, 21, 16, t), 1 << 16)).unwrap() as i32)
        .collect()
}

#[test]
fn shape_evolves_over_minutes() {
    let (a, b, c) = (profile(0), profile(180_000), profile(360_000));
    let d = |p: &[i32], q: &[i32]| p.iter().zip(q).map(|(x, y)| (x - y).abs()).sum::<i32>();
    assert!(d(&a, &b) >= 8, "t=0 vs 3min: {a:?} {b:?}");
    assert!(d(&b, &c) >= 8, "3min vs 6min: {b:?} {c:?}");
    assert!(d(&a, &c) >= 8, "t=0 vs 6min: {a:?} {c:?}");
    // Wiggliness (sum of column-to-column steps) also changes.
    let w = |p: &[i32]| p.windows(2).map(|x| (x[0] - x[1]).abs()).sum::<i32>();
    let ws: Vec<i32> = [0, 60_000, 120_000, 180_000, 240_000, 300_000, 360_000].map(|t| w(&profile(t))).to_vec();
    assert!(ws.iter().max().unwrap() - ws.iter().min().unwrap() >= 3, "{ws:?}");
}

/// Glow extent (nodes above the peak row with luminance >= 1/8 of the peak)
/// and total luminance of column `nx`.
fn glow(nx: u32, t: u32) -> (u32, u32) {
    let l: Vec<u32> = (0..16u32).map(|ny| luminance(node(nx, ny, 16, 16, t), 1 << 16)).collect();
    let peak = *l.iter().max().unwrap();
    (l.iter().filter(|&&v| v * 8 >= peak).count() as u32, l.iter().sum())
}

#[test]
fn glow_height_and_intensity_vary_over_time() {
    let ts: Vec<u32> = (0..12).map(|i| i * 13_000).collect();
    let all: Vec<Vec<(u32, u32)>> = ts.iter().map(|&t| (0..16).map(|nx| glow(nx, t)).collect()).collect();
    let h: Vec<u32> = all.iter().map(|c| c.iter().map(|g| g.0).sum()).collect();
    let i: Vec<u32> = all.iter().map(|c| c.iter().map(|g| g.1).sum()).collect();
    assert!(h.iter().max().unwrap() - h.iter().min().unwrap() >= 4, "glow height {h:?}");
    let (lo, hi) = (*i.iter().min().unwrap(), *i.iter().max().unwrap());
    assert!(hi * 100 >= lo * 104, "glow intensity {i:?}");
}
