use alloc::vec::Vec;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::{blend_over, paint_pixel, widen, Filled, Paint, Shape, Stroked, FULL};
use crate::render::art_layer::ArtPixels;
use crate::render::backdrop::{is_key, unkey, Backdrop, Compositor, Lift, Resolve, KEY_FIELD, THUMB_SIDE};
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
    [Backdrop::house(W, H), Backdrop::flat(crate::render::theme::BACKGROUND)]
}

/// One frame over `bands`: clear, paint, then the 565 compose.
fn frame(fb: &mut FrameBuffer565, backdrop: &Backdrop, bands: &Damage) {
    let comp = Compositor { backdrop, art: None, resolve: Resolve::Keys };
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
        let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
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
    let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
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
    let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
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
    let comp = Compositor { backdrop, art: None, resolve: Resolve::Keys };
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
    let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
    let mut fb = FrameBuffer565::new(W, THUMB_SIDE);
    let c = &mut Canvas::new(&mut fb, &comp);
    let thumbnail = c.thumbnail().expect("built with one");
    c.image565(rect(2, 0, THUMB_SIDE, THUMB_SIDE), thumbnail, 0);
    assert_eq!(fb.as_raw_u16()[2], 0x07E0);
    assert_eq!(fb.as_raw_u16()[1], 0);
}

// The oracle: coverage sampled per pixel over the whole rect, as the painters
// did before corner tables and straight sides (bead pico-link-isko.24).

#[test]
fn tabulated_coverage_equals_sampling_every_pixel() {
    // Every radius to past the table's limit, over sizes 1..=64 on each axis.
    let sizes = (1..=64u32).flat_map(|n| [(n, n), (n, 65 - n)]);
    for (w, h) in sizes {
        let size = Size::new(w, h);
        for radius in 0..=17 * 16u16 {
            let outer = Shape::new(size, radius);
            let filled = Filled::new(size, radius);
            // Radii the size clamps to the same shape need no second pass.
            if radius > 0 && Shape::new(size, radius - 1).r == outer.r {
                break;
            }
            let widths: &[u16] = if radius % 32 == 0 { &WIDTHS } else { &[16] };
            let strokes: Vec<_> = widths.iter().map(|&width| (width, Stroked::new(size, radius, width))).collect();
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    assert_eq!(filled.at(x, y), outer.coverage(x, y, None), "fill {w}x{h} r{radius} at {x},{y}");
                    for (width, stroke) in &strokes {
                        let want = outer.coverage(x, y, Some(&outer.inset(i32::from(*width))));
                        assert_eq!(stroke.at(x, y), want, "stroke {w}x{h} r{radius} w{width} at {x},{y}");
                        let skipped = stroke.hollow(y).is_some_and(|(from, to)| x >= from && x < to);
                        assert!(!skipped || want == 0, "skipped {w}x{h} r{radius} w{width} at {x},{y}");
                    }
                }
            }
        }
    }
}

/// 1 to 3 px in 1/16 steps, plus none, thicker than a table and thicker than
/// the shape.
const WIDTHS: [u16; 38] = {
    let mut all = [0; 38];
    let mut i = 0;
    while i < 33 {
        all[i] = 16 + i as u16;
        i += 1;
    }
    all[33] = 0;
    all[34] = 1;
    all[35] = 160;
    all[36] = 272;
    all[37] = 1024;
    all
};

#[derive(Clone, Copy, Debug)]
enum Kind {
    Fill(Paint),
    Stroke(u16),
    Image,
}

fn oracle(c: &mut Canvas<'_>, r: Rectangle, radius: u16, kind: Kind, px: &[u16]) {
    let outer = Shape::new(r.size, radius);
    c.for_pixels(r, |_| None, |comp, slot, at, local| {
        let (x, y) = (at.x as u32, at.y as u32);
        match kind {
            Kind::Fill(paint) => paint_pixel(comp, slot, x, y, paint, outer.coverage(local.x, local.y, None)),
            Kind::Stroke(width) => {
                let coverage = outer.coverage(local.x, local.y, Some(&outer.inset(i32::from(width))));
                paint_pixel(comp, slot, x, y, Paint::Ink(INK), coverage);
            }
            Kind::Image => {
                let source = unkey(px[(local.y * r.size.width as i32 + local.x) as usize]);
                let coverage = outer.coverage(local.x, local.y, None);
                if coverage == FULL {
                    *slot = source;
                } else if coverage != 0 {
                    blend_over(comp, slot, x, y, widen(source), (coverage * 255 / FULL) as u8);
                }
            }
        }
    });
}

