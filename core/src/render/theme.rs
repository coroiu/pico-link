//! The Field design language's tokens (`ink`, [`Tone`]) and the furniture
//! every list shares. Type lives in [`super::text`], paint primitives in
//! [`super::paint`].

use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::backdrop::{Lift, Rgb8};
use super::canvas::Canvas;
use super::paint::Paint;
use super::text::{face, Anchor, Icon, Role};

/// The ground of a frame drawn with no field (`#080810`).
pub const BACKGROUND: Rgb565 = Rgb565::new(1, 2, 2);

/// The Field colour tokens (design `.planning/design/2026-12-08-field-impl.md`
/// section 3.1): one warm white at a few opacities, three state colours, and
/// the backdrop's accent.
pub mod ink {
    use crate::render::backdrop::Rgb8;
    pub use crate::render::text::Ink;

    /// The text colour. Everything neutral is this at an opacity.
    pub const INK: Rgb8 = [0xF4, 0xF1, 0xEA];
    /// State only, never decoration.
    pub const WARN: Rgb8 = [0xFF, 0xBA, 0x40];
    pub const ERR: Rgb8 = [0xFF, 0x60, 0x54];
    pub const OK: Rgb8 = [0x6E, 0xDE, 0x96];
    /// Dark text on an [`ERR`] fill.
    pub const ON_ERR: Rgb8 = [30, 8, 8];

    /// An opacity in percent as an alpha.
    #[must_use]
    pub const fn percent(p: u8) -> u8 {
        #[allow(clippy::cast_possible_truncation)] // at most 255 for p <= 100.
        let alpha = ((p as u16 * 255 + 50) / 100) as u8;
        alpha
    }

    // The scale.
    pub const PRIMARY: u8 = percent(100);
    pub const STRONG: u8 = percent(82);
    pub const SECONDARY: u8 = percent(60);
    pub const TERTIARY: u8 = percent(40);
    // The mocks' in-between uses.
    /// The rail's letters.
    pub const LETTER: u8 = percent(95);
    /// The status line's volume.
    pub const VOLUME: u8 = percent(90);
    /// An unselected two-line row's label.
    pub const ROW: u8 = percent(86);
    /// An unselected single-line row's label.
    pub const ROW_VALUE: u8 = percent(80);
    /// A nav row's value.
    pub const NAV_VALUE: u8 = percent(55);
    /// Crumbs, readouts and row sub-lines.
    pub const HALF: u8 = percent(50);
    /// Footers, small labels and the scroll thumb.
    pub const HINT: u8 = percent(45);
    /// The rail's rings.
    pub const RING: u8 = percent(42);
    /// A disabled row.
    pub const OFF: u8 = percent(35);
    /// The crumb's separator and an unselected nav chevron.
    pub const SEPARATOR: u8 = percent(30);
    /// An inert button's dot.
    pub const DOT: u8 = percent(20);
    /// An unfilled track.
    pub const TRACK: u8 = percent(16);
    /// A scroll track.
    pub const SCROLL_TRACK: u8 = percent(10);
    /// A card's edge.
    pub const HAIRLINE: u8 = percent(9);
    /// The art tile's white ring.
    pub const TILE_RING: Ink = Ink { rgb: [255, 255, 255], alpha: percent(10) };

    /// `rgb` at `alpha`.
    #[must_use]
    pub const fn of(rgb: Rgb8, alpha: u8) -> Ink {
        Ink { rgb, alpha }
    }

    /// [`INK`] at `alpha`.
    #[must_use]
    pub const fn text(alpha: u8) -> Ink {
        of(INK, alpha)
    }
}

/// A colour by meaning, resolved when drawn, so row data holds no colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Strong,
    Secondary,
    Tertiary,
    Accent,
    Warn,
    Err,
    Ok,
}

impl Tone {
    /// The ink for this tone over a backdrop with `accent`
    /// ([`Canvas::accent`]).
    #[must_use]
    pub const fn ink(self, accent: Rgb8) -> ink::Ink {
        match self {
            Self::Primary => ink::text(ink::PRIMARY),
            Self::Strong => ink::text(ink::STRONG),
            Self::Secondary => ink::text(ink::SECONDARY),
            Self::Tertiary => ink::text(ink::TERTIARY),
            Self::Accent => ink::of(accent, ink::PRIMARY),
            Self::Warn => ink::of(ink::WARN, ink::PRIMARY),
            Self::Err => ink::of(ink::ERR, ink::PRIMARY),
            Self::Ok => ink::of(ink::OK, ink::PRIMARY),
        }
    }
}

