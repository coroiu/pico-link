//! [`Canvas`], what a [`super::widget::Widget`] renders into (bead
//! `pico-link-isko.5`; design `.planning/design/2026-12-08-field-impl.md`
//! sections 1 and 4.2): the framebuffer, a clip rectangle and the frame's
//! compositor.
//!
//! Every draw is clipped. [`Canvas::with_clip`] narrows the clip, and
//! [`Canvas::clear`] paints the compositor's ground.

use core::convert::Infallible;

use embedded_graphics::draw_target::DrawTarget;
use embedded_graphics::pixelcolor::raw::{RawData, RawU16};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::{Dimensions, Point, PointsIter, Size};
use embedded_graphics::primitives::Rectangle;
use embedded_graphics::Pixel;

use super::backdrop::{unkey, Backdrop, Compositor, Ground, KEY_FIELD};
use super::framebuffer::FrameBuffer565;
use super::theme::palette;

/// A clipped view of the framebuffer, plus the compositor behind it.
pub struct Canvas<'a> {
    fb: &'a mut FrameBuffer565,
    /// Always inside the framebuffer.
    clip: Rectangle,
    comp: &'a Compositor<'a>,
}

impl<'a> Canvas<'a> {
    /// A canvas over the whole of `fb`.
    #[must_use]
    pub fn new(fb: &'a mut FrameBuffer565, comp: &'a Compositor<'a>) -> Self {
        let clip = Rectangle::new(Point::zero(), Size::new(fb.width(), fb.height()));
        Self { fb, clip, comp }
    }

    /// Runs `f` on a canvas over the whole of `fb` whose ground is the flat
    /// theme background, for callers that hold no compositor.
    pub fn flat<R>(fb: &mut FrameBuffer565, f: impl FnOnce(&mut Canvas<'_>) -> R) -> R {
        let backdrop = Backdrop::flat(palette::BACKGROUND);
        let comp = Compositor { backdrop: &backdrop, art: None };
        f(&mut Canvas::new(fb, &comp))
    }

    /// Fills `r` with the ground: the flat colour, or [`KEY_FIELD`] over a
    /// field for the compositor to resolve.
    pub fn clear(&mut self, r: Rectangle) {
        let colour = match self.comp.backdrop.ground() {
            Ground::Flat(c) => unkey(RawU16::from(*c).into_inner()),
            Ground::Field(_) => KEY_FIELD,
        };
        let Ok(()) = self.fill_solid(&r, Rgb565::from(RawU16::new(colour)));
    }

    /// Runs `f` with the clip narrowed to its intersection with `r`.
    pub fn with_clip<R>(&mut self, r: Rectangle, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = self.clip;
        self.clip = outer.intersection(&r);
        let result = f(self);
        self.clip = outer;
        result
    }
}

/// The clip rectangle, as `DrawTargetExt::clipped` reports it.
impl Dimensions for Canvas<'_> {
    fn bounding_box(&self) -> Rectangle {
        self.clip
    }
}

impl DrawTarget for Canvas<'_> {
    type Color = Rgb565;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Rgb565>>,
    {
        let clip = self.clip;
        self.fb.draw_iter(pixels.into_iter().filter(|p| clip.contains(p.0)))
    }

    fn fill_contiguous<I>(&mut self, area: &Rectangle, colors: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Rgb565>,
    {
        // `colors` is row-major over the unclipped `area`, so a partial area
        // pairs each colour with its point before filtering.
        if area.intersection(&self.clip) == *area {
            self.fb.fill_contiguous(area, colors)
        } else {
            self.draw_iter(area.points().zip(colors).map(|(p, c)| Pixel(p, c)))
        }
    }

    fn fill_solid(&mut self, area: &Rectangle, color: Rgb565) -> Result<(), Self::Error> {
        self.fb.fill_solid(&area.intersection(&self.clip), color)
    }

    fn clear(&mut self, color: Rgb565) -> Result<(), Self::Error> {
        self.fb.fill_solid(&self.clip, color)
    }
}

#[cfg(test)]
mod tests;
