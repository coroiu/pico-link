use alloc::vec::Vec;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::Paint;
use crate::render::art_layer::ArtPixels;
use crate::render::backdrop::{is_key, Backdrop, Compositor, Lift, KEY_FIELD, THUMB_SIDE};
use crate::render::canvas::Canvas;
use crate::render::damage::Damage;
use crate::render::framebuffer::FrameBuffer565;
use crate::render::idle_view::IdleArt;
use crate::render::text::{face, Anchor, Icon, Ink, Role};

const W: u32 = 96;
const H: u32 = 64;

fn rect(x: i32, y: i32, w: u32, h: u32) -> Rectangle {
    Rectangle::new(Point::new(x, y), Size::new(w, h))
}

fn whole() -> Rectangle {
    rect(0, 0, W, H)
}

const INK: Ink = Ink { rgb: [0xF4, 0xF1, 0xEA], alpha: 153 };

fn image() -> Vec<u16> {
    // Includes a key value, which must not survive as one.
    (0..20 * 20).map(|i| if i == 21 { KEY_FIELD } else { (i * 131) as u16 }).collect()
}

fn lifts(c: &mut Canvas<'_>) {
    c.fill_rrect(rect(4, 4, 60, 40), 152, Paint::Lift(Lift::Selected));
    c.fill_rrect(rect(68, 4, 24, 24), 40, Paint::Lift(Lift::Alert));
}

/// Everything anti-aliased that goes over the ground and the lifts.
fn ink(c: &mut Canvas<'_>) {
    face(Role::Body).draw(c, "Now playing", Point::new(8, 20), Anchor::LeftBaseline, INK);
    face(Role::Meta).draw(c, "edge", Point::new(90, 62), Anchor::RightBaseline, INK);
    c.stroke_rrect(rect(4, 4, 60, 40), 152, 16, Ink { rgb: INK.rgb, alpha: 23 });
    c.fill_rrect(rect(10, 28, 50, 5), 24, Paint::Ink(Ink { rgb: INK.rgb, alpha: 40 }));
    c.icon(Icon::Play, Point::new(70, 40), Anchor::LeftBaseline, INK);
    c.image565(rect(40, 36, 20, 20), &image(), 80);
}

fn backdrops() -> [Backdrop; 2] {
    [Backdrop::house(W, H), Backdrop::flat(crate::render::theme::palette::BACKGROUND)]
}

/// One frame over `bands`: clear, paint, then the 565 compose.
fn frame(fb: &mut FrameBuffer565, backdrop: &Backdrop, bands: &Damage) {
    let comp = Compositor { backdrop, art: None };
    let c = &mut Canvas::banded(fb, &comp, bands);
    for &band in bands.rects() {
        c.clear(band);
    }
    lifts(c);
    ink(c);
    for band in bands.rects() {
        let top = band.top_left.y as u32;
        comp.compose_565(fb.as_raw_u16_mut(), W, top, top + band.size.height);
    }
}

#[test]
fn ink_over_keys_equals_ink_over_the_composed_ground() {
    for backdrop in backdrops() {
        let comp = Compositor { backdrop: &backdrop, art: None };
        let scene = |compose_first: bool| {
            let mut fb = FrameBuffer565::new(W, H);
            {
                let c = &mut Canvas::new(&mut fb, &comp);
                c.clear(whole());
                lifts(c);
            }
            if compose_first {
                comp.compose_565(fb.as_raw_u16_mut(), W, 0, H);
            }
            ink(&mut Canvas::new(&mut fb, &comp));
            comp.compose_565(fb.as_raw_u16_mut(), W, 0, H);
            fb.as_raw_u16().to_vec()
        };
        let over_keys = scene(false);
        assert_eq!(over_keys, scene(true));
        assert!(!over_keys.iter().any(|&v| is_key(v)), "a key survived the compose");
    }
}

#[test]
fn a_banded_repaint_equals_a_full_one_and_leaves_the_rest_alone() {
    for backdrop in backdrops() {
        let mut full = FrameBuffer565::new(W, H);
        frame(&mut full, &backdrop, &Damage::from(whole()));
        for (top, rows) in [(0, 9), (17, 6), (30, 20), (55, 9)] {
            // Repainting rows of a finished frame must reproduce it: painting
            // outside the band would blend twice and show.
            let mut part = FrameBuffer565::new(W, H);
            part.as_raw_u16_mut().copy_from_slice(full.as_raw_u16());
            frame(&mut part, &backdrop, &Damage::from(rect(0, top, W, rows)));
            assert_eq!(part.as_raw_u16(), full.as_raw_u16(), "band at {top}");
        }
    }
}