// --- Shared row furniture (design section 7). Coordinates are the mock's. ---

/// The selected row's lift. `row` is the row's whole slot: the content's
/// width by the row pitch.
pub fn draw_row_selection(c: &mut Canvas<'_>, row: Rectangle) {
    let size = Size::new(row.size.width.saturating_sub(16), row.size.height.saturating_sub(2));
    c.fill_rrect(Rectangle::new(row.top_left + Point::new(8, 0), size), 8 * 16, Paint::Lift(Lift::Selected));
}

/// A navigation chevron (8 px) with its box's top left at `at`.
pub fn draw_nav_chevron(c: &mut Canvas<'_>, at: Point, selected: bool) {
    let alpha = if selected { ink::SECONDARY } else { ink::SEPARATOR };
    c.icon(Icon::ChevronRight8, at, Anchor::LeftBaseline, ink::text(alpha));
}

/// What [`draw_edit_value`] takes from the right edge besides the text.
pub const EDIT_VALUE_FURNITURE: i32 = 20;

/// A stepped value on the focused row.
#[derive(Debug, Clone, Copy)]
pub struct EditValue<'a> {
    pub text: &'a str,
    pub role: Role,
    pub ink: ink::Ink,
    /// Whether each side can step; a dead side's chevron is faint.
    pub prev: bool,
    pub next: bool,
}

/// A stepped value between two accent chevrons. `right` is where a plain value
/// would end; `row_top` the row's first row.
pub fn draw_edit_value(c: &mut Canvas<'_>, value: &EditValue<'_>, right: i32, row_top: i32) {
    let accent = ink::of(c.accent(), ink::PRIMARY);
    let side = |live: bool| if live { accent } else { ink::text(ink::SEPARATOR) };
    c.icon(Icon::ChevronRight8, Point::new(right - 3, row_top + 10), Anchor::LeftBaseline, side(value.next));
    let right = right - 11;
    let width = face(value.role).draw(c, value.text, Point::new(right, row_top + 19), Anchor::RightBaseline, value.ink);
    c.icon(Icon::ChevronLeft8, Point::new(right - width as i32 - 9, row_top + 10), Anchor::LeftBaseline, side(value.prev));
}

/// A list's scroll indicator: a 2 px `track` with the thumb `thumb_len` rows
/// long, `thumb_top` rows down it.
pub fn draw_scroll_indicator(c: &mut Canvas<'_>, track: Rectangle, thumb_top: u32, thumb_len: u32) {
    c.fill_rrect(track, 16, Paint::Ink(ink::text(ink::SCROLL_TRACK)));
    let top = track.top_left + Point::new(0, thumb_top as i32);
    c.fill_rrect(Rectangle::new(top, Size::new(track.size.width, thumb_len)), 16, Paint::Ink(ink::text(ink::HINT)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_furniture_stays_inside_its_row() {
        use crate::render::framebuffer::FrameBuffer565;
        let mut fb = FrameBuffer565::new(206, 80);
        Canvas::flat(&mut fb, |c| {
            draw_row_selection(c, Rectangle::new(Point::new(0, 29), Size::new(206, 29)));
            draw_nav_chevron(c, Point::new(184, 39), true);
            draw_edit_value(c, &EditValue { text: "30 sec", role: Role::Body, ink: ink::text(ink::PRIMARY), prev: true, next: false }, 150, 29);
        });
        let lit = |y: i32| (0..206).any(|x| fb.pixel(Point::new(x, y)) != Rgb565::new(0, 0, 0));
        assert!(!(0..29).any(lit) && !(56..80).any(lit), "nothing outside the row's 27 rows");
        assert!((29..56).any(lit));
        let mut fb = FrameBuffer565::new(8, 80);
        Canvas::flat(&mut fb, |c| draw_scroll_indicator(c, Rectangle::new(Point::new(3, 10), Size::new(2, 60)), 5, 20));
        let at = |y: i32| fb.pixel(Point::new(3, y));
        assert_ne!(at(20), at(60), "the thumb is brighter than the track");
    }
}
