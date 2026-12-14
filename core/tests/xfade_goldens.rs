//! Goldens of the art cross-fade kernel (bead `pico-link-u4vc.4`): push-with-fade
//! and scale at steps 0, 8, 16, 24, 32 of 32, on the 320x240 18-bit panel
//! (Rgb888 art, `compose_rows666`) and the 240x240 565 panel (Rgb565 art,
//! `compose_row565`). One FNV-1a hash of the raw output bytes per frame is
//! committed in `goldens/xfade.txt`, and a contact sheet per (panel, variant)
//! in `xfade-screenshots/` (frames left to right, top to bottom, 2x). Regenerate
//! with `UPDATE_FIXTURES=1 cargo test -p pico-link-core --test xfade_goldens`
//! and inspect the PNGs ZOOMED before committing.
//!
//! Also the X1 proof: the last frame's bytes equal the normal Cover frame
//! through the normal art path, and the first frame the old image's.

#[path = "support/covers.rs"]
#[allow(dead_code)]
mod covers;

use std::path::Path;

use covers::Cover;
use pico_link_core::render::art_layer::{ArtLayer, ArtPixels, ArtPlacement, ART_KEY};
use pico_link_core::render::art_xfade::{compose_row565, compose_rows666, transition_step, DstRect, Variant, XfadeFrame, XfadeLayer, STEPS};
use pico_link_core::render::idle_view::{IdleArt, IdleLayout, IdleViewContent, LevelMeter};

const KS: [u32; 5] = [0, 8, 16, 24, 32];
const ZOOM: u32 = 2;
const GAP: u32 = 6;
const GROUND: [u8; 3] = [6, 6, 8];
const VARIANTS: [(Variant, &str); 2] = [(Variant::Push, "push"), (Variant::Scale, "scale")];

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn to565(rgb: &[u8]) -> Vec<u16> {
    rgb.chunks_exact(3).map(|p| (u16::from(p[0] >> 3) << 11) | (u16::from(p[1] >> 2) << 5) | u16::from(p[2] >> 3)).collect()
}

/// The Cover placement exactly as the view derives it.
fn cover_placement(w: u32, h: u32) -> ArtPlacement {
    let view = IdleViewContent {
        layout: IdleLayout::Cover,
        track_id: 0,
        title: String::new(),
        artist: None,
        playing: true,
        muted: false,
        progress: None,
        art666: true,
        meter: LevelMeter::Off,
        bar: None,
        codec: None,
        toast: None,
        mic_live: false,
    };
    let blank = vec![0u8; (w * h * 3) as usize];
    let art = IdleArt { pixels: ArtPixels::Rgb888(&blank), w: w as u16, h: h as u16, generation: 0 };
    view.art_layer(w, h, Some(&art)).expect("cover layer").placement()
}

fn px_565(v: u16) -> [u8; 3] {
    let (r, g, b) = (u32::from(v >> 11), u32::from((v >> 5) & 0x3F), u32::from(v & 0x1F));
    [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8]
}

struct Panel {
    w: u32,
    h: u32,
    is666: bool,
    name: &'static str,
}

const PANELS: [Panel; 2] = [Panel { w: 320, h: 240, is666: true, name: "320x240-666" }, Panel { w: 240, h: 240, is666: false, name: "240x240-565" }];

/// One frame as raw output bytes (666: 3 per pixel; 565: native-endian u16 as 2 bytes) and RGB8 for the PNG.
fn render(panel: &Panel, p: ArtPlacement, old: ArtPixels<'_>, new: ArtPixels<'_>, variant: Variant, k: u32) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (panel.w, panel.h);
    let clip = DstRect { x: 0, y: p.top() as i32, w, h: p.rows() };
    let s = transition_step(variant, k, STEPS, clip);
    let layer = |px, d: (DstRect, u16)| XfadeLayer::new(px, w, h, d.0, d.1).expect("layer");
    let f = XfadeFrame { placement: p, ground: GROUND, layers: [Some(layer(old, s.old)), Some(layer(new, s.new))], panel_w: w };
    if panel.is666 {
        let mut out = vec![0u8; (w * h * 3) as usize];
        assert_eq!(compose_rows666(&f, 0, h, &mut out), out.len());
        let rgb = out.iter().map(|&v| v | (v >> 6)).collect();
        (out, rgb)
    } else {
        let (mut raw, mut rgb) = (Vec::new(), Vec::new());
        for y in 0..h {
            let mut row = vec![0u16; w as usize];
            assert_eq!(compose_row565(&f, y, &mut row), w as usize);
            for v in row {
                raw.extend(v.to_le_bytes());
                rgb.extend(px_565(v));
            }
        }
        (raw, rgb)
    }
}

