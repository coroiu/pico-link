// Small test coordinates as floats.
#![allow(clippy::cast_precision_loss)]

extern crate std;

use alloc::vec;
use alloc::vec::Vec;

use embedded_graphics::pixelcolor::Rgb565;

use super::*;
use crate::render::art_field::{FIELD_L_MAX, FIELD_L_MAX_HOUSE};
use crate::render::art_layer::{ArtPixels, ArtPlacement, KeepProfile};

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
            let comp = Compositor { backdrop, art: None };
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
        let comp = Compositor { backdrop, art: None };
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
    let comp = Compositor { backdrop: &backdrop, art: None };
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
fn with_art_the_compositor_matches_the_art_layer_and_keeps_ui_on_top() {
    let w = 320;
    let px = covers()[0].clone();
    let backdrop = Backdrop::cover(&art(&px), 1, w, H);
    let Ground::Field(field) = backdrop.ground() else { panic!("a field") };
    let placement = ArtPlacement { x: 12, y: 12, w: SIDE as u32, h: SIDE as u32, keep: KeepProfile::Full };
    let layer = ArtLayer::new(placement, &art(&px)).unwrap();
    let comp = Compositor { backdrop: &backdrop, art: Some(layer) };

    let mut keys = vec![KEY_FIELD; (w * H) as usize];
    keys[(20 * w + 20) as usize] = 0x1234;
    let old = layer.with_backdrop(Some(field));
    let (mut a, mut b) = (vec![0u8; keys.len() * 3], vec![0u8; keys.len() * 3]);
    assert_eq!(old.compose_rows666(&keys, w, 0, H, &mut a), a.len());
    assert_eq!(comp.compose_rows666(&keys, w, 0, H, &mut b), b.len());
    assert_eq!(a, b);

    let mut want = vec![KEY_FIELD; keys.len()];
    old.compose_565(&mut want, w, 0, H);
    want[(20 * w + 20) as usize] = 0x1234;
    let mut got = keys.clone();
    comp.compose_565(&mut got, w, 0, H);
    assert_eq!(got, want);

    // A lift inside the art rect is the lifted ground on both paths.
    keys[(40 * w + 40) as usize] = KEY_LIFT_SELECTED;
    let mut got = keys.clone();
    comp.compose_565(&mut got, w, 0, H);
    assert_eq!(got[(40 * w + 40) as usize], comp.sample565(40, 40, KEY_LIFT_SELECTED));
    let bare = Compositor { backdrop: &backdrop, art: None };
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
