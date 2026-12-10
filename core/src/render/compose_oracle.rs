//! The frozen reference for the 666 line compositor (bead `pico-link-737a`,
//! design `.planning/design/2026-12-10-compose-speed.md` sections 2.4 and 6, B0).
//!
//! This is `art_layer::rows666` and the ground resolve behind it
//! (`GroundRef::resolve666`, `resolve_run666`, `keyed`, `Lift::terms`) exactly
//! as they were at `b081337b`, copied rather than called, so that rewriting the
//! live kernels (B1 to B3) cannot move the reference with them. Only code the
//! single-pass work leaves alone is shared: `ArtField::for_cells`, the dither
//! table, `expand666`, the art-rect path (`ArtLayer::keys_to_art666`) and the
//! `Lift` tints.
//!
//! The contract is byte equality of the live compositor with this one for every
//! framebuffer, backdrop, art layer, `y0` and `rows`. Compiled for tests and
//! for the `compose-oracle` feature only; never in firmware. Deleted by B3 when
//! the goldens (`core/tests/goldens/compose666.txt`) take over.

#![allow(clippy::many_single_char_names)]

use super::art_layer::{expand666, ArtLayer, ART_KEY};
use super::backdrop::{flat565, is_key, GroundRef, Lift, KEY_FIELD, RUN_MAX, THRESHOLDS_RUN};
use crate::render::art_layer::DITHER_SIDE;

/// `Lift::terms` as it was.
fn terms(lift: Lift) -> (u32, [u32; 3]) {
    let (tint, permille) = lift.tint();
    let alpha = (permille << 16) / 1000;
    let [r, g, b] = tint;
    let add = |t: u8| (u32::from(t) << 3) * alpha + (1 << 15);
    ((1 << 16) - alpha, [add(r), add(g), add(b)])
}

/// `Lift::over11` as it was.
fn over11(lift: Lift, [r, g, b]: [u32; 3]) -> [u32; 3] {
    let (keep, [ar, ag, ab]) = terms(lift);
    [(r * keep + ar) >> 16, (g * keep + ag) >> 16, (b * keep + ab) >> 16]
}

/// `keyed` as it was.
fn keyed(q: [u32; 3], key: u16) -> [u32; 3] {
    if key == KEY_FIELD {
        return q;
    }
    Lift::from_key(key).map_or(q, |l| over11(l, q))
}

/// `resolve_run666` as it was.
fn resolve_run666(ui: &[u16], out: &mut [u8], thresholds: &[[u32; 2]], [mut r, mut g, mut b]: [u32; 3], step: &[u32; 3]) {
    let [dr, dg, db] = *step;
    for ((&key, o), &[_, t]) in ui.iter().zip(out.chunks_exact_mut(3)).zip(thresholds) {
        if key == KEY_FIELD {
            o[0] = (((r + t) >> 16) & 0xFC) as u8;
            o[1] = (((g + t) >> 16) & 0xFC) as u8;
            o[2] = (((b + t) >> 16) & 0xFC) as u8;
        } else if is_key(key) {
            let [vr, vg, vb] = keyed([r >> 13, g >> 13, b >> 13], key).map(|c| c << 13);
            o[0] = (((vr + t) >> 16) & 0xFC) as u8;
            o[1] = (((vg + t) >> 16) & 0xFC) as u8;
            o[2] = (((vb + t) >> 16) & 0xFC) as u8;
        }
        r = r.wrapping_add(dr);
        g = g.wrapping_add(dg);
        b = b.wrapping_add(db);
    }
}

/// `GroundRef::resolve666` as it was.
fn resolve666(ground: GroundRef<'_>, y: u32, x0: u32, x1: u32, ui: &[u16], out: &mut [u8]) {
    match ground {
        GroundRef::Flat(flat) => {
            for x in x0 as usize..x1 as usize {
                if is_key(ui[x]) {
                    expand666(flat565(flat, ui[x]), &mut out[3 * x..3 * x + 3]);
                }
            }
        }
        GroundRef::Field(field) => {
            let thresholds = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
            field.for_cells(y, x0, x1, |x, len, value, step| {
                let (mut at, end) = (x as usize, (x + len) as usize);
                let mut value = value;
                while at < end {
                    let n = (end - at).min(RUN_MAX);
                    resolve_run666(&ui[at..at + n], &mut out[3 * at..3 * (at + n)], &thresholds[at % DITHER_SIDE..], value, &step);
                    value = core::array::from_fn(|c| value[c].wrapping_add(step[c].wrapping_mul(n as u32)));
                    at += n;
                }
            });
        }
        GroundRef::Spline(field) => {
            // The per-pixel closed form: independent of the run kernels.
            let t = &THRESHOLDS_RUN[y as usize % DITHER_SIDE];
            for x in x0 as usize..x1 as usize {
                let key = ui[x];
                if !is_key(key) {
                    continue;
                }
                let acc = field.acc_at(x as u32, y);
                let [vr, vg, vb] = if key == KEY_FIELD { acc } else { keyed(acc.map(|c| c >> 13), key).map(|c| c << 13) };
                let th = t[x % DITHER_SIDE][1];
                out[3 * x] = (((vr + th) >> 16) & 0xFC) as u8;
                out[3 * x + 1] = (((vg + th) >> 16) & 0xFC) as u8;
                out[3 * x + 2] = (((vb + th) >> 16) & 0xFC) as u8;
            }
        }
    }
}