fn sheet(frames: &[Vec<u8>], w: u32, h: u32) -> image::RgbImage {
    let (cols, rows) = (3u32, 2u32);
    let (cw, ch) = (w * ZOOM, h * ZOOM);
    let mut img = image::RgbImage::from_pixel(cols * cw + (cols + 1) * GAP, rows * ch + (rows + 1) * GAP, image::Rgb([90, 90, 90]));
    for (i, rgb) in frames.iter().enumerate() {
        let (ox, oy) = (GAP + (i as u32 % cols) * (cw + GAP), GAP + (i as u32 / cols) * (ch + GAP));
        for y in 0..h {
            for x in 0..w {
                let at = 3 * (y * w + x) as usize;
                for dy in 0..ZOOM {
                    for dx in 0..ZOOM {
                        img.put_pixel(ox + x * ZOOM + dx, oy + y * ZOOM + dy, image::Rgb([rgb[at], rgb[at + 1], rgb[at + 2]]));
                    }
                }
            }
        }
    }
    img
}

/// (panel, variant) -> frames' (raw, rgb), old art Dusk, new art Kiln.
fn frames(panel: &Panel, variant: Variant) -> Vec<(Vec<u8>, Vec<u8>)> {
    let p = cover_placement(panel.w, panel.h);
    let (old8, new8) = (covers::panel(Cover::Dusk, panel.w, panel.h), covers::panel(Cover::Kiln, panel.w, panel.h));
    let (old5, new5) = (to565(&old8), to565(&new8));
    let (old, new) = if panel.is666 { (ArtPixels::Rgb888(&old8), ArtPixels::Rgb888(&new8)) } else { (ArtPixels::Rgb565(&old5), ArtPixels::Rgb565(&new5)) };
    KS.iter().map(|&k| render(panel, p, old, new, variant, k)).collect()
}

#[test]
fn committed_xfade_goldens_match_a_fresh_render() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let update = std::env::var_os("UPDATE_FIXTURES").is_some();
    let shots = root.join("..").join("xfade-screenshots");
    let mut lines = Vec::new();
    let mut pngs = Vec::new();
    for panel in &PANELS {
        for (variant, vname) in VARIANTS {
            let fr = frames(panel, variant);
            for (&k, (raw, _)) in KS.iter().zip(&fr) {
                lines.push(format!("{} {vname} k{k:02} {:016x}", panel.name, fnv1a(raw)));
            }
            let rgbs: Vec<Vec<u8>> = fr.into_iter().map(|(_, rgb)| rgb).collect();
            let mut png = Vec::new();
            sheet(&rgbs, panel.w, panel.h).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            pngs.push((format!("{}-{vname}.png", panel.name), png));
        }
    }
    let text = lines.join("\n") + "\n";
    let hashes = root.join("tests/goldens/xfade.txt");
    if update {
        std::fs::create_dir_all(&shots).unwrap();
        std::fs::write(&hashes, &text).unwrap();
        for (name, png) in &pngs {
            std::fs::write(shots.join(name), png).unwrap();
        }
        return;
    }
    assert_eq!(std::fs::read_to_string(&hashes).ok().as_deref(), Some(text.as_str()), "xfade hashes differ; see the module doc to regenerate");
    for (name, png) in &pngs {
        assert!(std::fs::read(shots.join(name)).ok().as_deref() == Some(png.as_slice()), "{name} differs; see the module doc to regenerate");
    }
}

/// X1 on the 18-bit panel, through the public normal path: the last frame of
/// both variants is byte-equal to the normal Cover frame of the new art, the
/// first to the old art's.
#[test]
fn end_frames_are_the_normal_cover_frames() {
    let panel = &PANELS[0];
    let p = cover_placement(panel.w, panel.h);
    let (old8, new8) = (covers::panel(Cover::Dusk, panel.w, panel.h), covers::panel(Cover::Kiln, panel.w, panel.h));
    let normal = |px: &[u8]| {
        let art = IdleArt { pixels: ArtPixels::Rgb888(px), w: panel.w as u16, h: panel.h as u16, generation: 0 };
        let layer = ArtLayer::new(p, &art).expect("layer");
        let fb = vec![ART_KEY; (panel.w * panel.h) as usize];
        let mut out = vec![0u8; (panel.w * panel.h * 3) as usize];
        assert_eq!(layer.compose_rows666(&fb, panel.w, 0, panel.h, &mut out), out.len());
        out
    };
    let (want_old, want_new) = (normal(&old8), normal(&new8));
    assert_ne!(fnv1a(&want_old), fnv1a(&want_new));
    for (variant, vname) in VARIANTS {
        let fr = frames(panel, variant);
        assert_eq!(fnv1a(&fr[0].0), fnv1a(&want_old), "{vname}: first frame is the old Cover frame");
        assert_eq!(fnv1a(&fr[4].0), fnv1a(&want_new), "{vname}: last frame is the normal Cover frame");
        assert!(fr[4].0 == want_new && fr[0].0 == want_old);
        // Mid frames are neither.
        assert!(fr[1..4].iter().all(|(raw, _)| *raw != want_old && *raw != want_new));
    }
}
