//! [`MessageView`]: a shared "nothing to show here" content widget -- a
//! headline and an optional subline, centred on the Field ground, no card.
//!
//! A general framework-level primitive, not tied to any one caller's
//! content states: a waiting/empty/error state for a list view, or a "this
//! item was removed" gone state for a detail view, can all reuse this same
//! widget rather than each hand-rolling their own centered headline/
//! subline layout — three or more call sites is exactly the point past
//! which "just leave it wherever it happened to be written" stops
//! being good enough, per the ADR's "shared `MessageView` widget" seam.
//!
//! A real [`Widget`] (not just a free function) so it can be dropped
//! directly into a [`super::screen::Screen`]'s widget list (the
//! placeholder-screen use case) as well as called inline from another
//! widget's own `render` (the list/detail "content state" use case) —
//! both call sites just need `Widget::render`'s exact signature, which
//! this type provides either way.

#![allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]

use alloc::string::String;
use core::convert::Infallible;

use embedded_graphics::{
    prelude::{Point, Size},
    primitives::Rectangle,
};

use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::paint_key::PaintKey;
use super::text::{face, Anchor, Role};
use super::theme::{ink, Tone};
use super::widget::Widget;

/// Seed for [`MessageView::paint_key`] -- only needs to differ from other
/// widgets' own seeds (each screen only ever compares a widget's key
/// against its own previous frame, per [`PaintKey::fold`]'s doc comment).
const MESSAGE_PAINT_KEY_SEED: u64 = 10;

// Baselines from the area's top, and line pitches: the confirm card's rhythm.
const HEADLINE_BASELINE: i32 = 62;
const HEADLINE_PITCH: i32 = 20;
const SUBLINE_GAP: i32 = 22;
const SUBLINE_PITCH: i32 = 16;
/// Blank columns kept on each side.
const SIDE_MARGIN: u32 = 12;

/// Headline of the "Bluetooth controller chip is dead or empty" notice (bead
/// `pico-link-ltvh`), shared by Home, the Headphones list and the pairing
/// wizard so the wording cannot drift.
pub const CONTROLLER_DOWN_HEADLINE: &str = "Bluetooth chip not responding";
/// What to do about it.
pub const CONTROLLER_DOWN_HINT: &str = "Update it from the web companion: Settings > Bluetooth controller";

/// The shared controller-down notice.
#[must_use]
pub fn controller_down_message() -> MessageView {
    MessageView::new(CONTROLLER_DOWN_HEADLINE).with_headline_tone(Tone::Warn).with_subline(CONTROLLER_DOWN_HINT)
}

/// A centred message: a headline and an optional muted subline, each wrapped
/// to the area.
pub struct MessageView {
    headline: String,
    headline_tone: Tone,
    subline: Option<String>,
}

impl MessageView {
    #[must_use]
    pub fn new(headline: impl Into<String>) -> Self {
        Self { headline: headline.into(), headline_tone: Tone::Primary, subline: None }
    }

    #[must_use]
    pub fn with_headline_tone(mut self, tone: Tone) -> Self {
        self.headline_tone = tone;
        self
    }

    #[must_use]
    pub fn with_subline(mut self, subline: impl Into<String>) -> Self {
        self.subline = Some(subline.into());
        self
    }
}

