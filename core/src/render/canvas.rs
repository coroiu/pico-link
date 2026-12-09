//! [`Canvas`], what a [`super::widget::Widget`] renders into (bead
//! `pico-link-isko.5`; design `.planning/design/2026-12-08-field-impl.md`
//! sections 1 and 4.2): the framebuffer, a clip and the frame's compositor.
//!
//! The clip is a set of bands ([`Damage`]): the frame's damaged rows, so a
//! widget cannot draw onto a pixel that was not cleared this frame.
//! The anti-aliased paint primitives are in [`super::paint`].
//! Every draw is clipped. [`Canvas::with_clip`] narrows the clip,
//! [`Canvas::needs`] says whether drawing somewhere could matter, and
//! [`Canvas::clear`] paints the compositor's ground.

use core::convert::Infallible;

use embedded_graphics::draw_target::DrawTarget;
use embedded_graphics::pixelcolor::raw::{RawData, RawU16};
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::{Dimensions, Point, PointsIter, Size};
use embedded_graphics::primitives::Rectangle;
use embedded_graphics::Pixel;

use super::backdrop::{unkey, Backdrop, Compositor, Ground, Resolve, KEY_FIELD};
use super::damage::Damage;
use super::finality::RowSink;
use super::framebuffer::FrameBuffer565;
use super::theme;

/// A clipped view of the framebuffer, plus the compositor behind it.
pub struct Canvas<'a> {
    pub(super) fb: &'a mut FrameBuffer565,
    /// Always inside the framebuffer.
    pub(super) clip: Damage,
    pub(super) comp: &'a Compositor<'a>,
    /// Receives [`Self::release`]; absent: releases only raise the floor.
    sink: Option<&'a mut dyn RowSink>,
    /// Rows above this are final: outside the clip whatever `with_clip` does.
    floor: i32,
    /// False: no release counts (the app closes the frame itself), for
    /// frames whose consumer reads rows only when the frame is done.
    early: bool,
}

impl<'a> Canvas<'a> {
    /// A canvas over the whole of `fb`.
    #[must_use]
    pub fn new(fb: &'a mut FrameBuffer565, comp: &'a Compositor<'a>) -> Self {
        let clip = Rectangle::new(Point::zero(), Size::new(fb.width(), fb.height())).into();
        Self { fb, clip, comp, sink: None, floor: 0, early: true }
    }

    /// A canvas clipped to `bands`.
    #[must_use]
    pub fn banded(fb: &'a mut FrameBuffer565, comp: &'a Compositor<'a>, bands: &Damage) -> Self {
        let mut canvas = Self::new(fb, comp);
        canvas.clip = bands.clipped(canvas.clip.bounding());
        canvas
    }

    /// Delivers [`Self::release`] to `sink`.
    #[must_use]
    pub fn with_sink(mut self, sink: &'a mut dyn RowSink) -> Self {
        self.sink = Some(sink);
        self
    }

    /// Whether releases take effect (default true).
    #[must_use]
    pub fn with_early_release(mut self, early: bool) -> Self {
        self.early = early;
        self
    }

    /// Declares rows `0..y` final: publishes the watermark to the sink and
    /// raises a floor so no later write can land above `y`. Clamped to
    /// `[floor, height]`, so it is monotone by construction; a call that
    /// does not advance the floor does nothing.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=height, a u32 panel height
    pub fn release(&mut self, y: i32) {
        let height = self.fb.height() as i32;
        let y = y.clamp(self.floor, height);
        if y == self.floor || !self.early {
            return;
        }
        #[cfg(test)]
        let enforce = super::finality::probe::enforce();
        #[cfg(not(test))]
        let enforce = true;
        if enforce {
            self.floor = y;
            self.clip = self.clip.clipped(self.above_floor());
        }
        #[cfg(test)]
        {
            let w = self.fb.width() as usize;
            super::finality::probe::watch_release(self.fb.as_raw_u16(), w, y as usize);
        }
        // The closing release to the panel height is the app's (R3): a widget
        // whose area ends at the bottom must not publish it twice.
        if y < height {
            if let Some(sink) = self.sink.as_deref_mut() {
                sink.release(y as u16);
            }
        }
    }

