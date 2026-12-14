//! The idle view's layouts (bead `pico-link-isko.19`; design
//! `.planning/design/2026-12-08-field-impl.md` section 7; the mockups
//! `a_cover`, `a_split` and `a_split_240`). Every y given to text is a
//! baseline, as in the mock generator.
//!
//! **Cover**: the art fills the panel under a smooth scrim toward
//! [`SCRIM`] that carries the title, artist and a progress bar. Paused dims
//! the art to half. With LEVEL METER On the scrim starts higher and the meter
//! sits above the title.
//!
//! **Split**: a rounded, ringed art tile on its field, the meter under it.
//! The wide face puts the text beside the tile, a codec chip, and glyph and
//! times under the progress bar; the narrow face puts the text under the tile
//! and the codec and bitrate beside it.
//!
//! **Text** (ALBUM ART Off): label, wrapped title and artist, progress.
//!
//! With STATUS BAR On an [`IdleBar`](super::idle_bar::IdleBar) takes the top
//! rows: Cover darkens them, Split moves down, and the bar is then the only
//! codec and mute indicator.
//!
//! The art is composed by the [`Compositor`](super::backdrop::Compositor)
//! wherever the cleared canvas still holds the key. No or wrong-size art
//! leaves the ground, with a note glyph in the art's place.
//!
//! Repaint classes: art key -> whole panel; Cover's band key -> its text
//! rows; meter, progress and codec keys -> their rows only.

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::art_layer::{ArtLayer, ArtPlacement, KeepProfile, TileFrame};
use super::backdrop::{Lift, Rgb8};
use super::canvas::Canvas;
use super::idle_bar::IDLE_BAR_ROWS;
use super::idle_view::{IdleArt, IdleLayout, IdleViewContent, LevelMeter};
use super::meter::{self, draw_meter_spanning};
use super::paint::Paint;
use super::text::{face, Anchor, Icon, Role};
use super::theme::ink;

/// What Cover's scrim fades toward, and how far by the last row.
const SCRIM: Rgb8 = [6, 6, 8];
const SCRIM_PERMILLE: u32 = 930;
const SCRIM_TOP: u32 = 118;
/// With the meter On, high enough that its rows read on a white cover.
const SCRIM_METER_TOP: u32 = 96;
/// Under the status bar: solid over its rows, gone by [`HEAD_SCRIM_END`].
const HEAD_SCRIM_PERMILLE: u32 = 780;
const HEAD_SCRIM_END: u32 = IDLE_BAR_ROWS + 16;

/// Cover's side margin and rows.
const COVER_X: i32 = 16;
const COVER_METER_Y: i32 = 165;
const COVER_TEXT_TOP: i32 = 175;
const COVER_TITLE_Y: i32 = 196;
const COVER_ARTIST_Y: i32 = 215;
const COVER_BAR_Y: i32 = 226;

/// The other layouts' side margin.
const X: i32 = 14;
/// Progress bar rows: the two-row form (bar, then glyph and times) and the
/// narrow face's bar alone.
const BAR_Y: i32 = 212;
const NARROW_BAR_Y: i32 = 222;
const BAR_HEIGHT: u32 = 3;
const BAR_RADIUS_16: u16 = 24;
/// Rows of the bar with its glyph and times, from `BAR_Y - 2`.
const PROGRESS_ROWS: u32 = 24;
const GLYPH_DY: i32 = 10;
const TIMES_DY: i32 = 18;

/// Gap between the tile and the meter under it.
const METER_GAP: i32 = 8;
const CHIP_HEIGHT: u32 = 19;
const CHIP_RADIUS_16: u16 = 152;
/// The chip's width beyond its text.
const CHIP_PADDING: u32 = 11;
const TITLE_PITCH: i32 = 23;
const NOTE_SIDE: i32 = 64;
const PAUSE_HEIGHT: i32 = 8;

const TRACK_ALPHA: u8 = ink::TRACK;
const COVER_TRACK_ALPHA: u8 = ink::DOT;
const COVER_ARTIST_ALPHA: u8 = ink::percent(68);
const ARTIST_ALPHA: u8 = ink::percent(62);
const GLYPH_ALPHA: u8 = ink::percent(80);
const TIME_ALPHA: u8 = ink::SECONDARY;
const REMAINING_ALPHA: u8 = ink::HINT;
const CHIP_RING_ALPHA: u8 = ink::percent(35);