impl Widget for MessageView {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        constraints
    }

    /// # Errors
    ///
    /// Returns `Infallible`'s uninhabited variant in practice — see
    /// [`Widget::render`]'s doc comment for why the `Result` return exists
    /// at all.
    fn render(&self, area: Rectangle, _ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        target.with_clip(area, |c| {
            let center_x = area.top_left.x + area.size.width as i32 / 2;
            let fits = area.size.width.saturating_sub(2 * SIDE_MARGIN);
            let mut y = area.top_left.y + HEADLINE_BASELINE;

            let heading = face(Role::Heading);
            let tone = self.headline_tone.ink(c.accent());
            for (i, line) in heading.wrap(&self.headline, fits, 2).iter().enumerate() {
                y = area.top_left.y + HEADLINE_BASELINE + i as i32 * HEADLINE_PITCH;
                heading.draw(c, line, Point::new(center_x, y), Anchor::CenterBaseline, tone);
            }

            if let Some(subline) = &self.subline {
                y += SUBLINE_GAP;
                let small = face(Role::Small);
                for line in small.wrap(subline, fits, 3) {
                    small.draw(c, &line, Point::new(center_x, y), Anchor::CenterBaseline, ink::text(ink::SECONDARY));
                    y += SUBLINE_PITCH;
                }
            }
        });
        Ok(())
    }

    /// Folds everything `render` reads. Nothing here is time-driven.
    fn paint_key(&self, _ctx: &RenderCtx) -> PaintKey {
        PaintKey::of(MESSAGE_PAINT_KEY_SEED)
            .fold_str(&self.headline)
            .fold(self.headline_tone as u64)
            .fold_opt_str(self.subline.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_graphics::pixelcolor::Rgb565;
    use embedded_graphics::prelude::RgbColor;
    use crate::platform::Instant;
    use crate::render::FrameBuffer565;

    fn test_ctx() -> RenderCtx {
        RenderCtx::at(Instant::from_micros(0))
    }

    const AREA: Rectangle = Rectangle::new(Point::new(0, 0), Size::new(240, 206));

    fn render(view: &MessageView) -> Vec<Rgb565> {
        let mut fb = FrameBuffer565::new(240, 240);
        Canvas::flat(&mut fb, |c| view.render(AREA, &test_ctx(), c)).unwrap();
        fb.pixels().map(|p| p.1).collect()
    }

    #[test]
    fn a_headline_only_message_draws_light_ink() {
        let pixels = render(&MessageView::new("Waiting for sync..."));
        assert!(pixels.iter().any(|p| p.r() > 24 && p.g() > 48 && p.b() > 24));
    }

    #[test]
    fn an_error_headline_draws_red_not_white() {
        let pixels = render(&MessageView::new("Sync error").with_headline_tone(Tone::Err));
        assert!(pixels.iter().any(|p| p.r() > 24 && p.g() < 32));
        assert!(!pixels.iter().any(|p| p.r() > 24 && p.g() > 48 && p.b() > 24));
    }

    // --- paint_key (bead pico-link-7h5.5) ---

    #[test]
    fn paint_key_is_stable_across_calls_with_no_state_change() {
        let view = MessageView::new("Waiting for sync...");
        assert_eq!(view.paint_key(&test_ctx()), view.paint_key(&test_ctx()));
    }

    #[test]
    fn paint_key_changes_when_the_headline_changes() {
        let a = MessageView::new("Waiting for sync...");
        let b = MessageView::new("Sync error");
        assert_ne!(a.paint_key(&test_ctx()), b.paint_key(&test_ctx()));
    }

    #[test]
    fn paint_key_changes_when_the_headline_tone_changes() {
        let a = MessageView::new("Sync error");
        let b = MessageView::new("Sync error").with_headline_tone(Tone::Err);
        assert_ne!(a.paint_key(&test_ctx()), b.paint_key(&test_ctx()));
    }

    #[test]
    fn paint_key_distinguishes_no_subline_from_an_empty_one() {
        let a = MessageView::new("Nothing here yet");
        let b = MessageView::new("Nothing here yet").with_subline("");
        assert_ne!(a.paint_key(&test_ctx()), b.paint_key(&test_ctx()));
    }

    #[test]
    fn a_subline_is_optional_and_changes_the_rendered_output_when_present() {
        let without = render(&MessageView::new("Nothing here yet"));
        let with = render(&MessageView::new("Nothing here yet").with_subline("Check back later"));
        assert_ne!(without, with, "adding a subline must change the rendered output");
    }
}
