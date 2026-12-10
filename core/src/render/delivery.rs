//! Frame delivery classification (bead pico-link-ju78, design
//! `.planning/design/2026-12-10-buffered-frame.md` sec 1.1).
//!
//! Core marks a frame as a candidate for buffered delivery; the firmware
//! decides. The rule looks only at the frame's content and panel-relative
//! ratios, never at what caused the frame.

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use super::art_layer::ArtPlacement;

/// How a frame may reach the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDelivery {
    /// Stream strips as they are composed.
    Streamed,
    /// A full-panel, art-dominated frame whose compose cost likely exceeds
    /// its wire time; the firmware may buffer it. Advisory only.
    BufferCandidate,
}

/// `damage`: this frame's rects. `composed`: the 666 rows
/// (`App::composed_rows`). `art`: the keyed placement.
///
/// A candidate iff damage is exactly one rect covering the whole panel, every
/// panel row goes through the 666 compositor, and the art covers at least
/// 3/4 of the panel area.
#[must_use]
pub fn classify(panel: Size, damage: &[Rectangle], composed: Option<(u32, u32)>, art: Option<&ArtPlacement>) -> FrameDelivery {
    let [rect] = damage else { return FrameDelivery::Streamed };
    let full = rect.top_left.x == 0 && rect.top_left.y == 0 && rect.size == panel;
    if !full || composed != Some((0, panel.height)) {
        return FrameDelivery::Streamed;
    }
    let Some(art) = art else { return FrameDelivery::Streamed };
    let (w, h) = art.size();
    if 4 * u64::from(w) * u64::from(h) >= 3 * u64::from(panel.width) * u64::from(panel.height) {
        FrameDelivery::BufferCandidate
    } else {
        FrameDelivery::Streamed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::art_layer::{KeepProfile, TileFrame};
    use embedded_graphics::prelude::Point;

    fn placement(w: u32, h: u32) -> ArtPlacement {
        ArtPlacement { x: 0, y: 0, w, h, keep: KeepProfile::Full, frame: TileFrame::SQUARE }
    }
    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rectangle {
        Rectangle::new(Point::new(x, y), Size::new(w, h))
    }
    const P: Size = Size::new(320, 240);
    fn run(panel: Size, d: &[Rectangle], c: Option<(u32, u32)>, a: Option<&ArtPlacement>) -> FrameDelivery {
        classify(panel, d, c, a)
    }
    use FrameDelivery::{BufferCandidate as Yes, Streamed as No};

    #[test]
    fn cover_full_damage_is_candidate_but_short_damage_is_not() {
        let a = placement(320, 240);
        assert_eq!(run(P, &[rect(0, 0, 320, 240)], Some((0, 240)), Some(&a)), Yes);
        assert_eq!(run(P, &[rect(0, 0, 320, 239)], Some((0, 240)), Some(&a)), No);
        assert_eq!(run(P, &[rect(0, 1, 320, 239)], Some((0, 240)), Some(&a)), No);
        assert_eq!(run(P, &[rect(0, 0, 319, 240)], Some((0, 240)), Some(&a)), No);
        assert_eq!(run(P, &[], Some((0, 240)), Some(&a)), No);
    }

    #[test]
    fn two_rects_covering_the_panel_are_streamed() {
        let a = placement(320, 240);
        let d = [rect(0, 0, 320, 120), rect(0, 120, 320, 120)];
        assert_eq!(run(P, &d, Some((0, 240)), Some(&a)), No);
    }

    #[test]
    fn art_ratio_threshold_is_exactly_three_quarters() {
        let full = [rect(0, 0, 320, 240)];
        let c = Some((0, 240));
        assert_eq!(run(P, &full, c, Some(&placement(160, 160))), No, "Split tile is 1/3");
        // 3/4 of 76800 = 57600 = 320 x 180.
        assert_eq!(run(P, &full, c, Some(&placement(320, 180))), Yes);
        assert_eq!(run(P, &full, c, Some(&placement(319, 180))), No);
        assert_eq!(run(P, &full, c, Some(&placement(320, 179))), No);
    }

    #[test]
    fn missing_art_or_composed_rows_is_streamed() {
        let full = [rect(0, 0, 320, 240)];
        let a = placement(320, 240);
        assert_eq!(run(P, &full, Some((0, 240)), None), No);
        assert_eq!(run(P, &full, None, Some(&a)), No, "565 path");
        assert_eq!(run(P, &full, Some((0, 239)), Some(&a)), No);
        assert_eq!(run(P, &full, Some((1, 240)), Some(&a)), No);
    }

    #[test]
    fn square_and_odd_panels_use_ratios_only() {
        let sq = Size::new(240, 240);
        assert_eq!(run(sq, &[rect(0, 0, 240, 240)], Some((0, 240)), Some(&placement(240, 240))), Yes);
        assert_eq!(run(sq, &[rect(0, 0, 240, 240)], Some((0, 240)), Some(&placement(160, 160))), No);
        let odd = Size::new(131, 97);
        assert_eq!(run(odd, &[rect(0, 0, 131, 97)], Some((0, 97)), Some(&placement(131, 97))), Yes);
        assert_eq!(run(odd, &[rect(0, 0, 131, 97)], Some((0, 97)), Some(&placement(65, 97))), No);
    }
}
