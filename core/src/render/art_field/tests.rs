extern crate std;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use embedded_graphics::pixelcolor::{Rgb565, RgbColor};

use super::*;
use crate::render::art_layer::{ArtLayer, ArtPlacement, ART_KEY};
use crate::render::idle_art::SplitGeometry;

const H: u32 = 240;

/// A synthetic `side`x`side` RGB888 cover.
fn cover(side: usize, paint: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
    (0..side * side).flat_map(|i| paint(i % side, i / side)).collect()
}

/// White, black, saturated and striped: the covers that stress the cap.
fn covers(side: usize) -> Vec<(String, Vec<u8>)> {
    let solid = [
        ("white", [255, 255, 255]),
        ("black", [0, 0, 0]),
        ("red", [255, 0, 0]),
        ("green", [0, 255, 0]),
        ("blue", [0, 0, 255]),
        ("yellow", [255, 255, 0]),
        ("cyan", [0, 255, 255]),
        ("magenta", [255, 0, 255]),
    ];
    let mut all: Vec<(String, Vec<u8>)> = solid.into_iter().map(|(n, c)| (n.into(), cover(side, |_, _| c))).collect();
    let bw = |on: bool| if on { [255; 3] } else { [0; 3] };
    all.push(("v-stripes".into(), cover(side, |x, _| bw(x / 8 % 2 == 0))));
    all.push(("h-stripes".into(), cover(side, |_, y| bw(y / 3 % 2 == 0))));
    all.push(("wide-stripes".into(), cover(side, |x, _| if x / (side / 3) == 1 { [255, 255, 0] } else { [0, 0, 255] })));
    all.push(("half-white".into(), cover(side, |_, y| bw(y < side / 2))));
    all
}

fn art888(px: &[u8], side: u32) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb888(px), w: side as u16, h: side as u16, generation: 1 }
}

