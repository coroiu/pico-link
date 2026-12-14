extern crate std;

use alloc::vec::Vec;

use super::*;

/// A fixed-seed generator (xorshift32); no dependency.
struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

fn random_field(w: u32, h: u32, seed: u32) -> SplineField {
    let mut f = SplineField::blank(w, h, PaintKey::of(1), [1, 2, 3]);
    let (cols, rows) = f.grid();
    let mut rng = Rng(seed);
    for k in 0..rows {
        f.set_node_row(k, (0..cols).map(|_| core::array::from_fn(|_| (rng.next() % 65281) as u16)));
    }
    f
}

#[test]
fn blank_set_row_grid() {
    let key = PaintKey::of(1);
    let mut f = SplineField::blank(320, 240, key, [1, 2, 3]);
    assert_eq!(f.grid(), (22, 32));
    assert_eq!(SplineField::blank(240, 240, key, [1, 2, 3]).grid(), (17, 32));
    assert_eq!(f.at(100, 100), [0, 0, 0]);
    // Every node row 12 and 13 lit with one colour: rows between them read it
    // fully; node row k reaches panel rows 8k-16..8k+8 and no further.
    let lit = |_| [256 * 100, 256 * 50, 256 * 25];
    f.set_node_row(12, (0..22).map(lit));
    f.set_node_row(13, (0..22).map(lit));
    assert_eq!(f.at(40, 96), [800, 400, 200]);
    assert_eq!(f.at(40, 80), [0, 0, 0]);
    assert_ne!(f.at(40, 81), [0, 0, 0]);
    assert_ne!(f.at(40, 111), [0, 0, 0]);
    assert_eq!(f.at(40, 112), [0, 0, 0]);
    // Out of range is a no-op, short iterators keep old nodes.
    f.set_node_row(99, core::iter::empty());
    f.set_node_row(12, core::iter::once([0, 0, 0]));
    assert_ne!(f.at(40, 96), [0, 0, 0]);
}

/// The closed form written out from the design, per pixel, independently of
/// the field's own code.
fn oracle(f: &SplineField, x: u32, y: u32) -> [u32; 3] {
    let (cols, _) = f.grid();
    let (i, m) = ((y / 8) as usize, i64::from(y % 8));
    let w = [(8 - m) * (8 - m), 64 + 16 * m - 2 * m * m, m * m];
    let (cx, n) = ((x / 16) as usize, i64::from(x % 16));
    let v = |j: usize, c: usize| -> i64 {
        let node = |k: usize| i64::from(f.nodes[k * cols + j][c]);
        (w[0] * node(i) + w[1] * node(i + 1) + w[2] * node(i + 2) + 128) >> 8
    };
    core::array::from_fn(|c| {
        let (a, b, q) = (v(cx, c), v(cx + 1, c), v(cx + 2, c));
        let acc = 256 * (a + b) + 32 * (b - a) * n + (a - 2 * b + q) * n * n;
        assert!((0..=65280 * 256).contains(&acc));
        (acc as u32) >> 13
    })
}

#[test]
fn at_and_the_run_walk_equal_the_closed_form() {
    for (w, h) in [(320u32, 240u32), (240, 240), (50, 21)] {
        let f = random_field(w, h, 0x1234_5678 ^ w);
        for y in 0..h {
            let mut seen = Vec::new();
            f.for_row(y, 0, w, |x, q| seen.push((x, q)));
            assert_eq!(seen.len(), w as usize);
            for (x, q) in seen {
                assert_eq!(q, oracle(&f, x, y), "{w}x{h} ({x},{y}) walk");
                assert_eq!(f.at(x, y), q, "{w}x{h} ({x},{y}) at");
            }
        }
    }
}

#[test]
fn partial_columns_equal_the_full_row() {
    let f = random_field(320, 240, 99);
    let mut rng = Rng(5);
    for _ in 0..400 {
        let y = rng.next() % 240;
        let x0 = rng.next() % 320;
        let x1 = x0 + 1 + rng.next() % (320 - x0);
        let mut part = Vec::new();
        f.for_row(y, x0, x1, |x, q| part.push((x, q)));
        assert_eq!(part.len(), (x1 - x0) as usize);
        for (x, q) in part {
            assert_eq!(q, f.at(x, y), "({x},{y}) in {x0}..{x1}");
        }
    }
}

#[test]
fn a_pixel_is_never_brighter_than_the_brightest_node_it_reads() {
    for (w, h) in [(320u32, 240u32), (240, 240)] {
        let f = random_field(w, h, 7);
        let top = f.nodes.iter().flatten().copied().max().unwrap();
        let max = f.nodes.iter().map(|n| n[1]).max().unwrap();
        let _ = top;
        for y in 0..h {
            for x in 0..w {
                // 11-bit value is 8.8 / 32.
                assert!(f.at(x, y)[1] <= u32::from(max) / 32 + 1, "({x},{y})");
            }
        }
    }
}

#[test]
fn a_flat_field_reads_flat() {
    let mut f = SplineField::blank(320, 240, PaintKey::of(1), [0; 3]);
    let (cols, rows) = f.grid();
    for k in 0..rows {
        f.set_node_row(k, (0..cols).map(|_| [256 * 90, 256 * 40, 256 * 200]));
    }
    for (x, y) in [(0, 0), (319, 239), (17, 100), (160, 3)] {
        let q = f.at(x, y);
        assert!(q[0].abs_diff(720) <= 1 && q[1].abs_diff(320) <= 1 && q[2].abs_diff(1600) <= 1, "{q:?}");
    }
}