#[test]
fn nothing_outside_the_clip_is_touched() {
    let backdrop = Backdrop::house(W, H);
    let comp = Compositor { backdrop: &backdrop, art: None };
    let mut fb = FrameBuffer565::new(W, H);
    let band = rect(0, 24, W, 8);
    Canvas::new(&mut fb, &comp).with_clip(band, |c| {
        lifts(c);
        ink(c);
    });
    for (i, &v) in fb.as_raw_u16().iter().enumerate() {
        assert!(v == 0 || band.contains(Point::new((i % W as usize) as i32, (i / W as usize) as i32)), "pixel {i}");
    }
}

#[test]
fn a_lift_keys_bare_field_rounds_its_corners_and_never_stacks() {
    let backdrop = Backdrop::house(W, H);
    let comp = Compositor { backdrop: &backdrop, art: None };
    let mut fb = FrameBuffer565::new(W, H);
    let c = &mut Canvas::new(&mut fb, &comp);
    c.clear(whole());
    c.fill_rrect(rect(8, 8, 32, 32), 128, Paint::Lift(Lift::Panel));
    c.fill_rrect(rect(16, 16, 8, 8), 0, Paint::Lift(Lift::Selected));
    let at = |x: u32, y: u32| fb.as_raw_u16()[(y * W + x) as usize];
    assert_eq!(at(24, 8), Lift::Panel.key(), "straight edge");
    assert_eq!(at(8, 24), Lift::Panel.key());
    assert_eq!(at(8, 8), KEY_FIELD, "outside the rounded corner");
    let aa = at(10, 10);
    assert!(!is_key(aa), "a partly covered pixel is concrete: {aa:#06x}");
    let stacked = at(18, 18);
    assert!(!is_key(stacked), "a second lift is a concrete blend");
    assert_eq!(stacked, Lift::Selected.over(comp.sample565(18, 18, Lift::Panel.key())));
}

#[test]
fn a_flat_ground_never_leaves_a_key() {
    let backdrop = &backdrops()[1];
    let comp = Compositor { backdrop, art: None };
    let mut fb = FrameBuffer565::new(W, H);
    let c = &mut Canvas::new(&mut fb, &comp);
    c.clear(whole());
    lifts(c);
    ink(c);
    assert!(!fb.as_raw_u16().iter().any(|&v| is_key(v)));
}

#[test]
fn corners_are_symmetric_and_a_stroke_leaves_its_inside() {
    let white = Ink { rgb: [255; 3], alpha: 255 };
    let mut fb = FrameBuffer565::new(W, H);
    Canvas::flat(&mut fb, |c| {
        c.fill_rrect(rect(0, 0, 20, 12), 72, Paint::Ink(white));
        c.stroke_rrect(rect(30, 0, 20, 12), 72, 16, white);
    });
    let at = |x: u32, y: u32| fb.as_raw_u16()[(y * W + x) as usize];
    for y in 0..12 {
        for x in 0..20 {
            assert_eq!(at(x, y), at(19 - x, y), "{x},{y}");
            assert_eq!(at(x, y), at(x, 11 - y), "{x},{y}");
            assert_eq!(at(30 + x, y), at(49 - x, y), "stroke {x},{y}");
        }
    }
    assert_eq!(at(10, 6), 0xFFFF);
    assert_eq!(at(0, 0), 0);
    assert_eq!(at(40, 0), 0xFFFF, "stroke edge");
    assert_eq!(at(30, 6), 0xFFFF);
    assert_eq!(at(31, 6), 0, "stroke is one pixel wide");
    assert_eq!(at(40, 6), 0);
}

#[test]
fn the_backdrops_thumbnail_can_be_drawn_on_the_same_canvas() {
    let px = alloc::vec![0x07E0u16; 80 * 80];
    let art = IdleArt { pixels: ArtPixels::Rgb565(&px), w: 80, h: 80, generation: 1 };
    let backdrop = Backdrop::cover(&art, 1, W, THUMB_SIDE).with_thumbnail(&art);
    let comp = Compositor { backdrop: &backdrop, art: None };
    let mut fb = FrameBuffer565::new(W, THUMB_SIDE);
    let c = &mut Canvas::new(&mut fb, &comp);
    let thumbnail = c.thumbnail().expect("built with one");
    c.image565(rect(2, 0, THUMB_SIDE, THUMB_SIDE), thumbnail, 0);
    assert_eq!(fb.as_raw_u16()[2], 0x07E0);
    assert_eq!(fb.as_raw_u16()[1], 0);
}
