// Small test coordinates as floats.
#![allow(clippy::cast_precision_loss)]

extern crate std;

use alloc::vec;
use alloc::vec::Vec;

use embedded_graphics::pixelcolor::Rgb565;

use super::*;
use crate::render::art_field::{FIELD_L_MAX, FIELD_L_MAX_HOUSE};
use crate::render::art_layer::{ArtPixels, ArtPlacement, KeepProfile, TileFrame};

const H: u32 = 240;
const SIDE: usize = 160;
const KEYS: [u16; 5] = [KEY_FIELD, KEY_LIFT_PANEL, KEY_LIFT_DIALOG, KEY_LIFT_SELECTED, KEY_LIFT_ALERT];

fn image(paint: impl Fn(f32, f32) -> Rgb8) -> Vec<u8> {
    (0..SIDE * SIDE).flat_map(|i| paint((i % SIDE) as f32 / SIDE as f32, (i / SIDE) as f32 / SIDE as f32)).collect()
}

fn art(px: &[u8]) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb888(px), w: SIDE as u16, h: SIDE as u16, generation: 1 }
}

fn disc(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> bool {
    (x - cx) * (x - cx) + (y - cy) * (y - cy) < r * r
}

/// Rough ports of the mock generator's `dusk`, `kiln` and `paper` covers.
fn covers() -> [Vec<u8>; 3] {
    [
        image(|x, y| match () {
            () if disc(x, y, 0.5, 0.5, 0.19) => [255, 232, 176],
            () if y > 0.63 => [14, 26, 54],
            () if y > 0.52 => [224, 72, 96],
            () if y > 0.34 => [96, 30, 110],
            () => [20, 16, 58],
        }),
        image(|x, y| match () {
            () if disc(x, y, 0.34, 0.66, 0.21) => [44, 26, 34],
            () if disc(x, y, 0.62, 0.40, 0.30) => [240, 222, 190],
            () => [188, 78, 44],
        }),
        image(|x, y| match () {
            () if disc(x, y, 0.74, 0.72, 0.15) => [214, 52, 40],
            () if (y - 0.26).abs() < 0.03 && x < 0.6 => [22, 22, 26],
            () => [230, 226, 214],
        }),
    ]
}

fn backdrops(w: u32) -> Vec<Backdrop> {
    let mut all = vec![Backdrop::house(w, H)];
    all.extend(covers().iter().map(|px| Backdrop::cover(&art(px), 1, w, H)));
    all
}

/// Runs of every key, broken up by UI pixels, shifted from row to row.
fn ui(w: u32) -> Vec<u16> {
    (0..w * H)
        .map(|i| {
            let n = (i % w + (i / w) * 3) as usize % 29;
            KEYS.get(n / 5).copied().unwrap_or((i.wrapping_mul(2_654_435_761) >> 7) as u16 & !0x0800)
        })
        .collect()
}

fn lum(c: Rgb8) -> f64 {
    let [r, g, b] = c.map(|c| {
        let c = f64::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[test]
fn the_key_family_is_exactly_five_values_and_unkey_leaves_it() {
    assert_eq!((0..=u16::MAX).filter(|&v| is_key(v)).collect::<Vec<_>>(), KEYS);
    for v in 0..=u16::MAX {
        let u = unkey(v);
        assert!(!is_key(u));
        assert_eq!(u, if is_key(v) { v - 1 } else { v });
    }
    for lift in Lift::ALL {
        assert_eq!(Lift::from_key(lift.key()), Some(lift));
        assert!((0..=u16::MAX).all(|base| !is_key(lift.over(base))));
    }
    assert_eq!(Lift::from_key(KEY_FIELD), None);
}

#[test]
fn sample_equals_compose_at_every_pixel_and_no_key_survives() {
    for w in [240u32, 320] {
        let mut all = backdrops(w);
        all.push(Backdrop::flat(Rgb565::new(1, 2, 2)));
        for (i, backdrop) in all.iter().enumerate() {
            let comp = Compositor { backdrop, art: None, resolve: Resolve::Keys };
            let before = ui(w);
            let mut after = before.clone();
            comp.compose_565(&mut after, w, 0, H);
            for (n, (&was, &now)) in before.iter().zip(&after).enumerate() {
                let (x, y) = (n as u32 % w, n as u32 / w);
                assert_eq!(comp.sample565(x, y, was), now, "{w} backdrop {i} at {x},{y} key {was:#06x}");
                assert!(!is_key(now));
                if !is_key(was) {
                    assert_eq!(was, now);
                }
            }
            let mut band = before.clone();
            comp.compose_565(&mut band, w, 37, 61);
            let rows = (37 * w) as usize..(61 * w) as usize;
            assert_eq!(band[rows.clone()], after[rows.clone()]);
            assert_eq!(band[..rows.start], before[..rows.start]);
            assert_eq!(band[rows.end..], before[rows.end..]);
        }
    }
}

#[test]
fn a_666_strip_at_565_precision_equals_the_565_compose_for_ui_pixels() {
    let w = 320;
    let before = ui(w);
    let mut all = backdrops(w);
    all.push(Backdrop::flat(Rgb565::new(3, 6, 4)));
    for backdrop in &all {
        let comp = Compositor { backdrop, art: None, resolve: Resolve::Keys };
        let mut fb = before.clone();
        comp.compose_565(&mut fb, w, 0, H);
        let mut out = vec![0u8; before.len() * 3];
        assert_eq!(comp.compose_rows666(&before, w, 0, H, &mut out), out.len());
        let flat = matches!(backdrop.ground(), Ground::Flat(_));
        for ((&was, &now), p) in before.iter().zip(&fb).zip(out.chunks_exact(3)) {
            if flat || !is_key(was) {
                let packed = (u16::from(p[0] >> 3) << 11) | (u16::from(p[1] >> 2) << 5) | u16::from(p[2] >> 3);
                assert_eq!(packed, now);
            }
        }
        let mut part = vec![0u8; (13 * w * 3) as usize];
        assert_eq!(comp.compose_rows666(&before, w, 100, 13, &mut part), part.len());
        assert_eq!(part, out[(100 * w * 3) as usize..(113 * w * 3) as usize]);
        assert_eq!(comp.compose_rows666(&before, w, 236, 13, &mut part), 0);
    }
}

#[test]
fn lifts_raise_the_field_in_order_on_both_depths() {
    let backdrop = Backdrop::house(320, H);
    let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
    let sum = |key: u16| {
        let mut out = vec![0u8; 320 * 8 * 3];
        assert_eq!(comp.compose_rows666(&vec![key; 320 * 8], 320, 0, 8, &mut out), out.len());
        let g: u32 = out.iter().skip(1).step_by(3).map(|&c| u32::from(c)).sum();
        let g565: u32 = (0..8u32).flat_map(|y| (0..320u32).map(move |x| (x, y))).map(|(x, y)| u32::from((comp.sample565(x, y, key) >> 5) & 0x3F)).sum();
        (g, g565)
    };
    let (field, panel, dialog, selected) = (sum(KEY_FIELD), sum(KEY_LIFT_PANEL), sum(KEY_LIFT_DIALOG), sum(KEY_LIFT_SELECTED));
    assert!(field.0 < panel.0 && panel.0 < dialog.0 && dialog.0 < selected.0);
    assert!(field.1 < panel.1 && panel.1 < dialog.1 && dialog.1 < selected.1);
}

#[test]
fn with_art_the_compositor_keeps_ui_and_lifts_on_top() {
    let w = 320;
    let px = covers()[0].clone();
    let backdrop = Backdrop::cover(&art(&px), 1, w, H);
    let placement = ArtPlacement { x: 12, y: 12, w: SIDE as u32, h: SIDE as u32, keep: KeepProfile::Full, frame: TileFrame::SQUARE };
    let layer = ArtLayer::new(placement, &art(&px)).unwrap();
    let comp = Compositor { backdrop: &backdrop, art: Some(layer), resolve: Resolve::Keys };

    let mut keys = vec![KEY_FIELD; (w * H) as usize];
    keys[(20 * w + 20) as usize] = 0x1234;
    let mut got = keys.clone();
    comp.compose_565(&mut got, w, 0, H);
    assert_eq!(got[(20 * w + 20) as usize], 0x1234);
    assert_eq!(got[(100 * w + 100) as usize], comp.sample565(100, 100, KEY_FIELD));
    let mut b = vec![0u8; keys.len() * 3];
    assert_eq!(comp.compose_rows666(&keys, w, 0, H, &mut b), b.len());

    // A lift inside the art rect is the lifted ground on both paths.
    keys[(40 * w + 40) as usize] = KEY_LIFT_SELECTED;
    let mut got = keys.clone();
    comp.compose_565(&mut got, w, 0, H);
    assert_eq!(got[(40 * w + 40) as usize], comp.sample565(40, 40, KEY_LIFT_SELECTED));
    let bare = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
    let mut ground = vec![0u8; b.len()];
    assert_eq!(bare.compose_rows666(&keys, w, 0, H, &mut ground), ground.len());
    assert_eq!(comp.compose_rows666(&keys, w, 0, H, &mut b), b.len());
    let at = (40 * w + 40) as usize * 3;
    assert_eq!(b[at..at + 3], ground[at..at + 3]);
}

#[test]
fn the_accent_reads_on_the_field_for_every_hue_and_cover() {
    let cap = f64::from(FIELD_L_MAX) / 65535.0;
    let check = |accent: Rgb8, what: &str| {
        assert!(lum(accent) >= 0.3325, "{what}: {accent:?} L {}", lum(accent));
        assert!((lum(accent) + 0.05) / (cap + 0.05) >= 4.5, "{what}");
    };
    for hue in 0..360u32 {
        let ramp = |offset: u32| {
            let k = (hue + offset) % 360;
            let v = k.min(240u32.saturating_sub(k)).min(60);
            (255 - v * 255 / 60) as u8
        };
        let colour = [ramp(120), ramp(0), ramp(240)];
        for value in [255u32, 90] {
            let c = colour.map(|c| (u32::from(c) * value / 255) as u8);
            let px = image(|_, _| c);
            check(Backdrop::cover(&art(&px), 1, 320, H).accent(), "sweep");
        }
    }
    for (i, px) in covers().iter().enumerate() {
        let accent = Backdrop::cover(&art(px), 1, 320, H).accent();
        std::println!("cover {i} accent {accent:?} L {:.3}", lum(accent));
        check(accent, "cover");
        assert_ne!(accent, HOUSE_ACCENT);
    }
    check(HOUSE_ACCENT, "house");
    let red = image(|_, _| [255, 0, 0]);
    assert_eq!(Backdrop::cover(&art(&red), 1, 320, H).accent(), [255, 112, 112]);
}

#[test]
fn grey_black_and_white_covers_get_the_house_accent() {
    for c in [[0, 0, 0], [255, 255, 255], [128, 128, 128], [200, 190, 195], [18, 0, 0]] {
        let px = image(|_, _| c);
        assert_eq!(Backdrop::cover(&art(&px), 1, 320, H).accent(), HOUSE_ACCENT, "{c:?}");
    }
}

#[test]
fn the_accent_comes_from_the_saturated_third_of_the_image() {
    // 65% grey, 35% blue: the grey does not dilute the hue.
    let px = image(|x, _| if x < 0.65 { [90, 90, 90] } else { [20, 40, 200] });
    let [r, g, b] = Backdrop::cover(&art(&px), 1, 320, H).accent();
    assert!(b == 255 && r < g && g < 200, "{r} {g} {b}");
}

#[test]
fn the_house_field_is_dim_capped_and_oriented() {
    for w in [240u32, 320] {
        let field = ArtField::house(w, H);
        let at = |x: u32, y: u32| {
            let mut got = [0; 3];
            field.for_row(y, x, x + 1, |_, q| got = q);
            got
        };
        let cap = f64::from(FIELD_L_MAX_HOUSE) / 65535.0;
        let mut brightest = 0.0f64;
        for y in 0..H {
            field.for_row(y, 0, w, |_, q| brightest = brightest.max(lum(q.map(|c| (c / 8) as u8))));
        }
        assert!(brightest <= cap * 1.001 && brightest > cap * 0.8, "{brightest}");
        let (tl, tr, br) = (at(0, 0), at(w - 1, 0), at(w - 1, H - 1));
        assert!(tl[2] > tl[0] && tr[0] < tl[0], "{tl:?} {tr:?}");
        assert!(br[0] > br[2], "{br:?}");
    }
}

#[test]
fn the_backdrop_key_follows_the_ground_and_the_image() {
    let px = covers();
    let house = Backdrop::house(320, H);
    assert_eq!(house.key(), Backdrop::house(320, H).key());
    assert_ne!(house.key(), Backdrop::house(240, H).key());
    assert_ne!(house.key(), Backdrop::cover(&art(&px[0]), 1, 320, H).key());
    assert_ne!(Backdrop::cover(&art(&px[0]), 1, 320, H).key(), Backdrop::cover(&art(&px[0]), 2, 320, H).key());
    assert_ne!(Backdrop::flat(Rgb565::new(1, 2, 2)).key(), Backdrop::flat(Rgb565::new(1, 2, 3)).key());
    assert_eq!(house.accent(), HOUSE_ACCENT);
}

/// Cover (banded and smooth scrim, full panel) and Split (square and framed
/// tile), each with its image.
fn art_scenes(w: u32) -> Vec<(&'static str, ArtPlacement, Vec<u8>)> {
    let sized = |pw: u32, ph: u32| (0..pw * ph).flat_map(|i| [(i % pw) as u8, (i / pw) as u8, (i % 251) as u8]).collect::<Vec<u8>>();
    let place = |x, y, pw, ph, keep| ArtPlacement { x, y, w: pw, h: ph, keep, frame: TileFrame::SQUARE };
    let paused = place(0, 0, w, H, KeepProfile::Full).with_scrim(118..H, 930, [6, 6, 8]).dimmed().with_head_scrim(24..36, 780);
    let smooth = place(0, 0, w, H, KeepProfile::Full).with_scrim(118..H, 930, [6, 6, 8]);
    let tile = place(14, 14, 164, 164, KeepProfile::Full);
    let mut magenta = sized(164, 164);
    magenta.chunks_exact_mut(3).skip(500).take(2000).for_each(|p| p.copy_from_slice(&[255, 0, 255]));
    vec![("paused cover", paused, sized(w, H)), ("smooth cover", smooth, sized(w, H)), ("square split", tile, magenta), ("framed split", tile.framed(TileFrame::SPLIT), sized(164, 164))]
}

fn sized_art(px: &[u8], p: ArtPlacement) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb888(px), w: p.w as u16, h: p.h as u16, generation: 1 }
}

fn pack(p: &[u8]) -> u16 {
    (u16::from(p[0] >> 3) << 11) | (u16::from(p[1] >> 2) << 5) | u16::from(p[2] >> 3)
}

/// Whether (`x`, `y`) is a pixel the frame mixes: neither plain art nor ground.
fn mixed(p: ArtPlacement, x: u32, y: u32) -> bool {
    if p.frame == TileFrame::SQUARE || x < p.x || y < p.y || x >= p.x + p.w || y >= p.y + p.h {
        return false;
    }
    let (lx, ly) = ((x - p.x) as i32, (y - p.y) as i32);
    let outer = crate::render::paint::Shape::new(embedded_graphics::prelude::Size::new(p.w, p.h), p.frame.radius_16);
    let covered = outer.coverage(lx, ly, None);
    covered != 0 && (covered != 16 || outer.coverage(lx, ly, Some(&outer.inset(16))) != 0)
}

#[test]
fn with_art_the_sampler_equals_compose_on_both_paths() {
    for w in [240u32, 320] {
        let backdrops = [Backdrop::cover(&art(&covers()[0]), 1, w, H), Backdrop::flat(Rgb565::new(3, 6, 4))];
        for backdrop in &backdrops {
            for (name, placement, px) in art_scenes(w) {
                let layer = ArtLayer::new(placement, &sized_art(&px, placement)).unwrap();
                let comp = Compositor { backdrop, art: Some(layer), resolve: Resolve::Keys };
                // Mostly art keys, with lifts and UI pixels sprinkled in.
                let before: Vec<u16> = ui(w).iter().enumerate().map(|(i, &v)| if i % 7 < 5 { KEY_FIELD } else { v }).collect();
                for before in [vec![KEY_FIELD; before.len()], before] {
                    let mut after = before.clone();
                    comp.compose_565(&mut after, w, 0, H);
                    let mut out = vec![0u8; before.len() * 3];
                    assert_eq!(comp.compose_rows666(&before, w, 0, H, &mut out), out.len());
                    for (n, ((&was, &now), p)) in before.iter().zip(&after).zip(out.chunks_exact(3)).enumerate() {
                        let (x, y) = (n as u32 % w, n as u32 / w);
                        assert_eq!(comp.sample565(x, y, was), now, "{name} {w} at {x},{y} key {was:#06x}");
                        assert!(!is_key(now), "{name} {w} at {x},{y}");
                        // 666 is the same picture, one 565 step of dither off
                        // at most; a framed pixel is the very same value.
                        let q = pack(p);
                        if was == KEY_FIELD && mixed(placement, x, y) {
                            assert_eq!(q, now, "{name} {w} framed at {x},{y}");
                        }
                        let step = |s: u16, m: u16| i32::from((q >> s) & m) - i32::from((now >> s) & m);
                        // Blue's low bit moves when a value is unkeyed.
                        assert!(step(11, 31).abs() <= 1 && step(5, 63).abs() <= 1 && step(0, 31).abs() <= 2, "{name} {w} at {x},{y}: {q:#06x} {now:#06x}");
                    }
                    // A partial repaint is the same rows of a full one.
                    let mut band = before.clone();
                    comp.compose_565(&mut band, w, 13, 19);
                    let rows = (13 * w) as usize..(19 * w) as usize;
                    assert_eq!(band[rows.clone()], after[rows.clone()], "{name}");
                    let mut part = vec![0u8; rows.len() * 3];
                    assert_eq!(comp.compose_rows666(&before, w, 13, 6, &mut part), part.len());
                    assert_eq!(part, out[rows.start * 3..rows.end * 3], "{name}");
                }
            }
        }
    }
}

#[test]
fn the_framed_tile_rounds_its_corners_and_draws_its_ring() {
    let w = 320;
    let backdrop = Backdrop::house(w, H);
    let white = vec![0x40u8; 164 * 164 * 3];
    let square = ArtPlacement { x: 14, y: 14, w: 164, h: 164, keep: KeepProfile::Full, frame: TileFrame::SQUARE };
    let compose = |placement| {
        let layer = ArtLayer::new(placement, &sized_art(&white, placement)).unwrap();
        let mut fb = vec![KEY_FIELD; (w * H) as usize];
        Compositor { backdrop: &backdrop, art: Some(layer), resolve: Resolve::Keys }.compose_565(&mut fb, w, 0, H);
        fb
    };
    let (plain, framed) = (compose(square), compose(square.framed(TileFrame::SPLIT)));
    let ground = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
    let green = |v: u16| (v >> 5) & 0x3F;
    for (x, y) in [(14, 14), (177, 14), (14, 177), (177, 177)] {
        assert_eq!(framed[(y * w + x) as usize], ground.sample565(x, y, KEY_FIELD), "corner {x},{y}");
    }
    for x in 30..160 {
        assert!(green(framed[(14 * w + x) as usize]) > green(plain[(14 * w + x) as usize]), "ring at {x}");
        assert_eq!(framed[(15 * w + x) as usize], plain[(15 * w + x) as usize], "inside the ring at {x}");
    }
    assert_eq!(framed[(100 * w + 100) as usize], plain[(100 * w + 100) as usize]);
}

/// Covers of one fully saturated colour: the most any channel can reach under
/// the brightness cap.
fn extreme_backdrops(w: u32) -> Vec<Backdrop> {
    let mut all = backdrops(w);
    for c in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0, 255, 255], [255, 0, 255], [255, 255, 0], [255, 255, 255]] {
        all.push(Backdrop::cover(&art(&image(|_, _| c)), 1, w, H));
    }
    all
}