#[test]
fn painted_shapes_equal_the_per_pixel_ones_wherever_clipped() {
    let mut bands = Damage::from(rect(0, 3, W, 5));
    bands.push(rect(7, 30, 50, 9));
    bands.push(rect(60, 52, W, 20));
    let clips = [Damage::from(whole()), bands, Damage::from(rect(11, 9, 3, 41))];
    let places = [(4, 4, 60, 40), (-7, -5, 33, 29), (70, 40, 48, 48), (1, 2, 5, 3), (20, 10, 1, 1), (-20, 20, 140, 36), (200, 0, 20, 20)];
    let mut kinds = alloc::vec![Kind::Image, Kind::Fill(Paint::Ink(INK)), Kind::Fill(Paint::Lift(Lift::Panel))];
    kinds.extend([8, 16, 18, 24, 40, 48].map(Kind::Stroke));
    for backdrop in backdrops() {
        let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
        for clip in &clips {
            for (x, y, w, h) in places {
                let r = rect(x, y, w, h);
                let px: Vec<u16> = (0..w * h).map(|i| (i * 131) as u16).collect();
                for radius in [0, 16, 24, 40, 96, 128, 152, 160, 192, 256, 288, 640] {
                    for &kind in &kinds {
                        let paint = |new: bool| {
                            let mut fb = FrameBuffer565::new(W, H);
                            Canvas::new(&mut fb, &comp).clear(whole());
                            let c = &mut Canvas::banded(&mut fb, &comp, clip);
                            match kind {
                                _ if !new => oracle(c, r, radius, kind, &px),
                                Kind::Fill(p) => c.fill_rrect(r, radius, p),
                                Kind::Stroke(width) => c.stroke_rrect(r, radius, width, INK),
                                Kind::Image => c.image565(r, &px, radius),
                            }
                            fb.as_raw_u16().to_vec()
                        };
                        assert_eq!(paint(true), paint(false), "{kind:?} at {x},{y} {w}x{h} r{radius}");
                    }
                }
            }
        }
    }
}

/// Everything the in-place path treats differently: lifts over the bare
/// ground, over each other, over ink, hanging off the panel, and odd sizes.
fn awkward(c: &mut Canvas<'_>) {
    lifts(c);
    ink(c);
    c.fill_rrect(rect(20, 10, 50, 30), 96, Paint::Lift(Lift::Dialog));
    c.fill_rrect(rect(-7, 30, 31, 41), 200, Paint::Lift(Lift::Panel));
    c.fill_rrect(rect(77, -3, 40, 9), 72, Paint::Lift(Lift::Alert));
    for (i, side) in (1..8).enumerate() {
        c.fill_rrect(rect(2 + 11 * i as i32, 50, side, side), 255, Paint::Lift(Lift::Selected));
    }
    c.fill_rrect(rect(0, 58, W, 6), 0, Paint::Lift(Lift::Panel));
    face(Role::Body).draw(c, "over lifts", Point::new(2, 62), Anchor::LeftBaseline, INK);
}

