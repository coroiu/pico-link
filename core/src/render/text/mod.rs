//! Anti-aliased text and icons from baked 4-bit atlases (Geist and Geist Mono,
//! SIL OFL 1.1; see `core/assets/fonts`).
//!
//! Coordinates are the mock generator's: `y` is a baseline (Pillow anchors
//! `ls`/`ms`/`rs`/`mm`), so mock coordinates port directly. There is no
//! kerning. Characters a face does not hold are skipped, when drawing and when
//! measuring alike.
//!
//! Blending is not idempotent: draw only onto pixels cleared in the same frame.
//!
//! Design: `.planning/design/2026-12-08-field-impl.md` section 2.

pub mod atlas;

#[cfg(test)]
mod tests;

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use self::atlas::{Atlas, Glyph};
use super::backdrop::{unkey, Rgb8};
use super::framebuffer::FrameBuffer565;

/// A colour and its opacity (`0..=255`), applied per pixel against whatever is
/// already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ink {
    pub rgb: Rgb8,
    pub alpha: u8,
}

/// What text and icons draw onto.
pub trait BlendTarget {
    /// Blends `rgb` at `alpha` (`1..=255`) over the pixel at (`x`, `y`).
    /// Off-target coordinates are ignored.
    fn blend(&mut self, x: i32, y: i32, rgb: Rgb8, alpha: u8);

    /// Whether blending anywhere inside `r` could matter.
    fn needs(&self, _r: Rectangle) -> bool {
        true
    }

    /// Blends `glyph`, its box's top left at `top_left`, in `ink`. A target
    /// may override this to clip the box once instead of every pixel; the
    /// result must be the same.
    fn glyph(&mut self, glyph: &Glyph, top_left: Point, ink: Ink) {
        for row in 0..glyph.height {
            for col in 0..glyph.width {
                let alpha = coverage_alpha(glyph.coverage(col, row), ink.alpha);
                if alpha != 0 {
                    self.blend(top_left.x + i32::from(col), top_left.y + i32::from(row), ink.rgb, alpha);
                }
            }
        }
    }
}

/// The opacity of a pixel covered `coverage` (of 15) by an ink at `alpha`.
#[must_use]
#[inline]
pub(super) fn coverage_alpha(coverage: u8, alpha: u8) -> u8 {
    #[allow(clippy::cast_possible_truncation)] // `coverage <= 15`, so at most 255.
    let out = ((u16::from(coverage) * u16::from(alpha) + 7) / 15) as u8;
    out
}

impl BlendTarget for FrameBuffer565 {
    fn blend(&mut self, x: i32, y: i32, rgb: Rgb8, alpha: u8) {
        let (width, height) = (self.width(), self.height());
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else { return };
        if x >= width || y >= height {
            return;
        }
        let dst = &mut self.as_raw_u16_mut()[(y * width + x) as usize];
        *dst = blend565(*dst, rgb, alpha);
    }
}

/// `src` over the RGB565 pixel `dst` at `alpha`: widened by bit replication,
/// mixed in sRGB, packed round-to-nearest. The result is never a compositor
/// key.
#[must_use]
pub fn blend565(dst: u16, src: Rgb8, alpha: u8) -> u16 {
    let [src_r, src_g, src_b] = src;
    let dst = u32::from(dst);
    let (r5, g6, b5) = (dst >> 11, (dst >> 5) & 0x3F, dst & 0x1F);
    let (alpha, keep) = (u32::from(alpha), 255 - u32::from(alpha));
    // `d + floor(((s - d) * alpha + 127) / 255)` with the `d` taken inside the
    // division, so nothing is negative: full alpha still lands exactly on
    // `src`.
    let mix = |d: u32, s: u8| (d * keep + u32::from(s) * alpha + 127) / 255;
    let r = (mix((r5 << 3) | (r5 >> 2), src_r) * 31 + 127) / 255;
    let g = (mix((g6 << 2) | (g6 >> 4), src_g) * 63 + 127) / 255;
    let b = (mix((b5 << 3) | (b5 >> 2), src_b) * 31 + 127) / 255;
    #[allow(clippy::cast_possible_truncation)] // each channel is within its field.
    let out = ((r << 11) | (g << 5) | b) as u16;
    unkey(out)
}

