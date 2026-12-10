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

/// Segments in one rule.
pub const SEGMENTS: i32 = 32;

/// The linear 0..=255 level that lights each segment, quietest first:
/// `round(255 * 10^((-48 + 1.5 * (i + 1)) / 20))`, a 1.5 dB step from -48
/// dBFS to full scale. A table because `core` is `no_std`. The lowest
/// entries repeat once quantised, so those segments light together.
const DBFS_THRESHOLDS: [u8; SEGMENTS as usize] = [
    1, 1, 2, 2, 2, 3, 3, 4, 5, 6, 7, 8, 10, 11, 14, 16, 19, 23, 27, 32, 38, 45, 54, 64, 76, 90, 108, 128, 152, 181, 215, 255,
];

/// How many segments `level` lights.
fn lit_segments(level: u8) -> i32 {
    DBFS_THRESHOLDS.iter().filter(|&&threshold| level >= threshold).count() as i32
}

/// The segment the peak-hold cap sits on, `None` for no peak.
fn hold_segment(hold: u8) -> Option<i32> {
    (hold != 0).then(|| (lit_segments(hold) - 1).clamp(0, SEGMENTS - 1))
}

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
            lit: u8::try_from(lit_segments(level)).unwrap_or(0),
            hold: hold_segment(hold).and_then(|i| u8::try_from(i + 1).ok()).unwrap_or(0),
        }
    }

    #[must_use]
    pub fn fold_into(self, key: PaintKey) -> PaintKey {
        key.fold(u64::from(self.lit)).fold(u64::from(self.hold))
    }

    /// This row on a rule of `count` segments.
    fn rescaled(self, count: i32) -> Self {
        let scale = |v: i32| u8::try_from((v * count + SEGMENTS / 2) / SEGMENTS).unwrap_or(0);
        let hold = match i32::from(self.hold) {
            0 => 0,
            h => scale(h - 1).min(u8::try_from(count - 1).unwrap_or(0)) + 1,
        };
        Self { lit: scale(i32::from(self.lit)), hold }
    }

    /// The ink of `segment` on a rule of `count` segments.
    fn ink_of(self, segment: i32, count: i32) -> ink::Ink {
        let cap = segment + 1 == i32::from(self.hold);
        if segment >= count - ERR_SEGMENTS && (cap || segment < i32::from(self.lit)) {
            ink::of(ink::ERR, ink::PRIMARY)
        } else if segment >= count - ERR_SEGMENTS - WARN_SEGMENTS && (cap || segment < i32::from(self.lit)) {
            ink::of(ink::WARN, ink::PRIMARY)
        } else if cap {
            ink::of(ink::INK, ink::PRIMARY)
        } else if segment >= i32::from(self.lit) {
            ink::of(ink::INK, UNLIT_ALPHA)
        } else {
            ink::of(ink::INK, LIT_ALPHA)
        }
    }
}

/// Draws both rules with their top left at `top_left`, spread over a content
/// column `content_width` wide (pitch 8 at 286, 5 at 206).
pub fn draw_meter(c: &mut Canvas<'_>, top_left: Point, content_width: u32, rows: [MeterRow; 2]) {
    let pitch = content_width.saturating_sub(MARGINS) / SEGMENTS.unsigned_abs();
    draw_rules(c, top_left, pitch, SEGMENTS, rows);
}

/// Gap between two segments of the spanning meter.
pub const GAP: u32 = 2;

/// Segment `i` of a meter `width` px wide: `(offset, segment width)`. The
/// pitch is `(width + GAP) / SEGMENTS`, fractional, so the first segment starts
/// at offset 0 and the last ends exactly at `width`; widths differ by at most
/// 1 px and every gap is exactly [`GAP`].
#[must_use]
pub fn segment_span(i: u32, width: u32) -> (u32, u32) {
    let n = SEGMENTS.unsigned_abs();
    let start = i * (width + GAP) / n;
    let end = (i + 1) * (width + GAP) / n - GAP;
    (start, end - start)
}