#[test]
fn no_field_value_needs_clamping() {
    for w in [240u32, 320] {
        for backdrop in extreme_backdrops(w) {
            let Ground::Field(field) = backdrop.ground() else { unreachable!() };
            for (x, y) in (0..H).flat_map(|y| (0..w).map(move |x| (x, y))) {
                for key in KEYS {
                    let [r, g, b] = keyed(field.at(x, y), key);
                    // With the largest dither threshold, still short of the
                    // top code: no clamp, and no key can be produced.
                    assert!((r + 63) >> 6 < 31 && (g + 31) >> 5 < 63 && (b + 63) >> 6 < 31, "{x},{y} {key:#06x}: {r} {g} {b}");
                }
            }
        }
    }
}

#[test]
fn the_row_kernels_write_what_the_per_pixel_sampler_says() {
    for w in [240u32, 320] {
        for backdrop in extreme_backdrops(w).into_iter().chain([Backdrop::flat(Rgb565::new(3, 6, 4))]) {
            let ground = backdrop.ground_ref();
            for y in 0..H {
                // Runs that start and end at every phase of cell and dither.
                let (x0, x1) = (y % 19, w - y % 23);
                let bare: Vec<u16> = (0..w).map(|x| ground.sample565(x, y, KEY_FIELD)).collect();
                let outside = |x: u32| x < x0 || x >= x1;
                let mut row = vec![0x1234; w as usize];
                ground.fill_row565(y, x0, x1, &mut row);
                for x in 0..w {
                    assert_eq!(row[x as usize], if outside(x) { 0x1234 } else { bare[x as usize] }, "fill {x},{y}");
                }
                for lift in Lift::ALL {
                    // Bare ground, broken up by other colours.
                    let before: Vec<u16> = (0..w).map(|x| if (x + y) % 5 == 0 { (x * 131 + y) as u16 & !0x0800 } else { bare[x as usize] }).collect();
                    let mut row = before.clone();
                    ground.lift_row565(y, x0, x1, lift, &mut row);
                    for x in 0..w {
                        let was = before[x as usize];
                        let want = match () {
                            () if outside(x) => was,
                            () if matches!(backdrop.ground(), Ground::Field(_)) && was == bare[x as usize] => ground.sample565(x, y, lift.key()),
                            () => lift.over(was),
                        };
                        assert_eq!(row[x as usize], want, "{lift:?} {x},{y}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_666_kernel_quantises_the_field_to_six_bits() {
    for w in [240u32, 320] {
        for backdrop in extreme_backdrops(w) {
            let Ground::Field(field) = backdrop.ground() else { unreachable!() };
            let before = ui(w);
            let mut out = vec![0u8; before.len() * 3];
            let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
            assert_eq!(comp.compose_rows666(&before, w, 0, H, &mut out), out.len());
            for (n, (&key, p)) in before.iter().zip(out.chunks_exact(3)).enumerate() {
                if !is_key(key) {
                    continue;
                }
                let (x, y) = (n as u32 % w, n as u32 / w);
                let t = dither_row(y)[x as usize % DITHER_SIDE];
                let want = keyed(field.at(x, y), key).map(|c| (quantise11(c, 6, t) << 2) as u8);
                assert_eq!(p, want.as_slice(), "{x},{y} {key:#06x}");
            }
        }
    }
}

/// A spline ground with random nodes (the aurora's, without the generator).
fn spline_backdrop(w: u32, seed: u32) -> Backdrop {
    use crate::render::paint_key::PaintKey;
    use crate::render::spline_field::SplineField;
    let mut f = SplineField::blank(w, H, PaintKey::of(3), HOUSE_ACCENT);
    let (cols, rows) = f.grid();
    let mut s = seed;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    };
    // Bright enough to use the top of the range, never above the aurora's cap.
    for k in 0..rows {
        f.set_node_row(k, (0..cols).map(|_| core::array::from_fn(|_| (next() % 40000) as u16)));
    }
    Backdrop::spline(f)
}

#[test]
fn spline_666_kernels_equal_the_per_pixel_oracle_and_the_frozen_reference() {
    for w in [240u32, 320] {
        let backdrop = spline_backdrop(w, 0xC0FFEE ^ w);
        let Ground::Spline(field) = backdrop.ground() else { unreachable!() };
        let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
        // All bare (the saver's case), then every key mixed in.
        for mixed in [false, true] {
            let before: Vec<u16> = (0..(w * H) as usize).map(|i| if mixed { KEYS[(i / 7 + i / w as usize) % 5] } else { KEY_FIELD }).collect();
            let mut out = vec![0u8; before.len() * 3];
            assert_eq!(comp.compose_rows666(&before, w, 0, H, &mut out), out.len());
            let mut want = vec![0u8; out.len()];
            comp.compose_rows666_reference(&before, w, 0, H, &mut want);
            assert!(out == want, "{w} mixed {mixed}: live differs from the frozen reference");
            for (n, (&key, p)) in before.iter().zip(out.chunks_exact(3)).enumerate() {
                let (x, y) = (n as u32 % w, n as u32 / w);
                let t = u32::from(dither_row(y)[x as usize % DITHER_SIDE] >> 3) << 13;
                let acc = field.acc_at(x, y);
                let v = if key == KEY_FIELD { acc } else { keyed(acc.map(|c| c >> 13), key).map(|c| c << 13) };
                let exp = v.map(|c| (((c + t) >> 16) & 0xFC) as u8);
                assert_eq!(p, exp.as_slice(), "{w} {x},{y} {key:#06x}");
            }
        }
    }
}

#[test]
fn spline_565_kernels_write_what_the_per_pixel_sampler_says() {
    for w in [240u32, 320] {
        let backdrop = spline_backdrop(w, 0xBEEF ^ w);
        let ground = backdrop.ground_ref();
        for y in 0..H {
            let (x0, x1) = (y % 19, w - y % 23);
            let mut row = vec![0x1234; w as usize];
            ground.fill_row565(y, x0, x1, &mut row);
            let mut keys = vec![KEY_FIELD; w as usize];
            ground.resolve565(y, x0, x1, &mut keys);
            for x in 0..w {
                let inside = x >= x0 && x < x1;
                assert_eq!(row[x as usize], if inside { ground.sample565(x, y, KEY_FIELD) } else { 0x1234 }, "fill {x},{y}");
                assert_eq!(keys[x as usize], if inside { ground.sample565(x, y, KEY_FIELD) } else { KEY_FIELD }, "resolve {x},{y}");
            }
        }
    }
}