/// Where Split puts its title and artist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextBlock {
    /// Wide face: a wrapped column beside the tile.
    Column { x: i32 },
    /// Narrow face: one line each under the meter, from the tile's left edge
    /// or (`centred`) the middle.
    Below { title_y: i32, artist_y: i32, centred: bool },
}

/// Every Split position for one panel size and the STATUS BAR setting. Faces
/// wider than 240 put the text beside the art.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SplitGeometry {
    /// The art rect.
    pub tile: Rectangle,
    /// The meter's segments, under the tile: exactly the progress bar's
    /// track wide.
    pub meter: Rectangle,
    pub text: TextBlock,
    /// The wide face's chip, or the narrow face's codec column; `None` under
    /// a status bar.
    pub codec: Option<Rectangle>,
}

impl SplitGeometry {
    #[must_use]
    pub(crate) fn of(w: u32, bar: bool) -> Self {
        let wide = w > 240;
        let top: i32 = if bar { IDLE_BAR_ROWS as i32 + 4 } else { 14 };
        let side: u32 = match (wide, bar) {
            (true, false) => 164,
            (true, true) => 156,
            (false, false) => 136,
            (false, true) => 124,
        };
        let x = if !wide && bar { (w.saturating_sub(side) / 2) as i32 } else { X };
        let tile = Rectangle::new(Point::new(x, top), Size::new(side, side));
        let bottom = top + side as i32;
        let meter = Rectangle::new(Point::new(X, bottom + METER_GAP), Size::new(track_width(w, X), meter::HEIGHT));
        let beside = x + side as i32;
        let (text, codec) = if wide {
            let column = beside + 16;
            (TextBlock::Column { x: column }, Rectangle::new(Point::new(column, bottom - 20), Size::new((w as i32 - X - column).max(0) as u32, CHIP_HEIGHT)))
        } else {
            let column = beside + 12;
            let text = TextBlock::Below { title_y: bottom + 36, artist_y: bottom + 53, centred: bar };
            (text, Rectangle::new(Point::new(column, 18), Size::new((w as i32 - X - column).max(0) as u32, 60)))
        };
        Self { tile, meter, text, codec: (!bar).then_some(codec) }
    }
}

/// The progress track's width for a left edge `x` (symmetric); the album
/// views' meters span the same extent.
fn track_width(w: u32, x: i32) -> u32 {
    w.saturating_sub(2 * x as u32)
}

fn row_band(w: u32, y: i32, rows: u32) -> Rectangle {
    Rectangle::new(Point::new(0, y), Size::new(w, rows))
}

impl IdleViewContent {
    fn split_geometry(&self, w: u32) -> SplitGeometry {
        SplitGeometry::of(w, self.bar.is_some())
    }

    /// Where this layout puts art on a `w`x`h` panel.
    fn art_placement(&self, w: u32, h: u32) -> Option<ArtPlacement> {
        let square = |x, y, w, h| ArtPlacement { x, y, w, h, keep: KeepProfile::Full, frame: TileFrame::SQUARE };
        match self.layout {
            IdleLayout::Cover => {
                let top = if self.meter == LevelMeter::Off { SCRIM_TOP } else { SCRIM_METER_TOP };
                let mut p = square(0, 0, w, h).with_scrim(top..h, SCRIM_PERMILLE, SCRIM);
                if !self.playing {
                    p = p.dimmed();
                }
                if self.bar.is_some() {
                    p = p.with_head_scrim(IDLE_BAR_ROWS..HEAD_SCRIM_END, HEAD_SCRIM_PERMILLE);
                }
                Some(p)
            }
            IdleLayout::Split => {
                let tile = self.split_geometry(w).tile;
                Some(square(tile.top_left.x as u32, tile.top_left.y as u32, tile.size.width, tile.size.height).framed(TileFrame::SPLIT))
            }
            IdleLayout::Text => None,
        }
    }

