//! What a frame repainted: a short list of row bands, so two small changes
//! far apart (meter and progress) do not cost a blit of everything between.

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

/// Most rects one [`Damage`] holds.
pub const MAX_DAMAGE_RECTS: usize = 4;

/// Rects fewer than this many rows apart are merged: one more window setup is
/// not worth saving so few rows.
const MERGE_GAP_ROWS: i32 = 8;

/// Up to [`MAX_DAMAGE_RECTS`] damaged rects, top to bottom, no two of them
/// sharing a row or closer than the merge gap.
#[derive(Clone, Copy, Debug)]
pub struct Damage {
    // One spare slot for the push that overflows, before it is merged away.
    rects: [Rectangle; MAX_DAMAGE_RECTS + 1],
    len: usize,
}

fn top(r: Rectangle) -> i32 {
    r.top_left.y
}

fn bottom(r: Rectangle) -> i32 {
    r.top_left.y.saturating_add_unsigned(r.size.height)
}

/// The smallest rectangle holding both (neither may be empty).
fn union(a: Rectangle, b: Rectangle) -> Rectangle {
    let right = |r: Rectangle| r.top_left.x.saturating_add_unsigned(r.size.width);
    let top_left = Point::new(a.top_left.x.min(b.top_left.x), top(a).min(top(b)));
    let size = Size::new(right(a).max(right(b)).abs_diff(top_left.x), bottom(a).max(bottom(b)).abs_diff(top_left.y));
    Rectangle::new(top_left, size)
}

impl Damage {
    /// Nothing repainted.
    #[must_use]
    pub fn none() -> Self {
        Self { rects: [Rectangle::zero(); MAX_DAMAGE_RECTS + 1], len: 0 }
    }

    /// Adds a repainted rect (ignored when empty), merging as needed.
    pub fn push(&mut self, rect: Rectangle) {
        if rect.size.width == 0 || rect.size.height == 0 {
            return;
        }
        let at = self.rects().iter().position(|r| top(*r) > top(rect)).unwrap_or(self.len);
        self.rects.copy_within(at..self.len, at + 1);
        self.rects[at] = rect;
        self.len += 1;
        let mut i = 0;
        while i + 1 < self.len {
            if top(self.rects[i + 1]) - bottom(self.rects[i]) < MERGE_GAP_ROWS {
                self.merge_with_next(i);
            } else {
                i += 1;
            }
        }
        if self.len > MAX_DAMAGE_RECTS {
            let closest = (0..self.len - 1).min_by_key(|&i| top(self.rects[i + 1]) - bottom(self.rects[i]));
            if let Some(i) = closest {
                self.merge_with_next(i);
            }
        }
    }

    fn merge_with_next(&mut self, i: usize) {
        self.rects[i] = union(self.rects[i], self.rects[i + 1]);
        self.rects.copy_within(i + 2..self.len, i + 1);
        self.len -= 1;
    }

    /// The rects, top to bottom; empty when nothing was repainted.
    #[must_use]
    pub fn rects(&self) -> &[Rectangle] {
        &self.rects[..self.len]
    }

    /// One rect over everything, [`Rectangle::zero`] when empty.
    #[must_use]
    pub fn bounding(&self) -> Rectangle {
        self.rects().iter().copied().reduce(union).unwrap_or_else(Rectangle::zero)
    }

    /// The parts of these rects that lie inside `r`.
    #[must_use]
    pub fn clipped(&self, r: Rectangle) -> Self {
        let mut out = Self::none();
        for rect in self.rects() {
            out.push(rect.intersection(&r));
        }
        out
    }

    /// Whether any rect shares a pixel with `r`.
    #[must_use]
    pub fn intersects(&self, r: Rectangle) -> bool {
        self.rects().iter().any(|own| !own.intersection(&r).is_zero_sized())
    }

    /// Whether any rect holds `point`.
    #[must_use]
    pub fn contains(&self, point: Point) -> bool {
        self.rects().iter().any(|r| r.contains(point))
    }
}

impl From<Rectangle> for Damage {
    fn from(rect: Rectangle) -> Self {
        let mut damage = Self::none();
        damage.push(rect);
        damage
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    fn band(y: i32, h: u32) -> Rectangle {
        Rectangle::new(Point::new(0, y), Size::new(240, h))
    }

    fn rows(d: &Damage) -> Vec<(i32, u32)> {
        d.rects().iter().map(|r| (r.top_left.y, r.size.height)).collect()
    }

    #[test]
    fn bands_are_sorted_and_close_ones_merge() {
        let mut d = Damage::none();
        d.push(band(200, 10));
        d.push(Rectangle::zero());
        d.push(band(20, 10));
        assert_eq!(rows(&d), [(20, 10), (200, 10)]);
        // Eight clear rows stay apart, seven merge.
        d.push(band(38, 4));
        assert_eq!(rows(&d), [(20, 10), (38, 4), (200, 10)]);
        d.push(band(49, 1));
        assert_eq!(rows(&d), [(20, 10), (38, 12), (200, 10)]);
        // Touching and overlapping, bridging two bands into one.
        d.push(band(30, 8));
        assert_eq!(rows(&d), [(20, 30), (200, 10)]);
        assert_eq!(d.bounding(), band(20, 190));
        assert!(d.contains(Point::new(0, 205)) && !d.contains(Point::new(0, 100)));
    }

    #[test]
    fn overflow_merges_the_closest_pair() {
        let mut d = Damage::none();
        for y in [0, 40, 100, 130, 220] {
            d.push(band(y, 5));
        }
        assert_eq!(rows(&d), [(0, 5), (40, 5), (100, 35), (220, 5)]);
    }

    #[test]
    fn empty_damage_has_an_empty_bounding_rect() {
        assert_eq!(Damage::none().bounding(), Rectangle::zero());
        assert!(Damage::none().rects().is_empty());
    }
}