#[test]
fn painting_in_place_equals_keys_then_compose() {
    for backdrop in backdrops() {
        for band in [whole(), rect(0, 7, W, 29), rect(0, 33, W, 31)] {
            let render = |resolve: Resolve| {
                let mut fb = FrameBuffer565::new(W, H);
                let comp = Compositor { backdrop: &backdrop, art: None, resolve };
                {
                    let c = &mut Canvas::banded(&mut fb, &comp, &Damage::from(band));
                    c.clear(band);
                    awkward(c);
                }
                if resolve == Resolve::Keys {
                    let top = band.top_left.y as u32;
                    comp.compose_565(fb.as_raw_u16_mut(), W, top, top + band.size.height);
                }
                fb.as_raw_u16().to_vec()
            };
            let in_place = render(Resolve::InPlace);
            assert!(!in_place.iter().any(|&v| is_key(v)), "a key in an in-place frame");
            let keyed = render(Resolve::Keys);
            let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::InPlace };
            let mut excepted = 0;
            for (i, (&a, &b)) in in_place.iter().zip(&keyed).enumerate() {
                let (x, y) = (i as u32 % W, i as u32 / W);
                if a != b {
                    // The exception below: a faint corner of an earlier lift
                    // rounded back to the ground, then lifted again.
                    assert!(Lift::ALL.iter().any(|l| a == comp.ground565(x, y, l.key())), "band {band:?} at {x},{y}: {a:#06x} {b:#06x}");
                    excepted += 1;
                }
            }
            assert!(excepted <= 8, "band {band:?}: {excepted} pixels differ");
        }
    }
}

/// The one place the two paths can differ: a painted pixel that happens to
/// hold exactly the ground's value (a faint blend that rounded back to it) is
/// still bare ground to a later lift in place, and takes the lift at the
/// field's precision, which is visually the same. No screen does this
/// (`in_place_frames_equal_composed_keyed_frames`).
#[test]
fn in_place_a_pixel_equal_to_the_ground_counts_as_bare() {
    let backdrop = Backdrop::house(W, H);
    let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::InPlace };
    let mut fb = FrameBuffer565::new(W, H);
    let c = &mut Canvas::new(&mut fb, &comp);
    c.clear(whole());
    // Too faint to move any channel.
    c.fill_rrect(rect(8, 8, 16, 16), 0, Paint::Ink(Ink { rgb: [0, 0, 0], alpha: 1 }));
    c.fill_rrect(rect(8, 8, 16, 16), 0, Paint::Lift(Lift::Panel));
    for y in 8..24 {
        for x in 8..24 {
            assert_eq!(fb.as_raw_u16()[(y * W + x) as usize], comp.ground565(x, y, Lift::Panel.key()), "{x},{y}");
        }
    }
}

const SURFACE: Lift = Lift::Selected;

fn surface_pill() -> Rectangle {
    rect(10, 14, 70, 22)
}

fn paint_surface(c: &mut Canvas<'_>, under: bool) {
    if under {
        lifts(c);
        ink(c);
    }
    c.fill_rrect(surface_pill(), 6 * 16, Paint::Surface(SURFACE));
}

/// A surface is the ground under its lift whatever was painted beneath it:
/// ink, another lift and an image leave no trace inside it, on every ground,
/// painted in place or keyed.
#[test]
fn a_surface_hides_what_is_under_it() {
    for backdrop in backdrops() {
        for resolve in [Resolve::InPlace, Resolve::Keys] {
            let render = |under: bool| {
                let mut fb = FrameBuffer565::new(W, H);
                let comp = Compositor { backdrop: &backdrop, art: None, resolve };
                {
                    let c = &mut Canvas::new(&mut fb, &comp);
                    c.clear(whole());
                    paint_surface(c, under);
                }
                if resolve == Resolve::Keys {
                    comp.compose_565(fb.as_raw_u16_mut(), W, 0, H);
                }
                fb.as_raw_u16().to_vec()
            };
            let (clean, dirty) = (render(false), render(true));
            let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::InPlace };
            let mut checked = 0;
            for y in 14 + 6..14 + 22 - 6 {
                for x in 10 + 6..10 + 70 - 6 {
                    let i = (y * W + x) as usize;
                    assert_eq!(clean[i], dirty[i], "{resolve:?} at {x},{y}");
                    assert_eq!(clean[i], comp.ground565(x, y, SURFACE.key()), "{resolve:?} at {x},{y}: not the lifted ground");
                    checked += 1;
                }
            }
            assert!(checked > 500);
        }
    }
}