    /// Everything at or below the floor.
    fn above_floor(&self) -> Rectangle {
        let (w, h) = (self.fb.width(), self.fb.height());
        Rectangle::new(Point::new(0, self.floor), Size::new(w, h.saturating_sub(self.floor as u32)))
    }

    /// Whether any pixel of `r` is inside the clip. A widget asks this to
    /// SKIP its own drawing code, which clipping alone does not save.
    #[must_use]
    pub fn needs(&self, r: Rectangle) -> bool {
        self.clip.intersects(r)
    }

    /// Runs `f` on a canvas over the whole of `fb` whose ground is the flat
    /// theme background, for callers that hold no compositor.
    pub fn flat<R>(fb: &mut FrameBuffer565, f: impl FnOnce(&mut Canvas<'_>) -> R) -> R {
        let backdrop = Backdrop::flat(theme::BACKGROUND);
        let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
        f(&mut Canvas::new(fb, &comp))
    }

    /// Fills `r` with what lies behind the UI: the flat colour or, in place,
    /// the field itself; otherwise [`KEY_FIELD`] over a field or art for the
    /// compositor to resolve.
    pub fn clear(&mut self, r: Rectangle) {
        if self.comp.field_in_place() {
            let comp = self.comp;
            self.for_rows(r, |y, x0, x1, row| comp.fill_row565(y, x0, x1, row));
            return;
        }
        let colour = match self.comp.backdrop.ground() {
            Ground::Flat(c) if self.comp.art.is_none() => unkey(RawU16::from(*c).into_inner()),
            _ => KEY_FIELD,
        };
        let Ok(()) = self.fill_solid(&r, Rgb565::from(RawU16::new(colour)));
    }

    /// Calls `f(y, x0, x1, row)` for the clipped columns `x0..x1` of every
    /// clipped row of `r`; `row` is the whole panel row `y`.
    pub(super) fn for_rows(&mut self, r: Rectangle, mut f: impl FnMut(u32, u32, u32, &mut [u16])) {
        let width = self.fb.width() as usize;
        let clip = self.clip;
        let px = self.fb.as_raw_u16_mut();
        for band in clip.rects() {
            let area = r.intersection(band);
            let Some(last) = area.bottom_right() else { continue };
            // The clip is inside the framebuffer, so none are negative.
            let (x0, x1) = (area.top_left.x as u32, last.x as u32 + 1);
            for y in area.top_left.y as u32..=last.y as u32 {
                let start = y as usize * width;
                f(y, x0, x1, &mut px[start..start + width]);
            }
        }
    }

    /// Runs `f` with the clip narrowed to its intersection with `r`.
    pub fn with_clip<R>(&mut self, r: Rectangle, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = self.clip;
        self.clip = outer.clipped(r);
        let result = f(self);
        // Restore the outer clip, but never below the floor raised meanwhile.
        self.clip = if self.floor > 0 { outer.clipped(self.above_floor()) } else { outer };
        result
    }
}

/// The rectangle around the clip.
impl Dimensions for Canvas<'_> {
    fn bounding_box(&self) -> Rectangle {
        self.clip.bounding()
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
        if self.clip.rects().iter().any(|r| area.intersection(r) == *area) {
            self.fb.fill_contiguous(area, colors)
        } else if self.needs(*area) {
            self.draw_iter(area.points().zip(colors).map(|(p, c)| Pixel(p, c)))
        } else {
            Ok(())
        }
    }

    fn fill_solid(&mut self, area: &Rectangle, color: Rgb565) -> Result<(), Self::Error> {
        for r in self.clip.rects() {
            self.fb.fill_solid(&area.intersection(r), color)?;
        }
        Ok(())
    }

    fn clear(&mut self, color: Rgb565) -> Result<(), Self::Error> {
        for r in self.clip.rects() {
            self.fb.fill_solid(r, color)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