    /// The art, if it can be drawn in this layout at this panel size.
    pub(super) fn usable<'a>(&self, art: Option<&IdleArt<'a>>, w: u32, h: u32) -> Option<ArtLayer<'a>> {
        ArtLayer::new(self.art_placement(w, h)?, art?)
    }

    /// The image Split's own field comes from, when the ground is otherwise
    /// flat.
    #[must_use]
    pub(crate) fn field_source<'b, 'a>(&self, w: u32, h: u32, art: Option<&'b IdleArt<'a>>) -> Option<&'b IdleArt<'a>> {
        art.filter(|a| self.layout == IdleLayout::Split && self.usable(Some(a), w, h).is_some())
    }

    /// The layer a blit-time compositor must lay under this frame's key
    /// pixels; `None` when it keys no art.
    #[must_use]
    pub fn art_layer<'a>(&self, w: u32, h: u32, art: Option<&IdleArt<'a>>) -> Option<ArtLayer<'a>> {
        self.usable(art, w, h).filter(|_| self.art666)
    }

    /// Cover's title and artist rows.
    #[allow(clippy::unused_self)] // a method like its sibling rects.
    pub(super) fn cover_text_rect(&self, w: u32, h: u32) -> Rectangle {
        row_band(w, COVER_TEXT_TOP, h.saturating_sub(COVER_TEXT_TOP as u32))
    }

    /// This layout's meter rows; `None` with LEVEL METER Off or no meter.
    pub(super) fn meter_rect(&self, w: u32) -> Option<Rectangle> {
        if self.meter == LevelMeter::Off {
            return None;
        }
        let y = match self.layout {
            IdleLayout::Cover => COVER_METER_Y,
            IdleLayout::Split => self.split_geometry(w).meter.top_left.y,
            IdleLayout::Text => return None,
        };
        Some(row_band(w, y, meter::HEIGHT))
    }

    /// The rows Split's codec readout owns.
    pub(super) fn codec_rect(&self, w: u32) -> Option<Rectangle> {
        let codec = self.split_geometry(w).codec.filter(|_| self.layout == IdleLayout::Split)?;
        Some(row_band(w, codec.top_left.y, codec.size.height))
    }

    /// Whether the progress bar has the state glyph and the times under it.
    pub(super) fn progress_has_times(&self, w: u32) -> bool {
        match self.layout {
            IdleLayout::Cover => false,
            IdleLayout::Split => w > 240,
            IdleLayout::Text => true,
        }
    }

    /// The progress bar's track.
    pub(super) fn progress_track(&self, w: u32) -> Rectangle {
        let (x, y) = match self.layout {
            IdleLayout::Cover => (COVER_X, COVER_BAR_Y),
            _ if self.progress_has_times(w) => (X, BAR_Y),
            _ => (X, NARROW_BAR_Y),
        };
        Rectangle::new(Point::new(x, y), Size::new(track_width(w, x), BAR_HEIGHT))
    }

    /// The rows a progress tick repaints.
    #[must_use]
    pub fn progress_rect(&self, w: u32) -> Rectangle {
        let track = self.progress_track(w);
        if self.progress_has_times(w) {
            row_band(w, track.top_left.y - 2, PROGRESS_ROWS)
        } else {
            row_band(w, track.top_left.y, BAR_HEIGHT)
        }
    }

    /// The whole layout; the canvas clip keeps it to the damaged rows.
    pub(super) fn draw(&self, c: &mut Canvas<'_>, w: u32, has_art: bool) {
        match self.layout {
            IdleLayout::Cover => self.draw_cover(c, w, has_art),
            IdleLayout::Split => self.draw_split(c, w, has_art),
            IdleLayout::Text => self.draw_text(c, w),
        }
        self.draw_progress(c, w);
        if let Some(bar) = &self.bar {
            bar.draw(c, w);
        }
        // Last: the pill is opaque over whatever the layout drew under it.
        if let Some(toast) = &self.toast {
            let strip = super::idle_bar::bar_rect(w);
            if self.bar.is_none() && c.needs(strip) {
                super::volume_toast::draw_toast(c, strip, toast, self.mic_live);
            }
        }
    }

    fn draw_cover(&self, c: &mut Canvas<'_>, w: u32, has_art: bool) {
        if !has_art {
            let at = Point::new((w as i32 - NOTE_SIDE) / 2, (COVER_TEXT_TOP - NOTE_SIDE) / 2);
            draw_note(c, at);
        }
        let budget = w.saturating_sub(2 * COVER_X as u32);
        if let LevelMeter::Live(rows) = self.meter {
            let track = self.progress_track(w);
            draw_meter_spanning(c, track.top_left.x, COVER_METER_Y, track.size.width, rows);
        }
        line(c, Role::Title, &self.title, Point::new(COVER_X, COVER_TITLE_Y), Anchor::LeftBaseline, budget, ink::PRIMARY);
        let mut artist_budget = budget;
        if self.shows_muted_label() {
            let at = Point::new(w as i32 - COVER_X, COVER_ARTIST_Y);
            let label = face(Role::Label).draw(c, "MUTED", at, Anchor::RightBaseline, ink::of(ink::WARN, ink::PRIMARY));
            artist_budget = budget.saturating_sub(label + 8);
        }
        if let Some(artist) = &self.artist {
            line(c, Role::Body, artist, Point::new(COVER_X, COVER_ARTIST_Y), Anchor::LeftBaseline, artist_budget, COVER_ARTIST_ALPHA);
        }
    }

    // Canvas, width, geometry and positions: the short names are the clear ones.
    #[allow(clippy::many_single_char_names)]
    fn draw_split(&self, c: &mut Canvas<'_>, w: u32, has_art: bool) {
        let g = self.split_geometry(w);
        if !has_art {
            c.fill_rrect(g.tile, TileFrame::SPLIT.radius_16, Paint::Lift(Lift::Panel));
            c.stroke_rrect(g.tile, TileFrame::SPLIT.radius_16, 16, ink::TILE_RING);
            let inset = (g.tile.size.width as i32 - NOTE_SIDE) / 2;
            draw_note(c, g.tile.top_left + Point::new(inset, inset));
        }
        if let LevelMeter::Live(rows) = self.meter {
            let track = self.progress_track(w);
            draw_meter_spanning(c, track.top_left.x, g.meter.top_left.y, track.size.width, rows);
        }
        match g.text {
            TextBlock::Column { x } => {
                let budget = (w as i32 - X - x).max(0) as u32;
                let mut y = g.tile.top_left.y + 20;
                for row in face(Role::Title).wrap(&self.title, budget, 3) {
                    line(c, Role::Title, &row, Point::new(x, y), Anchor::LeftBaseline, budget, ink::PRIMARY);
                    y += TITLE_PITCH;
                }
                if let Some(artist) = &self.artist {
                    line(c, Role::Body, artist, Point::new(x, y), Anchor::LeftBaseline, budget, ARTIST_ALPHA);
                }
                if let Some(chip) = g.codec {
                    if self.shows_muted_label() {
                        let at = Point::new(x, chip.top_left.y - 8);
                        face(Role::Label).draw(c, "MUTED", at, Anchor::LeftBaseline, ink::of(ink::WARN, ink::PRIMARY));
                    }
                    self.draw_chip(c, chip);
                }
            }
            TextBlock::Below { title_y, artist_y, centred } => {
                let budget = w.saturating_sub(2 * X as u32);
                let (x, anchor) = if centred { (w as i32 / 2, Anchor::CenterBaseline) } else { (X, Anchor::LeftBaseline) };
                line(c, Role::Heading, &self.title, Point::new(x, title_y), anchor, budget, ink::PRIMARY);
                if let Some(artist) = &self.artist {
                    line(c, Role::Meta, artist, Point::new(x, artist_y), anchor, budget, ARTIST_ALPHA);
                }
                if let Some(column) = g.codec {
                    self.draw_codec_column(c, column, g.tile);
                }
            }
        }
    }

    /// The wide face's `LDAC 990` pill.
    fn draw_chip(&self, c: &mut Canvas<'_>, area: Rectangle) {
        let Some(codec) = &self.codec else { return };
        if !c.needs(area) {
            return;
        }
        let tag = face(Role::Tag);
        let readout = codec.readout();
        let text = tag.ellipsize(&readout, area.size.width.saturating_sub(CHIP_PADDING));
        let chip = Rectangle::new(area.top_left, Size::new(tag.width(&text) + CHIP_PADDING, CHIP_HEIGHT));
        c.stroke_rrect(chip, CHIP_RADIUS_16, 16, ink::text(CHIP_RING_ALPHA));
        let at = chip.top_left + Point::new(chip.size.width as i32 / 2, 13);
        tag.draw(c, &text, at, Anchor::CenterBaseline, ink::text(GLYPH_ALPHA));
    }

    /// The narrow face's codec word and bitrate beside the tile, with the
    /// mute and pause marks the chip row and the times row carry elsewhere.
    fn draw_codec_column(&self, c: &mut Canvas<'_>, column: Rectangle, tile: Rectangle) {
        let (x, budget) = (column.top_left.x, column.size.width);
        if let Some(codec) = &self.codec {
            let label = face(Role::Label);
            let accent = ink::of(c.accent(), ink::PRIMARY);
            let word = label.ellipsize(&codec.word, budget);
            label.draw(c, &word, Point::new(x, 30), Anchor::LeftBaseline, accent);
            if let Some(kbps) = codec.telling_kbps() {
                line(c, Role::Display, &alloc::format!("{kbps}"), Point::new(x, 58), Anchor::LeftBaseline, budget, ink::PRIMARY);
                line(c, Role::Caption, "kbps", Point::new(x, 72), Anchor::LeftBaseline, budget, ink::HALF);
            }
        }
        if self.shows_muted_label() {
            face(Role::Label).draw(c, "MUTED", Point::new(x, 96), Anchor::LeftBaseline, ink::of(ink::WARN, ink::PRIMARY));
        }
        if !self.playing {
            c.icon(Icon::Pause, Point::new(x, tile.top_left.y + tile.size.height as i32 - PAUSE_HEIGHT), Anchor::LeftBaseline, ink::text(GLYPH_ALPHA));
        }
    }

    fn draw_text(&self, c: &mut Canvas<'_>, w: u32) {
        let budget = w.saturating_sub(2 * X as u32);
        // The status bar replaces the label.
        if self.bar.is_none() {
            let (label, ink) = if self.muted { ("MUTED", ink::of(ink::WARN, ink::PRIMARY)) } else { ("NOW PLAYING", ink::text(ink::HALF)) };
            face(Role::Label).draw(c, label, Point::new(X, 30), Anchor::LeftBaseline, ink);
        }
        let mut y = 64;
        for row in face(Role::Title).wrap(&self.title, budget, 3) {
            line(c, Role::Title, &row, Point::new(X, y), Anchor::LeftBaseline, budget, ink::PRIMARY);
            y += TITLE_PITCH;
        }
        if let Some(artist) = &self.artist {
            y += 4;
            for row in face(Role::Body).wrap(artist, budget, 2) {
                line(c, Role::Body, &row, Point::new(X, y), Anchor::LeftBaseline, budget, ARTIST_ALPHA);
                y += 18;
            }
        }
    }

    fn draw_progress(&self, c: &mut Canvas<'_>, w: u32) {
        if !c.needs(self.progress_rect(w)) {
            return;
        }
        let track = self.progress_track(w);
        let drawn = self.progress_drawn(track.size.width);
        if let Some((fill, ..)) = &drawn {
            let alpha = if self.layout == IdleLayout::Cover { COVER_TRACK_ALPHA } else { TRACK_ALPHA };
            c.fill_rrect(track, BAR_RADIUS_16, Paint::Ink(ink::text(alpha)));
            if *fill > 0 {
                c.fill_rrect(Rectangle::new(track.top_left, Size::new(*fill, BAR_HEIGHT)), BAR_RADIUS_16, Paint::Ink(ink::text(ink::PRIMARY)));
            }
        }
        if !self.progress_has_times(w) {
            return;
        }
        let (left, top) = (track.top_left.x, track.top_left.y);
        let icon = if self.playing { Icon::Play } else { Icon::Pause };
        c.icon(icon, Point::new(left, top + GLYPH_DY), Anchor::LeftBaseline, ink::text(GLYPH_ALPHA));
        if let Some((_, elapsed, remaining)) = drawn {
            let mono = face(Role::Mono);
            mono.draw(c, &elapsed, Point::new(left + 13, top + TIMES_DY), Anchor::LeftBaseline, ink::text(TIME_ALPHA));
            let right = Point::new(left + track.size.width as i32, top + TIMES_DY);
            mono.draw(c, &remaining, right, Anchor::RightBaseline, ink::text(REMAINING_ALPHA));
        }
    }
}

/// One ellipsised line of primary ink at `alpha`.
fn line(c: &mut Canvas<'_>, role: Role, text: &str, at: Point, anchor: Anchor, budget: u32, alpha: u8) {
    let f = face(role);
    f.draw(c, &f.ellipsize(text, budget), at, anchor, ink::text(alpha));
}

/// A dim eighth-note in a [`NOTE_SIDE`] box (the "no art" mark).
fn draw_note(c: &mut Canvas<'_>, origin: Point) {
    let ink = Paint::Ink(ink::text(ink::DOT));
    let mut part = |at: (i32, i32), size: (u32, u32), radius: u16| c.fill_rrect(Rectangle::new(origin + Point::new(at.0, at.1), Size::new(size.0, size.1)), radius * 16, ink);
    // Head, stem, flag: kept apart so no pixel is painted twice.
    part((10, 40), (20, 16), 8);
    part((30, 8), (4, 40), 0);
    part((34, 8), (14, 8), 3);
}

#[cfg(test)]
mod tests;
