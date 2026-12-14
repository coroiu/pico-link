use alloc::vec::Vec;

use embedded_graphics::draw_target::{DrawTarget, DrawTargetExt};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::{Point, RgbColor, Size};
use embedded_graphics::primitives::Rectangle;
use embedded_graphics::Pixel;

use super::Canvas;
use crate::render::backdrop::{Backdrop, Compositor, Resolve, KEY_FIELD};
use crate::render::framebuffer::FrameBuffer565;
use crate::render::theme;

fn rect(x: i32, y: i32, w: u32, h: u32) -> Rectangle {
    Rectangle::new(Point::new(x, y), Size::new(w, h))
}

/// Distinct colours, so a misaligned `fill_contiguous` shows.
fn ramp(n: u32) -> impl Iterator<Item = Rgb565> {
    (0..n).map(|i| Rgb565::new((i % 31) as u8 + 1, (i % 63) as u8, 7))
}

fn draw_all<D: DrawTarget<Color = Rgb565>>(target: &mut D, area: Rectangle) -> Result<(), D::Error> {
    target.fill_solid(&area, Rgb565::RED)?;
    target.fill_contiguous(&area, ramp(area.size.width * area.size.height))?;
    target.draw_iter([Pixel(area.top_left, Rgb565::GREEN), Pixel(Point::new(5, 5), Rgb565::BLUE)])
}

#[test]
fn with_clip_draws_exactly_what_an_embedded_graphics_clip_draws() {
    let clip = rect(4, 4, 8, 8);
    for area in [rect(5, 5, 4, 4), rect(0, 0, 10, 10), rect(-3, 9, 30, 5), rect(14, 14, 4, 4)] {
        let (mut want, mut got) = (FrameBuffer565::new(16, 16), FrameBuffer565::new(16, 16));
        let Ok(()) = draw_all(&mut want.clipped(&clip), area);
        Canvas::flat(&mut got, |c| c.with_clip(clip, |c| draw_all(c, area))).unwrap();
        assert_eq!(got.as_raw_u16(), want.as_raw_u16(), "{area:?}");
    }
}

#[test]
fn nested_clips_intersect_and_are_restored() {
    let mut fb = FrameBuffer565::new(16, 16);
    Canvas::flat(&mut fb, |c| {
        c.with_clip(rect(0, 0, 8, 8), |c| {
            c.with_clip(rect(4, 4, 8, 8), |c| c.fill_solid(&rect(0, 0, 16, 16), Rgb565::RED).unwrap());
            assert_eq!(embedded_graphics::prelude::Dimensions::bounding_box(c), rect(0, 0, 8, 8));
        });
        assert_eq!(embedded_graphics::prelude::Dimensions::bounding_box(c), rect(0, 0, 16, 16));
    });
    let lit: Vec<usize> = (0..256).filter(|&i| fb.as_raw_u16()[i] != 0).collect();
    assert_eq!(lit.len(), 16);
    assert!(lit.iter().all(|i| (4..8).contains(&(i % 16)) && (4..8).contains(&(i / 16))));
}

#[test]
fn clear_writes_the_ground_inside_the_clip() {
    let mut fb = FrameBuffer565::new(16, 16);
    Canvas::flat(&mut fb, |c| c.clear(rect(2, 2, 1, 1)));
    assert_eq!(fb.pixel(Point::new(2, 2)), theme::BACKGROUND);
    assert_eq!(fb.pixel(Point::new(3, 2)), Rgb565::BLACK);

    let backdrop = Backdrop::house(16, 16);
    let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
    Canvas::new(&mut fb, &comp).with_clip(rect(0, 0, 4, 4), |c| c.clear(rect(0, 0, 16, 16)));
    assert_eq!(fb.as_raw_u16().iter().filter(|&&v| v == KEY_FIELD).count(), 16);
}

#[test]
fn text_over_art_blends_as_it_would_over_the_composed_art() {
    use crate::render::art_layer::{ArtLayer, ArtPixels, ArtPlacement, KeepProfile, TileFrame};
    use crate::render::idle_view::IdleArt;
    use crate::render::text::BlendTarget;

    let px: Vec<u16> = (0..64 * 64u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 7) as u16).collect();
    let placement = ArtPlacement { x: 0, y: 0, w: 64, h: 64, keep: KeepProfile::Full, frame: TileFrame::SQUARE }.with_scrim(20..64, 930, [6, 6, 8]);
    let layer = ArtLayer::new(placement, &IdleArt { pixels: ArtPixels::Rgb565(&px), w: 64, h: 64, generation: 1 }).unwrap();
    for backdrop in [Backdrop::house(64, 64), Backdrop::flat(theme::BACKGROUND)] {
        let comp = Compositor { backdrop: &backdrop, art: Some(layer), resolve: Resolve::Keys };
        let blend = |c: &mut Canvas<'_>| {
            for y in 0..64 {
                for x in 0..64 {
                    c.blend(x, y, [0xF4, 0xF1, 0xEA], ((x + y) * 2) as u8);
                }
            }
        };
        let mut keyed = FrameBuffer565::new(64, 64);
        let mut canvas = Canvas::new(&mut keyed, &comp);
        canvas.clear(rect(0, 0, 64, 64));
        assert!(canvas.fb.as_raw_u16().iter().all(|&v| v == KEY_FIELD), "clear keys the art");
        blend(&mut canvas);
        comp.compose_565(keyed.as_raw_u16_mut(), 64, 0, 64);

        let mut composed = FrameBuffer565::new(64, 64);
        composed.as_raw_u16_mut().fill(KEY_FIELD);
        comp.compose_565(composed.as_raw_u16_mut(), 64, 0, 64);
        blend(&mut Canvas::new(&mut composed, &comp));
        assert_eq!(keyed.as_raw_u16(), composed.as_raw_u16());
    }
}