/// WCAG relative luminance of channels on a 0.0..=1.0 scale.
fn luminance_f(c: [f64; 3]) -> f64 {
    let lin = |c: f64| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn lum565(c: Rgb565) -> f64 {
    luminance_f([f64::from(c.r()) / 31.0, f64::from(c.g()) / 63.0, f64::from(c.b()) / 31.0])
}

fn contrast(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Every pixel of both panel outputs with nothing but field on them: the most
/// luminous one, as the panel shows it.
fn brightest_shown(field: &ArtField, side: u32, px: &[u8], w: u32) -> (f64, f64) {
    // A tile placed below the panel: every pixel on it is field.
    let layer = ArtLayer::new(
        ArtPlacement { x: 0, y: H, w: side, h: side, keep: crate::render::art_layer::KeepProfile::Full, frame: crate::render::art_layer::TileFrame::SQUARE },
        &art888(px, side),
    )
    .unwrap();
    let backdrop = crate::render::backdrop::Backdrop::field(field.clone());
    let comp = crate::render::backdrop::Compositor { backdrop: &backdrop, art: Some(layer) };
    let ui = vec![ART_KEY; (w * H) as usize];
    let mut out = vec![0u8; ui.len() * 3];
    assert_eq!(comp.compose_rows666(&ui, w, 0, H, &mut out), out.len());
    let max666 = out.chunks_exact(3).map(|p| luminance_f([0, 1, 2].map(|c| f64::from(p[c] >> 2) / 63.0))).fold(0.0, f64::max);

    let mut fb = ui.clone();
    comp.compose_565(&mut fb, w, 0, H);
    assert!(!fb.contains(&ART_KEY));
    let max565 = fb
        .iter()
        .map(|&p| luminance_f([f64::from(p >> 11) / 31.0, f64::from((p >> 5) & 63) / 63.0, f64::from(p & 31) / 31.0]))
        .fold(0.0, f64::max);
    (max666, max565)
}

#[test]
fn text_stays_readable_over_the_field_of_any_cover() {
    let (ts, tp) = (lum565(palette::TEXT_SECONDARY), lum565(palette::TEXT_PRIMARY));
    let cap = f64::from(FIELD_L_MAX) / 65535.0;
    let (mut worst666, mut worst565) = (0.0f64, 0.0f64);
    for w in [240u32, 320] {
        for side in [136u32, 160, 164] {
            for (name, px) in covers(side as usize) {
                let field = ArtField::build(&art888(&px, side), 1, w, H);
                for &node in &field.nodes {
                    let l = luminance_f(node.map(|c| f64::from(c) / 256.0 / 255.0));
                    assert!(l <= cap * 1.001, "{w} {side} {name}: node at L {l}");
                }
                let (l666, l565) = brightest_shown(&field, side, &px, w);
                (worst666, worst565) = (worst666.max(l666), worst565.max(l565));
                for l in [l666, l565] {
                    assert!(contrast(ts, l) >= 4.5, "{w} {side} {name}: secondary text {:.2}:1 on L {l}", contrast(ts, l));
                    assert!(contrast(tp, l) >= 10.0, "{w} {side} {name}: primary text on L {l}");
                }
            }
        }
    }
    std::println!(
        "brightest field pixel: 666 L {worst666:.4} (TS {:.2}:1), 565 L {worst565:.4} (TS {:.2}:1)",
        contrast(ts, worst666),
        contrast(ts, worst565)
    );
}

#[test]
fn the_cap_scales_bright_covers_to_the_limit_and_leaves_dark_ones_alone() {
    let cap = f64::from(FIELD_L_MAX) / 65535.0;
    let white = cover(160, |_, _| [255; 3]);
    let field = ArtField::build(&art888(&white, 160), 1, 320, H);
    let l = luminance_f(field.nodes[0].map(|c| f64::from(c) / 256.0 / 255.0));
    assert!(l > cap * 0.97 && l <= cap * 1.001, "{l}");

    let dim = cover(160, |_, _| [20, 30, 40]);
    let field = ArtField::build(&art888(&dim, 160), 1, 320, H);
    assert!(field.nodes.iter().all(|&n| n == [20 << 8, 30 << 8, 40 << 8]));

    let black = cover(160, |_, _| [0; 3]);
    let field = ArtField::build(&art888(&black, 160), 1, 320, H);
    assert!(field.nodes.iter().all(|&n| n == [0; 3]));
}

#[test]
fn the_unlit_colour_is_visible_on_its_field_and_quieter_than_text() {
    for (name, px) in covers(160) {
        let field = ArtField::build(&art888(&px, 160), 1, 320, H);
        let (mut sum, mut n) = (0.0, 0.0);
        for y in 0..H {
            field.for_row(y, 0, 320, |_, q| {
                sum += luminance_f(q.map(|c| f64::from(c) / 8.0 / 255.0));
                n += 1.0;
            });
        }
        let (unlit, mean) = (lum565(field.unlit()), sum / n);
        // A pure blue field is the weakest case: its mix toward the text
        // colour gains little luminance (it differs mostly in hue).
        assert!(contrast(unlit, mean) >= 1.15, "{name}: {:.2}", contrast(unlit, mean));
        assert!(unlit < lum565(palette::TEXT_SECONDARY) / 2.0, "{name}");
        assert_ne!(field.unlit(), palette::DIVIDER, "{name}");
    }
}

#[test]
fn the_field_covers_the_panel_with_the_image_the_right_way_round() {
    // Red on the left, blue on the right, a green strip along the top.
    let px = cover(160, |x, y| match (x < 80, y < 16) {
        (_, true) => [0, 255, 0],
        (true, false) => [255, 0, 0],
        (false, false) => [0, 0, 255],
    });
    for w in [240u32, 320] {
        let field = ArtField::build(&art888(&px, 160), 1, w, H);
        let at = |x: u32, y: u32| {
            let mut got = [0; 3];
            field.for_row(y, x, x + 1, |_, q| got = q);
            got
        };
        let (left, right) = (at(0, 120), at(w - 1, 120));
        assert!(left[0] > 4 * left[2] && right[2] > 4 * right[0], "{w}: {left:?} {right:?}");
        // The square covers a 320 panel by cropping 40 rows top and bottom,
        // so the top strip all but leaves it; on 240 it stays.
        assert_eq!(at(0, 0)[1] > at(0, 0)[0], w == 240, "{w}: {:?}", at(0, 0));
    }
}

#[test]
fn any_span_of_a_row_equals_the_same_columns_of_the_whole_row() {
    let px = cover(148, |x, y| [(x * 7) as u8, (y * 3) as u8, (x + y) as u8]);
    for w in [240u32, 320] {
        let field = ArtField::build(&art888(&px, 148), 1, w, H);
        for y in [0, 15, 16, 111, 239] {
            let mut whole = Vec::new();
            field.for_row(y, 0, w, |_, q| whole.push(q));
            assert_eq!(whole.len(), w as usize);
            for (x0, x1) in [(0, 1), (7, 46), (15, 17), (194, w), (w - 1, w), (50, 50)] {
                let mut part = Vec::new();
                field.for_row(y, x0, x1, |x, q| part.push((x, q)));
                let want: Vec<_> = (x0..x1).map(|x| (x, whole[x as usize])).collect();
                assert_eq!(part, want, "{w}: row {y} {x0}..{x1}");
            }
            assert!(whole.iter().all(|q| q.iter().all(|&c| c <= 255 * 8)));
        }
    }
}

#[test]
fn rgb565_and_rgb888_sources_make_nearly_the_same_field() {
    let px = cover(160, |x, y| [(x as u8) & 0xF8, (y as u8) & 0xFC, 128]);
    let px565: Vec<u16> =
        px.chunks_exact(3).map(|p| (u16::from(p[0] >> 3) << 11) | (u16::from(p[1] >> 2) << 5) | u16::from(p[2] >> 3)).collect();
    let a = ArtField::build(&art888(&px, 160), 1, 320, H);
    let b = ArtField::build(&IdleArt { pixels: ArtPixels::Rgb565(&px565), w: 160, h: 160, generation: 1 }, 1, 320, H);
    for (x, y) in a.nodes.iter().zip(&b.nodes) {
        assert!((0..3).all(|c| x[c].abs_diff(y[c]) <= 4 << 8), "{x:?} {y:?}");
    }
}

#[test]
fn the_key_follows_the_image_the_track_and_the_panel() {
    let px = cover(160, |_, _| [9; 3]);
    let art = art888(&px, 160);
    let key = ArtField::key_of(&art, 1, 320, H);
    assert_eq!(ArtField::build(&art, 1, 320, H).key(), key);
    assert_ne!(ArtField::key_of(&IdleArt { generation: 2, ..art }, 1, 320, H), key);
    assert_ne!(ArtField::key_of(&art, 2, 320, H), key);
    assert_ne!(ArtField::key_of(&art, 1, 240, H), key);
}

#[test]
fn every_split_tile_size_builds_a_field() {
    for (w, bar) in [(240u32, false), (240, true), (320, false), (320, true)] {
        let side = SplitGeometry::of(w, bar).tile.size.width;
        let px = cover(side as usize, |x, _| [x as u8; 3]);
        let field = ArtField::build(&art888(&px, side), 1, w, H);
        assert_eq!((field.cols, field.rows), (w as usize / 16 + 1, 16));
    }
}
