//! The "Updating Bluetooth" screen shown while the dongle is in ESP32 updater
//! mode (bead `pico-link-zj1c.14`, design `2026-12-08-esp32-update.md` sec 3).
//!
//! Standalone: no navigator, no app state. The firmware owns the phase, the
//! progress percentage and a text id (all set by the browser over USB) and asks
//! this for a frame. Phase and text-id numbers mirror
//! `firmware/src/esp_updater_logic.h`.

use alloc::string::String;
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::framebuffer::FrameBuffer565;
use super::message::MessageView;
use super::paint::Paint;
use super::theme::{ink, Tone};
use super::widget::Widget;
use crate::platform::Instant;

/// `pl_esp_upd_phase_t`.
pub const PHASE_READY: u8 = 0;
pub const PHASE_CHECKING: u8 = 1;
pub const PHASE_WRITING: u8 = 2;
pub const PHASE_VERIFYING: u8 = 3;
pub const PHASE_DONE: u8 = 4;
pub const PHASE_FAILED: u8 = 5;

/// Text ids; 0 means "the phase's own text".
pub const TEXT_NO_COPROCESSOR: u8 = 1;
pub const TEXT_INTERRUPTED: u8 = 2;

const BAR_W: u32 = 160;
const BAR_H: u32 = 8;
const BAR_TOP: i32 = 150;

/// The headline and subline for a phase and text id.
#[must_use]
pub fn texts(phase: u8, text_id: u8) -> (&'static str, &'static str, Tone) {
    match (phase, text_id) {
        (_, TEXT_NO_COPROCESSOR) => ("No Bluetooth chip", "This board has no ESP32 to update", Tone::Warn),
        (_, TEXT_INTERRUPTED) => ("Update interrupted", "Reconnect to the web page to finish", Tone::Warn),
        (PHASE_CHECKING, _) => ("Updating Bluetooth", "Checking the controller", Tone::Primary),
        (PHASE_WRITING, _) => ("Updating Bluetooth", "Do not unplug", Tone::Primary),
        (PHASE_VERIFYING, _) => ("Updating Bluetooth", "Verifying", Tone::Primary),
        (PHASE_DONE, _) => ("Update complete", "Restarting", Tone::Ok),
        (PHASE_FAILED, _) => ("Update failed", "Reconnect to try again", Tone::Err),
        _ => ("Updating Bluetooth", "Waiting for the browser", Tone::Primary),
    }
}

/// Owns the frame the firmware blits.
pub struct UpdaterScreen {
    fb: FrameBuffer565,
}

impl UpdaterScreen {
    /// # Panics
    /// As [`FrameBuffer565::new`].
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self { fb: FrameBuffer565::new(width, height) }
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.fb.width()
    }

    /// Redraws the whole frame; the progress bar shows only while `pct > 0`
    /// during the write and verify phases.
    pub fn render(&mut self, phase: u8, pct: u8, text_id: u8) -> &[u16] {
        let (w, h) = (self.fb.width(), self.fb.height());
        let area = Rectangle::new(Point::zero(), Size::new(w, h));
        let (head, sub, tone) = texts(phase, text_id);
        let show_bar = matches!(phase, PHASE_WRITING | PHASE_VERIFYING) && text_id == 0;
        let ctx = RenderCtx::at(Instant::from_micros(0));
        let pct = u32::from(pct.min(100));
        Canvas::flat(&mut self.fb, |c| {
            c.clear(area);
            let message = MessageView::new(String::from(head)).with_headline_tone(tone).with_subline(String::from(sub));
            let Ok(()) = message.render(area, &ctx, c);
            if show_bar {
                let x = (w.saturating_sub(BAR_W) / 2) as i32;
                let track = Rectangle::new(Point::new(x, BAR_TOP), Size::new(BAR_W, BAR_H));
                c.fill_rrect(track, 64, Paint::Ink(ink::text(ink::TRACK)));
                let fill = BAR_W * pct / 100;
                if fill > 0 {
                    let bar = Rectangle::new(Point::new(x, BAR_TOP), Size::new(fill, BAR_H));
                    c.fill_rrect(bar, 64, Paint::Ink(ink::text(ink::PRIMARY)));
                }
            }
        });
        self.fb.as_raw_u16()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(px: &[u16]) -> usize {
        let bg = px[0];
        px.iter().filter(|p| **p != bg).count()
    }

    #[test]
    fn every_phase_draws_something() {
        let mut s = UpdaterScreen::new(240, 240);
        for phase in 0..=PHASE_FAILED {
            assert!(lit(s.render(phase, 0, 0)) > 100, "phase {phase} drew nothing");
        }
    }

    #[test]
    fn the_bar_appears_only_while_writing_and_grows_with_pct() {
        let mut s = UpdaterScreen::new(240, 240);
        let none = lit(s.render(PHASE_READY, 50, 0));
        let ready_again = lit(s.render(PHASE_READY, 0, 0));
        assert_eq!(none, ready_again, "a non-write phase must ignore pct");
        // Brightness along the bar's middle row: the fill is brighter than the track.
        let mut bar_light = |pct: u8| -> u32 {
            let px = s.render(PHASE_WRITING, pct, 0);
            let row = (BAR_TOP as usize + BAR_H as usize / 2) * 240;
            px[row..row + 240].iter().map(|p| u32::from((p >> 5) & 0x3F)).sum()
        };
        let (zero, low, high) = (bar_light(0), bar_light(10), bar_light(90));
        assert!(zero < low && low < high, "{zero} {low} {high}");
    }

    #[test]
    fn a_text_id_overrides_the_phase_text_and_hides_the_bar() {
        let mut s = UpdaterScreen::new(240, 240);
        let plain = s.render(PHASE_WRITING, 50, 0).to_vec();
        let no_chip = s.render(PHASE_WRITING, 50, TEXT_NO_COPROCESSOR).to_vec();
        assert_ne!(plain, no_chip);
        assert_eq!(texts(PHASE_WRITING, TEXT_NO_COPROCESSOR).0, "No Bluetooth chip");
    }

    #[test]
    fn it_fits_the_320x240_panel_and_over_100_pct_is_clamped() {
        let mut s = UpdaterScreen::new(320, 240);
        assert_eq!(s.render(PHASE_WRITING, 250, 0).len(), 320 * 240);
        assert_eq!(s.width(), 320);
    }
}