/// The closed type scale (design section 2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Hero,
    /// The no-link headline on a wide face; holds only its own letters.
    Headline,
    Display,
    Title,
    Heading,
    Row,
    RowLight,
    Body,
    Meta,
    MetaStrong,
    Small,
    Caption,
    Label,
    Rail,
    Tag,
    Micro,
    Mono,
    MonoL,
}

/// Where `at` sits relative to the drawn string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    LeftBaseline,
    CenterBaseline,
    RightBaseline,
    CenterMiddle,
}

/// A role's atlas and its tracking.
#[derive(Debug)]
pub struct Face {
    atlas: Atlas,
    /// Extra space between glyphs, in 1/16 px.
    tracking: i32,
}

macro_rules! face {
    ($file:literal, $tracking:expr) => {{
        static FACE: Face = Face {
            atlas: Atlas::new(include_bytes!(concat!("../../../assets/fonts/", $file, ".a4f"))),
            tracking: $tracking,
        };
        &FACE
    }};
}

/// The face for `role`. Tracking values match `ROLES` in `bake.py`.
#[must_use]
pub fn face(role: Role) -> &'static Face {
    match role {
        Role::Hero => face!("hero", 0),
        Role::Headline => face!("headline", 0),
        Role::Display => face!("display", 0),
        Role::Title => face!("title", 0),
        Role::Heading => face!("heading", 0),
        Role::Row => face!("row", 0),
        Role::RowLight => face!("rowlight", 0),
        Role::Body => face!("body", 0),
        Role::Meta => face!("meta", 0),
        Role::MetaStrong => face!("metastrong", 0),
        Role::Small => face!("small", 0),
        Role::Caption => face!("caption", 0),
        Role::Label => face!("label", 19),
        Role::Rail => face!("rail", 0),
        Role::Tag => face!("tag", 6),
        Role::Micro => face!("micro", 13),
        Role::Mono => face!("mono", 0),
        Role::MonoL => face!("monol", 0),
    }
}

/// A pen position in 1/16 px to the nearest pixel.
const fn px(pen16: i32) -> i32 {
    (pen16 + 8) >> 4
}

fn draw_glyph<T: BlendTarget + ?Sized>(target: &mut T, glyph: &Glyph, pen: Point, ink: Ink) {
    let top_left = pen + Point::new(i32::from(glyph.x_off), i32::from(glyph.y_off));
    if !target.needs(Rectangle::new(top_left, Size::new(glyph.width.into(), glyph.height.into()))) {
        return;
    }
    target.glyph(glyph, top_left, ink);
}

impl Face {
    #[must_use]
    pub fn ascent(&self) -> i32 {
        self.atlas.ascent()
    }

    #[must_use]
    pub fn descent(&self) -> i32 {
        self.atlas.descent()
    }

    #[must_use]
    pub fn line_height(&self) -> i32 {
        self.atlas.line_height()
    }

