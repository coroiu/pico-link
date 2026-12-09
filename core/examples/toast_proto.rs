//! THROWAWAY PROTOTYPE (bead pico-link-chfv, branch bd-pico-link-chfv-proto,
//! never merged): draws the volume-toast strip of
//! `.planning/design/2026-12-10-volume-toast.md` over the top 24 rows of an
//! existing field scene render, using the real fonts and theme colours.
//! `cargo run -p pico-link-core --example toast_proto -- <out dir>`

#[path = "../tests/support/field_scenes.rs"]
#[allow(dead_code)]
mod field_scenes;

use std::path::PathBuf;

use image::RgbImage;
use pico_link_core::render::text::{face, Anchor, BlendTarget, Ink, Role};
use pico_link_core::render::theme::ink;
use embedded_graphics::geometry::Point;

struct Img<'a>(&'a mut RgbImage);

impl BlendTarget for Img<'_> {
    fn blend(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: u8) {
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else { return };
        if x >= self.0.width() || y >= self.0.height() {
            return;
        }
        mix(self.0, x, y, rgb, f32::from(alpha) / 255.0);
    }
}

fn mix(img: &mut RgbImage, x: u32, y: u32, rgb: [u8; 3], a: f32) {
    let p = img.get_pixel_mut(x, y);
    for i in 0..3 {
        p.0[i] = (f32::from(p.0[i]) * (1.0 - a) + f32::from(rgb[i]) * a).round() as u8;
    }
}

#[derive(Clone, Copy)]
enum State {
    Vol(u8),
    Zero,
    MutedHost,
    MutedPhones,
}

/// Signed distance to a rounded rect (negative inside).
fn sdf(px: f32, py: f32, x0: f32, y0: f32, w: f32, h: f32, r: f32) -> f32 {
    let (cx, cy) = (x0 + w / 2.0, y0 + h / 2.0);
    let (qx, qy) = ((px - cx).abs() - (w / 2.0 - r), (py - cy).abs() - (h / 2.0 - r));
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// `over_art`: the ground under the strip is picture, not field.
fn toast(img: &mut RgbImage, state: State, over_art: bool, short: bool, ground: &[[u8; 3]]) {
    let w = img.width();
    // Clear the strip to the field ground (navigator) or keep the art.
    if !over_art {
        for y in 0..24u32 {
            for x in 0..w {
                img.put_pixel(x, y, image::Rgb(ground[y as usize]));
            }
        }
    }
    let pw: u32 = if w >= 320 { 180 } else { 140 };
    let px0 = (w - pw) / 2;
    let dark: [u8; 3] = [8, 8, 16];
    for y in 0..24u32 {
        for x in 0..w {
            let d = sdf(x as f32 + 0.5, y as f32 + 0.5, px0 as f32, 2.0, pw as f32, 20.0, 10.0);
            let fill = (0.5 - d).clamp(0.0, 1.0);
            if fill <= 0.0 {
                continue;
            }
            if over_art {
                // The lifted ground: dark field, not lifted art.
                mix(img, x, y, dark, fill);
            }
            mix(img, x, y, ink::INK, fill * 0.11);
            mix(img, x, y, ink::INK, fill * (d + 1.5).clamp(0.0, 1.0) * 0.35);
        }
    }
    let mut t = Img(img);
    let (left, baseline) = (px0 as i32, 17);
    let primary = |c| Ink { rgb: c, alpha: ink::PRIMARY };
    match state {
        State::Vol(v) => {
            face(Role::Micro).draw(&mut t, "VOL", Point::new(left + 10, baseline), Anchor::LeftBaseline, Ink { rgb: ink::INK, alpha: ink::HINT });
            let num_right = left + 10 + 22 + 5 + 24;
            face(Role::MetaStrong).draw(&mut t, &v.to_string(), Point::new(num_right, baseline), Anchor::RightBaseline, Ink { rgb: ink::INK, alpha: ink::VOLUME });
            let track_w = if w >= 320 { 100 } else { 60 };
            let tx = num_right + 9;
            let fillw = if v == 0 { 0 } else { (u32::from(v) * track_w / 100).max(2) };
            for x in 0..track_w {
                for y in 11..14 {
                    let (a, rgb) = if x < fillw { (1.0, ink::INK) } else { (f32::from(ink::TRACK) / 255.0, ink::INK) };
                    mix(t.0, (tx as u32) + x, y + 0, rgb, a);
                }
            }
        }
        s => {
            let text = match (s, short) {
                (_, true) if !matches!(s, State::Zero) => "MUTED",
                (State::MutedHost, _) => "MUTED ON THE COMPUTER",
                (State::MutedPhones, _) => "MUTED ON THE HEADPHONES",
                _ => "VOLUME AT 0",
            };
            let face = face(Role::Micro);
            let width = face.width(text);
            eprintln!("  {text:?} is {width}px in a {}px pill ({} usable)", pw, pw - 20);
            face.draw(&mut t, text, Point::new(w as i32 / 2, baseline), Anchor::CenterBaseline, primary(ink::WARN));
        }
    }
}

fn zoom(img: &RgbImage) -> RgbImage {
    image::imageops::resize(img, img.width() * 2, img.height() * 2, image::imageops::FilterType::Nearest)
}

fn main() {
    let out: PathBuf = PathBuf::from(std::env::args().nth(1).expect("out dir"));
    std::fs::create_dir_all(&out).unwrap();
    let screens = [("album", "a_cover", true), ("settings", "a_settings", false), ("headphones", "a_devices", false), ("homemenu", "a_menu", false)];
    let states: [(&str, State, bool); 8] = [
        ("v62", State::Vol(62), false),
        ("v100", State::Vol(100), false),
        ("v5", State::Vol(5), false),
        ("v0", State::Zero, false),
        ("mutedcomputer", State::MutedHost, false),
        ("mutedheadphones", State::MutedPhones, false),
        ("mutedcomputer-short", State::MutedHost, true),
        ("mutedheadphones-short", State::MutedPhones, true),
    ];
    for (w, h) in [(320u32, 240u32), (240, 240)] {
        for (sname, scene, art) in screens {
            let base = field_scenes::render(scene, w, h, false);
            // Field ground per row: the left-most column, free of status text.
            let ground: Vec<[u8; 3]> = (0..24).map(|y| base.get_pixel(1, y).0).collect();
            for (stname, state, short) in states {
                eprintln!("{sname}-{w}-{stname}");
                let mut img = base.clone();
                toast(&mut img, state, art, short, &ground);
                img.save(out.join(format!("{sname}-{w}-{stname}-1x.png"))).unwrap();
                zoom(&img).save(out.join(format!("{sname}-{w}-{stname}-2x.png"))).unwrap();
                if sname == "album" && stname == "v62" {
                    let mut pair = RgbImage::new(w * 2 + 8, h);
                    for p in pair.pixels_mut() {
                        p.0 = [60, 60, 60];
                    }
                    image::imageops::replace(&mut pair, &base, 0, 0);
                    image::imageops::replace(&mut pair, &img, i64::from(w) + 8, 0);
                    pair.save(out.join(format!("album-{w}-before-during-1x.png"))).unwrap();
                    zoom(&pair).save(out.join(format!("album-{w}-before-during-2x.png"))).unwrap();
                }
            }
        }
    }
}
