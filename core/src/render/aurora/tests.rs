extern crate std;

use alloc::vec::Vec;

use super::*;
use crate::render::art_field::ArtField;
use crate::render::paint_key::PaintKey;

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
    assert_eq!(probe(0)[1..3], [[8037, 21243, 28563], [3754, 20702, 17484]]);
    assert_eq!(probe(60_000)[1..3], [[11343, 14770, 25522], [4086, 17653, 11605]]);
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
fn art_field_blank_set_row_grid() {
    let key = PaintKey::of(1);
    let mut f = ArtField::blank(320, 240, key, [1, 2, 3]);
    assert_eq!(f.grid(), (21, 16));
    assert_eq!(ArtField::blank(240, 240, key, [1, 2, 3]).grid(), (16, 16));
    assert_eq!(f.at(100, 100), [0, 0, 0]);
    // Row 3 lit: pixels on y = 48 take its colour, row 0 stays black.
    f.set_node_row(3, (0..21).map(|_| [256 * 100, 256 * 50, 256 * 25]));
    assert_eq!(f.at(40, 48), [800, 400, 200]);
    assert_eq!(f.at(40, 0), [0, 0, 0]);
    // Only the two cells touching row 3 changed: y in 32..64.
    assert_eq!(f.at(40, 31), [0, 0, 0]);
    assert_ne!(f.at(40, 33), [0, 0, 0]);
    assert_ne!(f.at(40, 63), [0, 0, 0]);
    assert_eq!(f.at(40, 64), [0, 0, 0]);
    // Out of range is a no-op, short iterators keep old nodes.
    f.set_node_row(99, core::iter::empty());
    f.set_node_row(3, core::iter::once([0, 0, 0]));
    assert_eq!(f.at(0, 48), [0, 0, 0]);
    assert_eq!(f.at(40, 48), [800, 400, 200]);
}
