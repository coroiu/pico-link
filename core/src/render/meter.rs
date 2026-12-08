//! The horizontal level meter of design language A: two 3 px rules of 32
//! segments (`.planning/design/2026-12-08-field-impl.md` section 7).
//!
//! The caller resolves time (ballistics, staleness) into [`MeterRow`]s, so
//! what is drawn and what is folded into a paint key are the same value.

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::canvas::Canvas;
use super::paint::Paint;
use super::paint_key::PaintKey;
use super::theme::ink;
use super::theme::{vertical_level_dbfs_segment_count, vertical_level_hold_index};

/// Segments in one rule.
pub const SEGMENTS: i32 = 32;
/// Rows from the top of the first rule to the bottom of the second.
pub const HEIGHT: u32 = 9;
/// The last segments that read as clipping, and the ones below them as hot.
const ERR_SEGMENTS: i32 = 3;
const WARN_SEGMENTS: i32 = 6;
const RULE_HEIGHT: u32 = 3;
const RULE_PITCH: i32 = 6;
/// Side margins of the content width the segments are spread over.
const MARGINS: u32 = 28;
const LIT_ALPHA: u8 = ink::percent(92);
const UNLIT_ALPHA: u8 = ink::percent(13);

/// What one rule shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeterRow {
    /// Lit segments, `0..=32`.
    lit: u8,
    /// The peak-hold segment, plus one (0 = none).
    hold: u8,
}

impl MeterRow {
    /// From linear `0..=255` levels, on the dBFS scale.
    #[must_use]
    pub fn from_levels(level: u8, hold: u8) -> Self {
        Self {
            lit: u8::try_from(vertical_level_dbfs_segment_count(level)).unwrap_or(0),
            hold: vertical_level_hold_index(hold).and_then(|i| u8::try_from(i + 1).ok()).unwrap_or(0),
        }
    }

    #[must_use]
    pub fn fold_into(self, key: PaintKey) -> PaintKey {
        key.fold(u64::from(self.lit)).fold(u64::from(self.hold))
    }

    fn ink_of(self, segment: i32) -> ink::Ink {
        if segment + 1 == i32::from(self.hold) {
            ink::of(ink::INK, ink::PRIMARY)
        } else if segment >= i32::from(self.lit) {
            ink::of(ink::INK, UNLIT_ALPHA)
        } else if segment >= SEGMENTS - ERR_SEGMENTS {
            ink::of(ink::ERR, ink::PRIMARY)
        } else if segment >= SEGMENTS - ERR_SEGMENTS - WARN_SEGMENTS {
            ink::of(ink::WARN, ink::PRIMARY)
        } else {
            ink::of(ink::INK, LIT_ALPHA)
        }
    }
}

/// Draws both rules with their top left at `top_left`, spread over a content
/// column `content_width` wide (pitch 8 at 286, 5 at 206).
pub fn draw_meter(c: &mut Canvas<'_>, top_left: Point, content_width: u32, rows: [MeterRow; 2]) {
    let pitch = content_width.saturating_sub(MARGINS) / SEGMENTS.unsigned_abs();
    let width = pitch.saturating_sub(if pitch > 5 { 2 } else { 1 });
    for (row, y) in rows.into_iter().zip([top_left.y, top_left.y + RULE_PITCH]) {
        let rule = Rectangle::new(Point::new(top_left.x, y), Size::new(pitch * SEGMENTS.unsigned_abs(), RULE_HEIGHT));
        if !c.needs(rule) {
            continue;
        }
        for segment in 0..SEGMENTS {
            let x = top_left.x + segment * i32::try_from(pitch).unwrap_or(0);
            c.fill_rrect(Rectangle::new(Point::new(x, y), Size::new(width, RULE_HEIGHT)), 0, Paint::Ink(row.ink_of(segment)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_lights_nothing_and_holds_nothing() {
        let row = MeterRow::from_levels(0, 0);
        assert_eq!(row, MeterRow::default());
        assert!((0..SEGMENTS).all(|s| row.ink_of(s).alpha == UNLIT_ALPHA));
    }

    #[test]
    fn full_scale_ends_in_three_red_and_six_amber_segments() {
        let row = MeterRow::from_levels(255, 0);
        let count = |rgb| (0..SEGMENTS).filter(|&s| row.ink_of(s).rgb == rgb).count();
        assert_eq!((count(ink::ERR), count(ink::WARN)), (3, 6));
    }

    #[test]
    fn the_hold_segment_stays_lit_above_the_level() {
        let row = MeterRow::from_levels(0, 255);
        assert_eq!(row.ink_of(SEGMENTS - 1), ink::of(ink::INK, ink::PRIMARY));
        assert_eq!(row.ink_of(SEGMENTS - 2).alpha, UNLIT_ALPHA);
    }
}