/// Keyed then composed equals painted in place, corners included.
#[test]
fn a_surface_in_place_equals_keys_then_compose() {
    for backdrop in backdrops() {
        let render = |resolve: Resolve| {
            let mut fb = FrameBuffer565::new(W, H);
            let comp = Compositor { backdrop: &backdrop, art: None, resolve };
            {
                let c = &mut Canvas::new(&mut fb, &comp);
                c.clear(whole());
                c.image565(rect(30, 20, 20, 20), &image(), 80);
                paint_surface(c, false);
            }
            if resolve == Resolve::Keys {
                comp.compose_565(fb.as_raw_u16_mut(), W, 0, H);
            }
            fb.as_raw_u16().to_vec()
        };
        let (a, b) = (render(Resolve::InPlace), render(Resolve::Keys));
        let differs = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert_eq!(differs, 0);
    }
}

/// On a field under `Keys` the interior is a lift key, which is what lets the
/// compositor resolve it to the lifted ground rather than lifted art.
#[test]
fn a_surface_on_a_field_writes_a_lift_key_under_keys() {
    let backdrop = Backdrop::house(W, H);
    let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
    let mut fb = FrameBuffer565::new(W, H);
    let c = &mut Canvas::new(&mut fb, &comp);
    c.clear(whole());
    paint_surface(c, true);
    assert_eq!(fb.as_raw_u16()[(25 * W + 40) as usize], SURFACE.key());
}

/// The toast slides in from above (T5): a pill whose top row is negative
/// paints only the rows that are on the canvas, equal on both paths, and
/// touches nothing below its own bottom edge.
#[test]
fn a_surface_with_a_negative_top_paints_only_what_is_on_the_canvas() {
    // Rows -10..8 of an 18-row pill, as the Enter1 position.
    let pill = rect(10, -10, 70, 18);
    for backdrop in backdrops() {
        let render = |resolve: Resolve| {
            let mut fb = FrameBuffer565::new(W, H);
            let comp = Compositor { backdrop: &backdrop, art: None, resolve };
            {
                let c = &mut Canvas::new(&mut fb, &comp);
                c.clear(whole());
                c.fill_rrect(pill, 6 * 16, Paint::Surface(SURFACE));
                c.stroke_rrect(pill, 6 * 16, 16, Ink { rgb: [255, 255, 255], alpha: 90 });
                c.fill_rrect(rect(30, -4, 20, 3), 24, Paint::Ink(Ink { rgb: [255, 255, 255], alpha: 255 }));
            }
            if resolve == Resolve::Keys {
                comp.compose_565(fb.as_raw_u16_mut(), W, 0, H);
            }
            fb.as_raw_u16().to_vec()
        };
        let (in_place, keyed) = (render(Resolve::InPlace), render(Resolve::Keys));
        let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::InPlace };
        let mut clean = FrameBuffer565::new(W, H);
        Canvas::new(&mut clean, &comp).clear(whole());
        let mut lit = 0;
        for y in 0..H {
            for x in 0..W {
                let i = (y * W + x) as usize;
                if y >= 8 {
                    assert_eq!(in_place[i], clean.as_raw_u16()[i], "row {y} is below the pill");
                } else if (16..74).contains(&x) && (1..7).contains(&y) {
                    assert_eq!(in_place[i], comp.ground565(x, y, SURFACE.key()), "inside at {x},{y}");
                    lit += 1;
                }
            }
        }
        assert!(lit > 200, "{lit}");
        let differs = in_place.iter().zip(&keyed).filter(|(a, b)| a != b).count();
        assert_eq!(differs, 0, "in place equals keys then compose");
    }
}

// Bead pico-link-w45u: the run-based lift and surface fill over key pixels
// against the per-pixel reference.

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }

    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo + 1) as u32) as i32
    }
}