/// `art_layer::rows666` with a ground, as it was: expand every pixel, resolve
/// the ground's columns, then let the art overwrite its own keys.
pub(super) fn rows666_reference(ground: GroundRef<'_>, art: Option<&ArtLayer<'_>>, fb: &[u16], width: u32, y0: u32, rows: u32, out: &mut [u8]) -> usize {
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
        resolve666(ground, y, 0, a, ui, out);
        resolve666(ground, y, b, width, ui, out);
        let inside = &ui[a as usize..b as usize];
        let lift = |&u: &u16| u != ART_KEY && is_key(u);
        if let (Some(first), Some(last)) = (inside.iter().position(lift), inside.iter().rposition(lift)) {
            resolve666(ground, y, a + first as u32, a + last as u32 + 1, ui, out);
        }
        if let Some(art) = art {
            art.keys_to_art666(None, y, ui, out);
            art.frame_to_art666(ground, y, ui, out, |col, out| resolve666(ground, y, col, col + 1, ui, out));
        }
    }
    len * 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::art_layer::{ArtPixels, ArtPlacement, KeepProfile, TileFrame};
    use crate::render::backdrop::{Backdrop, Compositor, Resolve, KEY_LIFT_ALERT, KEY_LIFT_DIALOG, KEY_LIFT_PANEL, KEY_LIFT_SELECTED};
    use crate::render::idle_view::IdleArt;
    use alloc::vec;
    use alloc::vec::Vec;
    use embedded_graphics::pixelcolor::Rgb565;

    /// A small fixed-seed generator (xorshift32); no dependency.
    struct Rng(u32);
    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }
        fn below(&mut self, n: u32) -> u32 {
            self.next() % n
        }
    }

    const KEYS: [u16; 5] = [KEY_FIELD, KEY_LIFT_PANEL, KEY_LIFT_DIALOG, KEY_LIFT_SELECTED, KEY_LIFT_ALERT];

    /// A framebuffer of runs of length 1 to 40, each one of: a key, a value one
    /// bit away from a key, or an arbitrary UI value.
    fn noise_frame(rng: &mut Rng, n: usize) -> Vec<u16> {
        let mut fb = Vec::with_capacity(n);
        while fb.len() < n {
            let run = 1 + rng.below(40) as usize;
            let v = match rng.below(4) {
                0 | 1 => KEYS[rng.below(5) as usize],
                2 => KEYS[rng.below(5) as usize] ^ (1 << rng.below(16)),
                _ => rng.next() as u16,
            };
            let take = run.min(n - fb.len());
            fb.extend(core::iter::repeat(v).take(take));
        }
        fb
    }

    fn placement(x: u32, y: u32, w: u32, h: u32, keep: KeepProfile, frame: TileFrame) -> ArtPlacement {
        ArtPlacement { x, y, w, h, keep, frame }
    }

    /// Candidate against reference over several band shapes of one frame.
    fn check(label: &str, comp: &Compositor<'_>, fb: &[u16], width: u32, height: u32) {
        let mut want = vec![0u8; fb.len() * 3];
        let mut got = vec![0u8; fb.len() * 3];
        // Whole frame, 8-row strips (as C calls it), single rows, odd bands.
        let mut bands: Vec<(u32, u32)> = vec![(0, height), (13, 6), (1, 1), (height - 1, 1), (3, height - 3)];
        bands.extend((0..height).step_by(8).map(|y| (y, 8.min(height - y))));
        bands.extend((0..height).map(|y| (y, 1)));
        for (y0, rows) in bands {
            let n = rows as usize * width as usize * 3;
            want[..n].fill(0xAA);
            got[..n].fill(0x55);
            let a = comp.compose_rows666_reference(fb, width, y0, rows, &mut want[..n]);
            let b = comp.compose_rows666(fb, width, y0, rows, &mut got[..n]);
            assert_eq!(a, n, "{label}: reference wrote {a} for y0 {y0} rows {rows}");
            assert_eq!(b, a, "{label}: byte count differs for y0 {y0} rows {rows}");
            if let Some(i) = (0..n).find(|&i| want[i] != got[i]) {
                let px = i / 3;
                panic!(
                    "{label}: y0 {y0} rows {rows}: first difference at x {} y {} channel {}: want {:#04x} got {:#04x} (ui {:#06x})",
                    px % width as usize,
                    y0 as usize + px / width as usize,
                    i % 3,
                    want[i],
                    got[i],
                    fb[y0 as usize * width as usize + px]
                );
            }
        }
    }

    #[test]
    fn adversarial_noise_matches_the_reference() {
        let mut rng = Rng(0x9E37_79B9);
        let mut compared = 0u32;
        for (width, height) in [(320u32, 40u32), (240, 40), (197, 24)] {
            let field = Backdrop::house(width, height);
            let flat = Backdrop::flat(Rgb565::new(3, 9, 5));
            for round in 0..6 {
                let fb = noise_frame(&mut rng, (width * height) as usize);
                // Art rects at columns that are not multiples of 16, framed and not.
                let (ax, ay, aw, ah) = (7 + rng.below(30), 3 + rng.below(6), 61 + rng.below(40), 14 + rng.below(8));
                let (aw, ah) = (aw.min(width - ax), ah.min(height - ay));
                let px5: Vec<u16> = (0..(aw * ah) as usize).map(|_| rng.next() as u16).collect();
                let px8: Vec<u8> = (0..(aw * ah * 3) as usize).map(|_| rng.next() as u8).collect();
                let scrim = placement(ax, ay, aw, ah, KeepProfile::Full, TileFrame::SQUARE).with_scrim(0..height, 600, [9, 20, 30]);
                let placements = [
                    placement(ax, ay, aw, ah, KeepProfile::Full, TileFrame::SQUARE),
                    placement(ax, ay, aw, ah, KeepProfile::Full, TileFrame::SPLIT),
                    scrim,
                    scrim.framed(TileFrame::SPLIT).dimmed(),
                ];
                // A frame whose art rect is all key, the other half noise.
                let mut keyed_fb = fb.clone();
                for y in ay..ay + ah {
                    let at = (y * width + ax) as usize;
                    keyed_fb[at..at + aw as usize].fill(ART_KEY);
                }
                for (bi, backdrop) in [&field, &flat].into_iter().enumerate() {
                    let comp = Compositor { backdrop, art: None, resolve: Resolve::Keys };
                    check(&format!("{width}x{height} r{round} b{bi} no art"), &comp, &fb, width, height);
                    compared += 1;
                    for (pi, &p) in placements.iter().enumerate() {
                        for (fi, frame_fb) in [&fb, &keyed_fb].into_iter().enumerate() {
                            for (pixels, name) in [(ArtPixels::Rgb565(&px5), "565"), (ArtPixels::Rgb888(&px8), "888")] {
                                let art = IdleArt { pixels, w: aw as u16, h: ah as u16, generation: 1 };
                                let layer = ArtLayer::new(p, &art).expect("sizes match");
                                let comp = Compositor { backdrop, art: Some(layer), resolve: Resolve::Keys };
                                check(&format!("{width}x{height} r{round} b{bi} p{pi} f{fi} {name}"), &comp, frame_fb, width, height);
                                compared += 1;
                            }
                        }
                    }
                }
            }
        }
        // A sweep that compared nothing proves nothing.
        assert!(compared >= 3 * 6 * 2 * (1 + 4 * 2 * 2), "only {compared} comparisons ran");
    }

    /// Bare frames with a single odd pixel at and around every cell edge, so
    /// runs straddle the bare/mixed classification at every phase, with and
    /// without an art rect, at widths that are not multiples of 16.
    #[test]
    fn sparse_odd_pixels_at_cell_edges_match_the_reference() {
        let mut rng = Rng(0xC0FF_EE11);
        let mut compared = 0u32;
        for (width, height) in [(197u32, 20u32), (241, 20), (317, 20), (320, 20)] {
            let field = Backdrop::house(width, height);
            let flat = Backdrop::flat(Rgb565::new(3, 9, 5));
            let mut fb = vec![KEY_FIELD; (width * height) as usize];
            for y in 0..height {
                for e in (0..width).step_by(16) {
                    for d in [0u32, 1, 15, 16, 17] {
                        let x = (e + d).wrapping_sub(1 + rng.below(2));
                        if x < width && rng.below(3) == 0 {
                            let v = match rng.below(3) {
                                0 => KEYS[rng.below(5) as usize],
                                1 => KEYS[rng.below(5) as usize] ^ (1 << rng.below(16)),
                                _ => rng.next() as u16,
                            };
                            fb[(y * width + x) as usize] = v;
                        }
                    }
                }
            }
            let (ax, ay, aw, ah) = (5 + rng.below(20), 2, 70 + rng.below(30), 12);
            let aw = aw.min(width - ax);
            let px5: Vec<u16> = (0..(aw * ah) as usize).map(|_| rng.next() as u16).collect();
            let art = IdleArt { pixels: ArtPixels::Rgb565(&px5), w: aw as u16, h: ah as u16, generation: 1 };
            for backdrop in [&field, &flat] {
                let comp = Compositor { backdrop, art: None, resolve: Resolve::Keys };
                check(&format!("sparse {width} no art"), &comp, &fb, width, height);
                for frame in [TileFrame::SQUARE, TileFrame::SPLIT] {
                    let layer = ArtLayer::new(placement(ax, ay, aw, ah, KeepProfile::Full, frame), &art).expect("sizes match");
                    let comp = Compositor { backdrop, art: Some(layer), resolve: Resolve::Keys };
                    check(&format!("sparse {width} art"), &comp, &fb, width, height);
                    compared += 1;
                }
            }
        }
        assert!(compared >= 16, "only {compared} comparisons ran");
    }

    #[test]
    fn lift_keys_inside_a_keyed_art_rect_match_the_reference() {
        // The art rect is all ART_KEY except chosen lift keys; the span of
        // lift keys per row (none, one, edges, interior, adjacent) must
        // resolve exactly as the reference's separate scan does.
        let (w, h) = (96u32, 24u32);
        let (ax, ay, aw, ah) = (13u32, 2u32, 50u32, 16u32);
        let field = Backdrop::house(w, h);
        let flat = Backdrop::flat(Rgb565::new(3, 9, 5));
        let px5: Vec<u16> = (0..(aw * ah) as usize).map(|i| (i as u16).wrapping_mul(2531)).collect();
        let art = IdleArt { pixels: ArtPixels::Rgb565(&px5), w: aw as u16, h: ah as u16, generation: 1 };
        let lifts = [KEY_LIFT_PANEL, KEY_LIFT_SELECTED, KEY_LIFT_DIALOG, KEY_LIFT_ALERT];
        let mut compared = 0u32;
        for case in 0..8u32 {
            let mut fb = vec![ART_KEY; (w * h) as usize];
            for y in 0..h {
                let at = |x: u32| (y * w + x) as usize;
                let cols: Vec<u32> = match (case + y) % 8 {
                    0 => vec![],
                    1 => vec![ax],
                    2 => vec![ax + aw - 1],
                    3 => vec![ax, ax + aw - 1],
                    4 => vec![ax + 20],
                    5 => vec![ax + 20, ax + 21, ax + 22],
                    6 => vec![ax + 1, ax + aw - 2],
                    _ => vec![ax - 1, ax + aw], // just outside the rect
                };
                for (i, x) in cols.into_iter().enumerate() {
                    fb[at(x)] = lifts[(i + y as usize) % 4];
                }
            }
            for backdrop in [&field, &flat] {
                for frame in [TileFrame::SQUARE, TileFrame::SPLIT] {
                    let layer = ArtLayer::new(placement(ax, ay, aw, ah, KeepProfile::Full, frame), &art).expect("sizes match");
                    let comp = Compositor { backdrop, art: Some(layer), resolve: Resolve::Keys };
                    check(&format!("lift span case {case}"), &comp, &fb, w, h);
                    compared += 1;
                }
            }
        }
        assert_eq!(compared, 32);
    }

    #[test]
    fn the_reference_itself_notices_a_one_level_change() {
        let mut rng = Rng(7);
        let (w, h) = (64u32, 16u32);
        let backdrop = Backdrop::house(w, h);
        let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
        let fb = noise_frame(&mut rng, (w * h) as usize);
        let mut a = vec![0u8; fb.len() * 3];
        let mut b = vec![0u8; fb.len() * 3];
        comp.compose_rows666_reference(&fb, w, 0, h, &mut a);
        comp.compose_rows666(&fb, w, 0, h, &mut b);
        assert_eq!(a, b);
        b[3 * 17 + 1] ^= 4; // one output level (bit 2 is the lowest significant bit)
        assert_ne!(a, b);
    }
}