/// Both rules spanning `x..x + width` (the progress bar's track), `y` the top
/// of the first.
pub fn draw_meter_spanning(c: &mut Canvas<'_>, x: i32, y: i32, width: u32, rows: [MeterRow; 2]) {
    for (row, y) in rows.into_iter().zip([y, y + RULE_PITCH]) {
        if !c.needs(Rectangle::new(Point::new(x, y), Size::new(width, RULE_HEIGHT))) {
            continue;
        }
        for segment in 0..SEGMENTS {
            let (off, w) = segment_span(segment.unsigned_abs(), width);
            let at = Point::new(x + i32::try_from(off).unwrap_or(0), y);
            c.fill_rrect(Rectangle::new(at, Size::new(w, RULE_HEIGHT)), 0, Paint::Ink(row.ink_of(segment, SEGMENTS)));
        }
    }
}

/// Both rules as `count` segments `pitch` apart, the levels scaled to fit
/// (the album views, whose meter is as wide as the tile).
pub fn draw_rules(c: &mut Canvas<'_>, top_left: Point, pitch: u32, count: i32, rows: [MeterRow; 2]) {
    let width = pitch.saturating_sub(if pitch > 5 { 2 } else { 1 });
    for (row, y) in rows.into_iter().zip([top_left.y, top_left.y + RULE_PITCH]) {
        let rule = Rectangle::new(Point::new(top_left.x, y), Size::new(pitch * count.unsigned_abs(), RULE_HEIGHT));
        if !c.needs(rule) {
            continue;
        }
        let row = row.rescaled(count);
        for segment in 0..count {
            let x = top_left.x + segment * i32::try_from(pitch).unwrap_or(0);
            c.fill_rrect(Rectangle::new(Point::new(x, y), Size::new(width, RULE_HEIGHT)), 0, Paint::Ink(row.ink_of(segment, count)));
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
        assert!((0..SEGMENTS).all(|s| row.ink_of(s, SEGMENTS).alpha == UNLIT_ALPHA));
    }

    #[test]
    fn levels_read_on_the_dbfs_scale() {
        let lit = |level| MeterRow::from_levels(level, 0).lit;
        assert_eq!(lit(0), 0, "silence");
        assert_eq!(lit(255), 32, "full scale");
        assert_eq!(lit(26), 18, "-20 dBFS");
        assert_eq!(lit(128), 28, "half linear is -6 dBFS, not half the rule");
    }

    #[test]
    fn the_hold_cap_sits_where_the_level_would_end() {
        assert_eq!(MeterRow::from_levels(128, 0).hold, 0, "no peak, no cap");
        // 1-based: the cap is the last segment a level of the same size lights.
        for peak in [1, 26, 128, 255] {
            let row = MeterRow::from_levels(peak, peak);
            assert_eq!(row.hold, row.lit, "{peak}");
        }
        let row = MeterRow::from_levels(0, 128);
        assert_eq!(row.hold, 28);
        assert_eq!(row.ink_of(27, SEGMENTS), ink::of(ink::WARN, ink::PRIMARY), "cap keeps its zone colour");
        assert_eq!(MeterRow::from_levels(0, 26).ink_of(17, SEGMENTS), ink::of(ink::INK, ink::PRIMARY));
    }

    #[test]
    fn full_scale_ends_in_three_red_and_six_amber_segments() {
        let row = MeterRow::from_levels(255, 0);
        let count = |rgb| (0..SEGMENTS).filter(|&s| row.ink_of(s, SEGMENTS).rgb == rgb).count();
        assert_eq!((count(ink::ERR), count(ink::WARN)), (3, 6));
    }

    #[test]
    fn the_hold_segment_stays_lit_above_the_level() {
        let row = MeterRow::from_levels(0, 255);
        assert_eq!(row.ink_of(SEGMENTS - 1, SEGMENTS), ink::of(ink::ERR, ink::PRIMARY));
        assert_eq!(row.ink_of(SEGMENTS - 2, SEGMENTS).alpha, UNLIT_ALPHA);
    }

    #[test]
    fn a_shorter_rule_scales_the_level_and_hold() {
        let row = MeterRow { lit: 25, hold: 28 }.rescaled(27);
        assert_eq!(row, MeterRow { lit: 21, hold: 24 });
        assert_eq!(MeterRow { lit: 32, hold: 32 }.rescaled(24), MeterRow { lit: 24, hold: 24 });
        assert_eq!(MeterRow::default().rescaled(24), MeterRow::default());
    }
}