/// Fills `fb` with a mix of bare-field keys, lift keys and concrete colours.
fn seeded(fb: &mut FrameBuffer565, rng: &mut Lcg, mode: u32) {
    let keys = [Lift::Panel.key(), Lift::Dialog.key(), Lift::Selected.key(), Lift::Alert.key()];
    for p in fb.as_raw_u16_mut() {
        *p = match (mode, rng.next() % 8) {
            (0, _) => KEY_FIELD,
            (_, 0) => keys[rng.next() as usize % 4],
            (_, 1) => unkey(rng.next() as u16),
            (1, _) => KEY_FIELD,
            (_, 2 | 3) => unkey(0x39E7),
            _ => KEY_FIELD,
        };
    }
}

fn copy(fb: &FrameBuffer565) -> FrameBuffer565 {
    let mut out = FrameBuffer565::new(fb.width(), fb.height());
    out.as_raw_u16_mut().copy_from_slice(fb.as_raw_u16());
    out
}

/// Runs each paint over the same scene with the fast path and the reference; both
/// buffers, and the 565 compose of each, must match.
fn differential() -> u32 {
    use crate::render::art_layer::{ArtLayer, ArtPlacement, KeepProfile, TileFrame};
    let (w, h) = (80u32, 60u32);
    let field = Backdrop::house(w, h);
    let flat = Backdrop::flat(crate::render::theme::BACKGROUND);
    let px5: Vec<u16> = (0..40 * 30).map(|i| (i * 977) as u16).collect();
    let mut rng = Lcg(0x5eed);
    let mut cases = 0;
    for round in 0..400 {
        let rw = rng.range(1, 200) as u32;
        let rh = rng.range(1, 200) as u32;
        let (rw, rh) = if round % 2 == 0 { (rw % 60 + 1, rh % 50 + 1) } else { (rw, rh) };
        let r = rect(rng.range(-70, 70), rng.range(-60, 60), rw, rh);
        let radius = if round % 4 == 3 { rng.range(256, 4000) } else { rng.range(0, 16 * 16) } as u16;
        let clip = rect(rng.range(0, 20), rng.range(0, 20), rng.range(5, 80) as u32, rng.range(5, 60) as u32);
        let floor = rng.range(0, 30);
        let mode = rng.next() % 3;
        for (bi, backdrop) in [&field, &flat].into_iter().enumerate() {
            for with_art in [false, true] {
                let art_px = IdleArt { pixels: ArtPixels::Rgb565(&px5), w: 40, h: 30, generation: 1 };
                let placement = ArtPlacement { x: 10, y: 8, w: 40, h: 30, keep: KeepProfile::Full, frame: TileFrame::SQUARE };
                let art = with_art.then(|| ArtLayer::new(placement, &art_px).expect("sizes match"));
                let comp = Compositor { backdrop, art, resolve: Resolve::Keys };
                for lift in Lift::ALL {
                    for paint in [Paint::Lift(lift), Paint::Surface(lift)] {
                        let mut base = FrameBuffer565::new(w, h);
                        seeded(&mut base, &mut rng, mode);
                        let (mut a, mut b) = (copy(&base), copy(&base));
                        {
                            let mut c = Canvas::new(&mut a, &comp);
                            c.release(floor);
                            c.with_clip(clip, |c| {
                                c.fill_rrect(r, radius, paint);
                            });
                        }
                        {
                            let mut c = Canvas::new(&mut b, &comp);
                            c.release(floor);
                            c.with_clip(clip, |c| c.fill_rrect_reference(r, radius, paint));
                        }
                        assert_eq!(
                            a.as_raw_u16(),
                            b.as_raw_u16(),
                            "round {round} backdrop {bi} art {with_art} {paint:?} r {r:?} radius {radius} clip {clip:?} floor {floor}"
                        );
                        let (mut ca, mut cb) = (a.as_raw_u16().to_vec(), b.as_raw_u16().to_vec());
                        comp.compose_565(&mut ca, w, 0, h);
                        comp.compose_565(&mut cb, w, 0, h);
                        assert_eq!(ca, cb);
                        cases += 1;
                    }
                }
            }
        }
    }
    cases
}

#[test]
fn run_based_key_fills_match_the_per_pixel_reference() {
    assert!(differential() > 5000);
}
