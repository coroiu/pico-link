//! The idle views' status bar (STATUS BAR On; bead `pico-link-24wp.26.6`,
//! design `.planning/design/2026-12-08-split-meter-impl.md` section 6.2):
//! 20 rows at the top of Cover, Split and Text, with its ink from row 4.
//! The ink is the shared [`status_bar`](super::status_bar); the background is
//! the layout's.

use alloc::string::String;
use core::convert::Infallible;

use embedded_graphics::prelude::{Point, Primitive, Size};
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::Drawable;

use super::canvas::Canvas;
use super::framebuffer::FrameBuffer565;
use super::paint_key::PaintKey;
use super::status_bar::{draw_status_bar, status_bar_key, StatusBarContent};
use super::theme::palette;
use super::widget::{BatteryChrome, LinkGlyph, VolumeChrome};

/// Rows of the bar.
pub(crate) const IDLE_BAR_ROWS: u32 = 20;
/// Row the elements are centred on: puts the text's top row on row 4, the
/// lowest-reaching element (the MIC chip) still well inside the bar.
const INK_MID_Y: i32 = 11;
const SEED_IDLE_BAR: u64 = 80;

/// What the bar draws. Each `None` draws nothing and reserves no width.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IdleBar {
    /// The live codec, at the left (`LDAC 990`, `AAC`).
    pub readout: Option<String>,
    pub volume: Option<VolumeChrome>,
    pub battery: Option<BatteryChrome>,
    pub link: Option<LinkGlyph>,
    pub mic_live: bool,
}

impl IdleBar {
    fn content(&self) -> StatusBarContent<'_> {
        StatusBarContent {
            left: self.readout.as_deref(),
            left_color: palette::TEXT_PRIMARY,
            readout: None,
            volume: self.volume,
            battery: self.battery,
            status: None,
            link: self.link,
            mic_live: self.mic_live,
        }
    }

    pub(super) fn key(&self) -> PaintKey {
        PaintKey::of(SEED_IDLE_BAR).fold_key(status_bar_key(&self.content()))
    }

    /// The ink only, over whatever background is already in place.
    pub(super) fn draw(&self, fb: &mut FrameBuffer565) -> Result<(), Infallible> {
        let rect = bar_rect(fb.width());
        Canvas::flat(fb, |c| draw_status_bar(c, rect, INK_MID_Y, &self.content()))
    }
}

/// The bar's rows on a `w`-wide panel.
pub(crate) fn bar_rect(w: u32) -> Rectangle {
    Rectangle::new(Point::zero(), Size::new(w, IDLE_BAR_ROWS))
}

/// The bar's background where there is no art: Home's fill and hairline.
pub(super) fn plain_background(fb: &mut FrameBuffer565) -> Result<(), Infallible> {
    let w = fb.width();
    bar_rect(w).into_styled(PrimitiveStyle::with_fill(palette::SURFACE)).draw(fb)?;
    Rectangle::new(Point::new(0, IDLE_BAR_ROWS as i32 - 1), Size::new(w, 1)).into_styled(PrimitiveStyle::with_fill(palette::DIVIDER)).draw(fb)
}