    /// The glyphs of `text` this face holds.
    fn glyphs<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Glyph> + 'a {
        text.chars().filter_map(|c| self.atlas.glyph(c))
    }

    /// Pen travel in 1/16 px, with tracking between glyphs.
    fn advance16(&self, text: &str) -> i32 {
        let (sum, count) = self
            .glyphs(text)
            .fold((0, 0), |(sum, count), g| (sum + i32::from(g.advance) * 16, count + 1));
        sum + self.tracking * (count - 1).max(0)
    }

    /// Advance width in pixels, tracking included.
    #[must_use]
    pub fn width(&self, text: &str) -> u32 {
        px(self.advance16(text)).unsigned_abs()
    }

    /// `text`, or its longest prefix that fits in `max` with an ellipsis.
    #[must_use]
    pub fn ellipsize<'t>(&self, text: &'t str, max: u32) -> Cow<'t, str> {
        if self.width(text) <= max {
            return Cow::Borrowed(text);
        }
        let ellipsis = self.atlas.glyph('…').map_or(0, |g| i32::from(g.advance) * 16);
        let (mut pen, mut count) = (0, 0);
        let mut best = 0;
        for (start, c) in text.char_indices() {
            if let Some(glyph) = self.atlas.glyph(c) {
                pen += i32::from(glyph.advance) * 16;
                count += 1;
            }
            // Trailing spaces are dropped before the ellipsis, so only a
            // prefix ending in a non-space is a candidate.
            if !c.is_whitespace() {
                if px(pen + ellipsis + self.tracking * count).unsigned_abs() > max {
                    break;
                }
                best = start + c.len_utf8();
            }
        }
        Cow::Owned(format!("{}…", &text[..best]))
    }

    /// Greedy word wrap into at most `lines` lines; the last one is ellipsized
    /// if the rest does not fit. A single over-long word is not broken but
    /// ellipsized, so every line fits `max`.
    #[must_use]
    pub fn wrap(&self, text: &str, max: u32, lines: usize) -> Vec<String> {
        if lines == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut current = String::new();
        for word in text.split_whitespace() {
            if current.is_empty() {
                current.push_str(word);
                continue;
            }
            let joined = format!("{current} {word}");
            if self.width(&joined) > max {
                out.push(core::mem::replace(&mut current, word.to_string()));
            } else {
                current = joined;
            }
        }
        out.push(current);
        if out.len() > lines {
            let rest = out.split_off(lines - 1).join(" ");
            out.push(rest);
        }
        for line in &mut out {
            if self.width(line) > max {
                *line = self.ellipsize(line, max).into_owned();
            }
        }
        out
    }

    /// Draws one line of `text` and returns its [`Face::width`].
    pub fn draw<T: BlendTarget + ?Sized>(&self, target: &mut T, text: &str, at: Point, anchor: Anchor, ink: Ink) -> u32 {
        let total = self.advance16(text);
        let left16 = at.x * 16
            - match anchor {
                Anchor::LeftBaseline => 0,
                Anchor::CenterBaseline | Anchor::CenterMiddle => total / 2,
                Anchor::RightBaseline => total,
            };
        // Pillow rounds a half-pixel centre offset towards the left.
        let left16 = match anchor {
            Anchor::CenterBaseline | Anchor::CenterMiddle if self.tracking == 0 => left16 & !15,
            _ => left16,
        };
        let baseline = match anchor {
            Anchor::CenterMiddle => at.y + (self.ascent() - self.descent() + 1).div_euclid(2),
            _ => at.y,
        };
        let mut pen = 0;
        for glyph in self.glyphs(text) {
            draw_glyph(target, &glyph, Point::new(px(left16 + pen), baseline), ink);
            pen += i32::from(glyph.advance) * 16 + self.tracking;
        }
        px(total).unsigned_abs()
    }
}

/// The icon atlas. Each icon's origin is the one the mock generator's drawing
/// function takes (see `ICONS` in `bake.py`): the box's top left for chevrons,
/// play, pause, the Bluetooth rune and the battery; (19, row baseline) for the
/// fault marks; the centre for the rail dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    ChevronRight8,
    ChevronLeft8,
    ChevronRight9,
    ChevronLeft9,
    Play,
    PlayOutline,
    Pause,
    BtRune,
    FaultSquare,
    FaultUp,
    FaultDown,
    RailDot,
    Battery,
    /// A picker's current choice.
    Check,
    /// An imported, locked effect.
    Lock,
}

static ICONS: Atlas = Atlas::new(include_bytes!("../../../assets/fonts/icons.a4f"));

impl Icon {
    pub(super) fn glyph(self) -> Option<Glyph> {
        ICONS.glyph(char::from_u32(0xE000 + self as u32)?)
    }

    pub fn draw<T: BlendTarget + ?Sized>(self, target: &mut T, origin: Point, ink: Ink) {
        if let Some(glyph) = self.glyph() {
            draw_glyph(target, &glyph, origin, ink);
        }
    }
}
