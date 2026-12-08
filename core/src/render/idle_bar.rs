//! The idle views' status bar (STATUS BAR On; bead `pico-link-24wp.26.6`):
//! Home's [status line](super::status_bar) across the whole panel, with the
//! live codec where Home has the device name.

use alloc::string::String;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::canvas::Canvas;
use super::paint_key::PaintKey;
use super::status_bar::{draw_status_bar, status_bar_key, StatusBarContent};
use super::widget::{BatteryChrome, LinkGlyph, VolumeChrome};

/// Rows of the bar: the status line's.
pub(crate) const IDLE_BAR_ROWS: u32 = 24;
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
            title: self.readout.as_deref().unwrap_or(""),
            crumb: None,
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

    /// The ink only, over whatever the canvas holds.
    pub(super) fn draw(&self, c: &mut Canvas<'_>, panel_w: u32) {
        let rect = bar_rect(panel_w);
        if c.needs(rect) {
            draw_status_bar(c, rect, &self.content());
        }
    }
}

/// The bar's rows on a `w`-wide panel.
pub(crate) fn bar_rect(w: u32) -> Rectangle {
    Rectangle::new(Point::zero(), Size::new(w, IDLE_BAR_ROWS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_folds_only_what_is_drawn() {
        let k = |b: IdleBar| b.key();
        let base = IdleBar::default();
        let battery = |p| IdleBar { battery: Some(BatteryChrome::from_percent(p)), ..IdleBar::default() };
        assert_eq!(k(battery(83)), k(battery(81)));
        assert_ne!(k(battery(83)), k(battery(75)));
        assert_ne!(k(base.clone()), k(IdleBar { mic_live: true, ..base.clone() }));
        assert_ne!(k(base.clone()), k(IdleBar { readout: Some(String::from("AAC")), ..base }));
    }
}
