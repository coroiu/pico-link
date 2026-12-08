//! Art layouts of the idle now-playing view (bead `pico-link-24wp.24`; design
//! `.planning/design/2026-12-06-now-playing-ui.md` 2.4 Split, 2.5 Cover, 3.2).
//!
//! **Cover**: the art fills the panel; rows [`COVER_BAND_TOP`]..bottom are a
//! darkened band (soft edge, then keep 1/8) carrying the text. Paused dims the
//! art above the band to keep 1/2. With LEVEL METER On the band starts at
//! [`COVER_METER_BAND_TOP`] and carries a stereo meter in rows 155..162.
//! **Split**: a square art tile plus text; every position comes from
//! [`SplitGeometry`]. With LEVEL METER On the same meter sits under the tile,
//! as wide as it. Behind it all, while the tile shows an image, is that
//! image's blurred field ([`ArtField`]), whose unlit colour the meter and
//! progress track take.
//! With STATUS BAR On an [`IdleBar`](super::idle_bar::IdleBar) sits on rows
//! 0..20: Cover darkens those rows with a soft edge like its band's, Split
//! shows them as plain field.
//! No/loading/declined art draws a SURFACE field with a dim note glyph in the
//! art slot; the layout never jumps.
//!
//! The art itself is drawn through [`art_layer`](super::art_layer): either
//! composed (darkened, then ordered-dithered) into the RGB565 framebuffer, or,
//! on an 18-bit panel, left as the key colour for the blit-time compositor.
//! The no-art field is plain UI and is darkened in place.
//!
//! Repaint classes: art key -> whole panel (PSRAM copy, one pass per row);
//! band key -> Cover rows 156.. only; meter key -> the seven meter rows;
//! progress key -> rows 211..234 (Cover) or
//! [`SplitGeometry::progress`] (Split). There is no separate band *cache*: the
//! darkened background of the 23 progress rows is re-derived from the art by
//! reading only those rows (~11 KB), which measured PSRAM throughput
//! (~24 MB/s idle, ~13 MB/s under LDAC) makes <1 ms, so no extra PSRAM buffer
//! is needed.

use alloc::string::String;
use core::convert::Infallible;

use embedded_graphics::pixelcolor::{raw::RawU16, Rgb565};
use embedded_graphics::prelude::{Point, Primitive, RawData, Size};
use embedded_graphics::primitives::{Circle, PrimitiveStyle, Rectangle, Triangle};
use embedded_graphics::Drawable;
use u8g2_fonts::types::{FontColor, HorizontalAlignment, VerticalPosition};
use u8g2_fonts::FontRenderer;

use super::canvas::Canvas;
use super::art_field::ArtField;
use super::art_layer::{ArtLayer, ArtPlacement, Keep, KeepProfile, TileFrame, ART_KEY};
use super::framebuffer::FrameBuffer565;
use super::hero::truncate_to_width;
use super::idle_bar::{bar_rect, plain_background, IDLE_BAR_ROWS};
use super::idle_view::{
    bar_width, line_pitch, width_of, wrap, IdleArt, IdleKeys, IdleLayout, IdleViewContent, LevelMeter, BAR_HEIGHT, BAR_X, MARGIN, SEED_ART,
    SEED_BAND,
};
use super::paint_key::PaintKey;
use super::theme::{draw_horizontal_dbfs_meter, font, palette};

/// First row of the Cover band (design 2.5: y156..239).
pub const COVER_BAND_TOP: u32 = 156;
/// The same with the level meter On (bead `pico-link-3ij0`): ten rows higher.
pub const COVER_METER_BAND_TOP: u32 = 146;
/// Meter rows: L then R, 3px each with a 1px gap.
const COVER_METER_TOP: u32 = 155;
/// L rule, gap row, R rule: the same in Cover and Split.
const METER_ROWS: u32 = 7;
const METER_ROW_HEIGHT: u32 = 3;
const METER_ROW_PITCH: i32 = 4;
const COVER_EDGE_HALF_ROWS: u32 = 3;
const COVER_EDGE_QUARTER_ROWS: u32 = 3;
const COVER_TITLE_Y: i32 = 168;
const COVER_ARTIST_Y: i32 = 188;
/// Cover progress rows 211..234 (23 rows): glyph, bar, times. The bar sits as
/// far below the artist's ink as the title's cap height sits below the band top.
const COVER_PROGRESS_TOP: u32 = 211;
const COVER_PROGRESS_ROWS: u32 = 23;
const COVER_BAR_Y: i32 = 215;
const COVER_TIMES_Y: i32 = 221;
/// Cover's soft edge under the status bar: rows of 1/4 keep, then of 1/2.
const TOP_EDGE_QUARTER_ROWS: u32 = 3;
const TOP_EDGE_HALF_ROWS: u32 = 3;
/// Rows of the 240 face's one-row progress: glyph, elapsed, bar, remaining.
const INLINE_PROGRESS_ROWS: u32 = 10;
/// The inline bar, below the row's top. The times are drawn at the top itself:
/// the font leaves one blank row above its digits.
const INLINE_BAR_DY: i32 = 4;
/// Gap between the inline bar and each time.
const INLINE_GAP: i32 = 6;
/// The wide face's progress strip: starts this far above the bar.
const COLUMN_PROGRESS_ABOVE_BAR: i32 = 6;
const COLUMN_PROGRESS_ROWS: u32 = 24;
const COLUMN_TIMES_BELOW_BAR: i32 = 6;
const SEED_PROGRESS_ART: u64 = 75;
const SEED_METER: u64 = 76;
const SEED_PROGRESS_INLINE: u64 = 77;

/// Darkens the no-art field's packed RGB565 pixels (never art: that goes
/// through the dithering compositor).
fn darken(row: &mut [u16], keep: Keep) {
    // Shift-and-mask on the packed pixel (design 3.2): the mask clears the bits
    // that leak across the channel boundaries.
    let mask = match keep {
        Keep::All => return,
        Keep::Half => 0x7BEF,
        Keep::Quarter => 0x39E7,
        Keep::Eighth => 0x18E3,
    };
    for p in row {
        *p = (*p >> keep.shift()) & mask;
    }
}

pub(super) fn cover_keep(y: u32, band_top: u32, dim_art: bool, top_band: bool) -> Keep {
    if top_band && y < IDLE_BAR_ROWS + TOP_EDGE_QUARTER_ROWS + TOP_EDGE_HALF_ROWS {
        if y < IDLE_BAR_ROWS {
            Keep::Eighth
        } else if y < IDLE_BAR_ROWS + TOP_EDGE_QUARTER_ROWS {
            Keep::Quarter
        } else {
            Keep::Half
        }
    } else if y < band_top {
        if dim_art {
            Keep::Half
        } else {
            Keep::All
        }
    } else if y < band_top + COVER_EDGE_HALF_ROWS {
        Keep::Half
    } else if y < band_top + COVER_EDGE_HALF_ROWS + COVER_EDGE_QUARTER_ROWS {
        Keep::Quarter
    } else {
        Keep::Eighth
    }
}

/// Where Split puts its title and artist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextBlock {
    /// Narrow face: one centred line each, under the art.
    Centred { title_y: i32, artist_y: i32 },
    /// Wide face: a wrapped column beside the art.
    Column { x: i32, y: i32 },
}

/// Every Split position for one panel size and the STATUS BAR / LEVEL METER
/// settings (design `.planning/design/2026-12-08-split-meter-impl.md` section
/// 3). Faces wider than 240 put the text beside the art.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SplitGeometry {
    /// The art rect.
    pub tile: Rectangle,
    /// The meter rows, tile-wide.
    pub meter: Option<Rectangle>,
    pub text: TextBlock,
    /// Damage rect of the progress row(s).
    pub progress: Rectangle,
    /// `> 1:23 ====---- -2:52` on one row, starting at `progress`'s top.
    pub progress_inline: bool,
    /// The status bar.
    pub bar: Option<Rectangle>,
}

impl SplitGeometry {
    #[must_use]
    pub(crate) fn of(w: u32, h: u32, bar: bool, meter: bool) -> Self {
        let wide = w > 240;
        let tile_top: i32 = if bar { 26 } else { 12 };
        let (side, text, progress_y): (u32, TextBlock, i32) = if wide {
            let side = if bar { 164 } else { 160 };
            let x = if bar { 192 } else { 188 };
            // The bar's own row, not the strip's.
            let bar_y = match (bar, meter) {
                (false, _) => 200,
                (true, false) => 206,
                (true, true) => 214,
            };
            (side, TextBlock::Column { x, y: tile_top }, bar_y)
        } else {
            let (side, title_y, row_y) = match (bar, meter) {
                (false, false) => (160, 180, 220),
                (false, true) => (148, 178, 218),
                (true, false) => (148, 182, 222),
                (true, true) => (136, 180, 220),
            };
            (side, TextBlock::Centred { title_y, artist_y: title_y + 19 }, row_y)
        };
        let tile_x = if wide { MARGIN } else { (w.saturating_sub(side) / 2) as i32 };
        let tile = Rectangle::new(Point::new(tile_x, tile_top), Size::new(side, side));
        let progress = if wide {
            Rectangle::new(Point::new(0, progress_y - COLUMN_PROGRESS_ABOVE_BAR), Size::new(w, COLUMN_PROGRESS_ROWS.min(h)))
        } else {
            Rectangle::new(Point::new(0, progress_y), Size::new(w, INLINE_PROGRESS_ROWS))
        };
        Self {
            tile,
            meter: meter.then(|| Rectangle::new(Point::new(tile_x, tile_top + side as i32 + 4), Size::new(side, METER_ROWS))),
            text,
            progress,
            progress_inline: !wide,
            bar: bar.then(|| bar_rect(w)),
        }
    }
}

/// What the inline progress row draws.
struct InlineProgress {
    bar_x: i32,
    bar_w: u32,
    fill: u32,
    elapsed: String,
    remaining: String,
    remaining_x: i32,
}

/// The pen advance, so the inline bar does not move when a digit's ink does.
fn advance_of(f: &FontRenderer, s: &str) -> i32 {
    f.get_rendered_dimensions(s, Point::zero(), VerticalPosition::Top).map_or(0, |d| d.advance.x)
}

fn raw(c: Rgb565) -> u16 {
    RawU16::from(c).into_inner()
}

impl IdleViewContent {
    /// First row of the Cover band for this LEVEL METER setting.
    fn cover_band_top(&self) -> u32 {
        if self.meter == LevelMeter::Off {
            COVER_BAND_TOP
        } else {
            COVER_METER_BAND_TOP
        }
    }

    /// Folds what the meter rows draw; constant wherever there is no meter.
    pub(super) fn meter_key(&self) -> PaintKey {
        let key = PaintKey::of(SEED_METER);
        match self.meter {
            LevelMeter::Live(channels) if self.layout != IdleLayout::Text => channels
                .iter()
                .fold(key.fold(1), |k, c| k.fold(u64::from(c.lit)).fold(c.hold.map_or(0, |h| u64::from(h) + 1))),
            _ => key.fold(0),
        }
    }

    /// This layout's meter rows on a `w`x`h` panel; `None` with LEVEL METER
    /// Off.
    fn meter_rect(&self, w: u32, h: u32) -> Option<Rectangle> {
        if self.meter == LevelMeter::Off {
            return None;
        }
        match self.layout {
            IdleLayout::Cover => Some(Rectangle::new(Point::new(MARGIN, COVER_METER_TOP as i32), Size::new(w.saturating_sub(2 * MARGIN as u32), METER_ROWS))),
            IdleLayout::Split => self.split_geometry(w, h).meter,
            IdleLayout::Text => None,
        }
    }

    /// The two meter rules over whatever background is already in place.
    fn meter_body(&self, fb: &mut FrameBuffer565, unlit: Rgb565) -> Result<(), Infallible> {
        let LevelMeter::Live(channels) = self.meter else { return Ok(()) };
        let Some(area) = self.meter_rect(fb.width(), fb.height()) else { return Ok(()) };
        let mut at = area.top_left;
        for c in channels {
            let rect = Rectangle::new(at, Size::new(area.size.width, METER_ROW_HEIGHT));
            draw_horizontal_dbfs_meter(fb, rect, i32::from(c.lit), c.hold.map(i32::from), unlit)?;
            at.y += METER_ROW_PITCH;
        }
        Ok(())
    }

    /// Meter key changed: its rows only, background first so a vanished meter
    /// leaves what was under it. Returns the damaged rows, full width.
    pub(super) fn render_meter_rows<'a>(&self, fb: &mut FrameBuffer565, art: Option<&IdleArt<'a>>, field: Option<&'a ArtField>) -> Result<Rectangle, Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let Some(area) = self.meter_rect(w, h) else { return Ok(Rectangle::zero()) };
        let top = area.top_left.y as u32;
        let art = self.usable(art, w, h, field);
        if self.layout == IdleLayout::Cover {
            self.cover_rows(fb, art.as_ref(), top, top + area.size.height);
        } else {
            self.split_background(fb, art.as_ref(), area)?;
        }
        self.meter_body(fb, unlit_of(art.as_ref()))?;
        Ok(Rectangle::new(Point::new(0, area.top_left.y), Size::new(w, area.size.height)))
    }

    /// Where this layout puts art on a `w`x`h` panel.
    fn art_placement(&self, w: u32, h: u32) -> Option<ArtPlacement> {
        match self.layout {
            IdleLayout::Cover => Some(ArtPlacement { x: 0, y: 0, w, h, keep: KeepProfile::Cover { dim: !self.playing, band_top: self.cover_band_top(), top_band: self.bar.is_some() }, frame: TileFrame::SQUARE }),
            IdleLayout::Split => {
                let tile = self.split_geometry(w, h).tile;
                Some(ArtPlacement { x: tile.top_left.x as u32, y: tile.top_left.y as u32, w: tile.size.width, h: tile.size.height, keep: KeepProfile::Full, frame: TileFrame::SQUARE })
            }
            IdleLayout::Text => None,
        }
    }

    /// The art, if it can be drawn in this layout at this panel size. Split
    /// takes `field` as its backdrop.
    fn usable<'a>(&self, art: Option<&IdleArt<'a>>, w: u32, h: u32, field: Option<&'a ArtField>) -> Option<ArtLayer<'a>> {
        let layer = ArtLayer::new(self.art_placement(w, h)?, art?)?;
        Some(layer.with_backdrop(field.filter(|_| self.layout == IdleLayout::Split)))
    }

    /// The image a blurred field belongs behind in this frame: Split's, when
    /// it can be drawn.
    #[must_use]
    pub(crate) fn field_source<'b, 'a>(&self, w: u32, h: u32, art: Option<&'b IdleArt<'a>>) -> Option<&'b IdleArt<'a>> {
        art.filter(|a| self.layout == IdleLayout::Split && self.usable(Some(a), w, h, None).is_some())
    }

    /// The layer a blit-time compositor must lay under this frame's key
    /// pixels; `None` when the framebuffer is already complete.
    #[must_use]
    pub fn art_layer<'a>(&self, w: u32, h: u32, art: Option<&IdleArt<'a>>) -> Option<ArtLayer<'a>> {
        self.usable(art, w, h, None).filter(|_| self.art666)
    }

    pub(super) fn art_keys<'a>(&self, w: u32, h: u32, art: Option<&IdleArt<'a>>, field: Option<&'a ArtField>) -> IdleKeys {
        let layer = self.usable(art, w, h, field);
        let usable = layer.is_some();
        let generation = art.filter(|_| usable).map_or(0, |a| u64::from(a.generation) + 1);
        let layout = u64::from(self.layout == IdleLayout::Cover);
        let mut art_key = PaintKey::of(SEED_ART).fold(1 + layout).fold(u64::from(w)).fold(u64::from(h)).fold(generation).fold(u64::from(self.track_id));
        art_key = art_key.fold(u64::from(usable && self.art666));
        // The bar moves Split's tile and darkens Cover's top rows.
        art_key = art_key.fold(u64::from(self.bar.is_some()));
        if self.layout == IdleLayout::Cover {
            // Paused dims the whole cover; Split's art never changes with state.
            art_key = art_key.fold(u64::from(self.playing)).fold(u64::from(self.cover_band_top()));
        } else {
            // Split paints text and art in one pass; fold the text into the art
            // key. LEVEL METER moves the tile and the text.
            art_key = art_key.fold_key(self.band_key(w, h)).fold(u64::from(self.meter != LevelMeter::Off));
            if let Some(field) = layer.and_then(|l| l.backdrop()) {
                art_key = art_key.fold_key(field.key());
            }
        }
        IdleKeys {
            art: art_key,
            band: self.band_key(w, h),
            progress: PaintKey::of(SEED_PROGRESS_ART).fold_key(self.art_progress_key(w, h)),
            meter: self.meter_key(),
            bar: self.bar_key(),
        }
    }

    fn band_key(&self, w: u32, h: u32) -> PaintKey {
        PaintKey::of(SEED_BAND).fold_key(self.static_key(w, h))
    }

    pub(super) fn art_progress_rect(&self, w: u32, h: u32) -> Rectangle {
        match self.layout {
            IdleLayout::Split => self.split_geometry(w, h).progress,
            _ => Rectangle::new(Point::new(0, COVER_PROGRESS_TOP as i32), Size::new(w, COVER_PROGRESS_ROWS)),
        }
    }

    /// Folds what the progress rows draw. The inline bar is narrower than the
    /// other layouts', so its fill moves at different instants.
    fn art_progress_key(&self, w: u32, h: u32) -> PaintKey {
        if self.layout != IdleLayout::Split || !self.split_geometry(w, h).progress_inline {
            return self.progress_key(w, h);
        }
        let key = PaintKey::of(SEED_PROGRESS_INLINE).fold(u64::from(w)).fold(u64::from(h)).fold(u64::from(self.playing));
        match self.inline_progress(w) {
            None => key.fold(0),
            Some(p) => key.fold(1).fold(u64::from(p.bar_w)).fold(u64::from(p.fill)).fold_str(&p.elapsed).fold_str(&p.remaining),
        }
    }

    fn split_geometry(&self, w: u32, h: u32) -> SplitGeometry {
        SplitGeometry::of(w, h, self.bar.is_some(), self.meter != LevelMeter::Off)
    }

    /// The status bar's ink, over its own plain fill where there is no art.
    pub(super) fn bar_body(&self, fb: &mut FrameBuffer565, has_art: bool) -> Result<(), Infallible> {
        let Some(bar) = &self.bar else { return Ok(()) };
        if !has_art {
            plain_background(fb)?;
        }
        bar.draw(fb)
    }

    /// Bar key changed: its rows only. Returns the damaged rows.
    pub(super) fn render_bar_rows<'a>(&self, fb: &mut FrameBuffer565, art: Option<&IdleArt<'a>>, field: Option<&'a ArtField>) -> Result<Rectangle, Infallible> {
        if self.bar.is_none() {
            return Ok(Rectangle::zero());
        }
        let (w, h) = (fb.width(), fb.height());
        let area = bar_rect(w);
        let art = self.usable(art, w, h, field);
        if art.is_some() {
            if self.layout == IdleLayout::Cover {
                self.cover_rows(fb, art.as_ref(), 0, IDLE_BAR_ROWS);
            } else {
                self.split_background(fb, art.as_ref(), area)?;
            }
        }
        self.bar_body(fb, art.is_some())?;
        Ok(area)
    }

    fn inline_progress(&self, w: u32) -> Option<InlineProgress> {
        let (_, elapsed, remaining) = self.progress_drawn(w)?;
        let (pos, dur) = self.progress?;
        let f = font::hint();
        let bar_x = BAR_X + advance_of(&f, &elapsed) + INLINE_GAP;
        let remaining_x = w as i32 - MARGIN - advance_of(&f, &remaining);
        let bar_w = (remaining_x - INLINE_GAP - bar_x).max(0) as u32;
        let fill = (u64::from(pos.min(dur)) * u64::from(bar_w) / u64::from(dur)) as u32;
        Some(InlineProgress { bar_x, bar_w, fill, elapsed, remaining, remaining_x })
    }

    // ------------------------------------------------------------ full

    pub(super) fn render_art_full<'a>(&self, fb: &mut FrameBuffer565, art: Option<&IdleArt<'a>>, field: Option<&'a ArtField>) -> Result<(), Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let art = self.usable(art, w, h, field);
        match self.layout {
            IdleLayout::Cover => {
                self.cover_rows(fb, art.as_ref(), 0, h);
                if art.is_none() {
                    let s = 80i32;
                    draw_note(fb, Point::new((w as i32 - s) / 2, (self.cover_band_top() as i32 - s) / 2), s)?;
                }
                self.meter_body(fb, palette::DIVIDER)?;
                self.cover_text(fb)?;
                self.cover_progress_body(fb)?;
                self.bar_body(fb, art.is_some())?;
            }
            _ => self.split_full(fb, art.as_ref())?,
        }
        Ok(())
    }

    /// Fills rows `y0..y1` with the Cover background: the art (composed, or
    /// keyed for an 18-bit panel) or the darkened SURFACE field.
    fn cover_rows(&self, fb: &mut FrameBuffer565, art: Option<&ArtLayer<'_>>, y0: u32, y1: u32) {
        let (width, y1) = (fb.width(), y1.min(fb.height()));
        let w = width as usize;
        let px = fb.as_raw_u16_mut();
        match art {
            Some(_) if self.art666 => px[y0 as usize * w..y1 as usize * w].fill(ART_KEY),
            Some(a) => a.compose_565(px, width, y0, y1),
            None => {
                let field = raw(palette::SURFACE);
                let dim = !self.playing;
                for y in y0..y1 {
                    let row = &mut px[y as usize * w..(y as usize + 1) * w];
                    row.fill(field);
                    darken(row, cover_keep(y, self.cover_band_top(), dim, false));
                }
            }
        }
    }

    fn cover_text(&self, fb: &mut FrameBuffer565) -> Result<(), Infallible> {
        let w = fb.width();
        let budget = w.saturating_sub(2 * MARGIN as u32);
        let color = if self.playing { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
        let title = truncate_to_width(&font::name(), &self.title, budget);
        let _ = font::name().render_aligned(
            title.as_str(),
            Point::new(MARGIN, COVER_TITLE_Y),
            VerticalPosition::Top,
            HorizontalAlignment::Left,
            FontColor::Transparent(color),
            fb,
        );
        let mut artist_budget = budget;
        if self.shows_muted_label() {
            let label = font::label();
            let lw = width_of(&label, "MUTED");
            artist_budget = budget.saturating_sub(lw + 8);
            let _ = label.render_aligned(
                "MUTED",
                Point::new(w as i32 - MARGIN, COVER_ARTIST_Y + 2),
                VerticalPosition::Top,
                HorizontalAlignment::Right,
                FontColor::Transparent(palette::STATUS_WARNING),
                fb,
            );
        }
        if let Some(artist) = &self.artist {
            let artist = truncate_to_width(&font::username(), artist, artist_budget);
            let _ = font::username().render_aligned(
                artist.as_str(),
                Point::new(MARGIN, COVER_ARTIST_Y),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(palette::TEXT_SECONDARY),
                fb,
            );
        }
        Ok(())
    }

    /// The play / pause mark at the left margin.
    fn state_glyph(&self, fb: &mut FrameBuffer565, glyph_y: i32) -> Result<(), Infallible> {
        let color = if self.playing { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
        let glyph = Point::new(MARGIN, glyph_y);
        if self.playing {
            Triangle::new(glyph, glyph + Point::new(0, 8), glyph + Point::new(7, 4)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
        } else {
            Rectangle::new(glyph, Size::new(3, 9)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
            Rectangle::new(glyph + Point::new(5, 0), Size::new(3, 9)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
        }
        Ok(())
    }

    /// Glyph, bar and times over whatever background is already in place.
    fn progress_foreground(&self, fb: &mut FrameBuffer565, glyph_y: i32, bar_y: i32, times_y: i32, track: Rgb565) -> Result<(), Infallible> {
        let w = fb.width();
        let color = if self.playing { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
        self.state_glyph(fb, glyph_y)?;
        if let Some((fill, elapsed, remaining)) = self.progress_drawn(w) {
            let bar = Rectangle::new(Point::new(BAR_X, bar_y), Size::new(bar_width(w), BAR_HEIGHT));
            bar.into_styled(PrimitiveStyle::with_fill(track)).draw(fb)?;
            if fill > 0 {
                Rectangle::new(bar.top_left, Size::new(fill, BAR_HEIGHT)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
            }
            let f = font::hint();
            let _ = f.render_aligned(
                elapsed.as_str(),
                Point::new(BAR_X, times_y),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(palette::TEXT_SECONDARY),
                fb,
            );
            let _ = f.render_aligned(
                remaining.as_str(),
                Point::new(w as i32 - MARGIN, times_y),
                VerticalPosition::Top,
                HorizontalAlignment::Right,
                FontColor::Transparent(palette::TEXT_SECONDARY),
                fb,
            );
        }
        Ok(())
    }

    /// The one-row form of [`Self::progress_foreground`], `y` its top row.
    fn inline_progress_foreground(&self, fb: &mut FrameBuffer565, y: i32, track: Rgb565) -> Result<(), Infallible> {
        let color = if self.playing { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
        self.state_glyph(fb, y)?;
        let Some(p) = self.inline_progress(fb.width()) else { return Ok(()) };
        let bar = Rectangle::new(Point::new(p.bar_x, y + INLINE_BAR_DY), Size::new(p.bar_w, BAR_HEIGHT));
        bar.into_styled(PrimitiveStyle::with_fill(track)).draw(fb)?;
        if p.fill > 0 {
            Rectangle::new(bar.top_left, Size::new(p.fill, BAR_HEIGHT)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
        }
        for (text, x) in [(&p.elapsed, BAR_X), (&p.remaining, p.remaining_x)] {
            let _ = font::hint().render_aligned(
                text.as_str(),
                Point::new(x, y),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(palette::TEXT_SECONDARY),
                fb,
            );
        }
        Ok(())
    }

    fn cover_progress_body(&self, fb: &mut FrameBuffer565) -> Result<(), Infallible> {
        self.progress_foreground(fb, COVER_BAR_Y - 3, COVER_BAR_Y, COVER_TIMES_Y, palette::DIVIDER)
    }

    /// Band key changed, art did not: the band rows only, re-read from the art.
    pub(super) fn render_cover_band(&self, fb: &mut FrameBuffer565, art: Option<&IdleArt<'_>>) -> Result<Rectangle, Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let art = self.usable(art, w, h, None);
        let top = self.cover_band_top();
        self.cover_rows(fb, art.as_ref(), top, h);
        self.meter_body(fb, palette::DIVIDER)?;
        self.cover_text(fb)?;
        self.cover_progress_body(fb)?;
        Ok(Rectangle::new(Point::new(0, top as i32), Size::new(w, h - top)))
    }

    // -------------------------------------------------------- progress

    pub(super) fn render_art_progress<'a>(&self, fb: &mut FrameBuffer565, art: Option<&IdleArt<'a>>, field: Option<&'a ArtField>) -> Result<(), Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let art = self.usable(art, w, h, field);
        if self.layout == IdleLayout::Cover {
            self.cover_rows(fb, art.as_ref(), COVER_PROGRESS_TOP, COVER_PROGRESS_TOP + COVER_PROGRESS_ROWS);
            self.cover_progress_body(fb)
        } else {
            let geometry = self.split_geometry(w, h);
            self.split_background(fb, art.as_ref(), geometry.progress)?;
            self.split_progress_body(fb, &geometry, unlit_of(art.as_ref()))
        }
    }

    fn split_progress_body(&self, fb: &mut FrameBuffer565, geometry: &SplitGeometry, track: Rgb565) -> Result<(), Infallible> {
        let top = geometry.progress.top_left.y;
        if geometry.progress_inline {
            self.inline_progress_foreground(fb, top, track)
        } else {
            let bar_y = top + COLUMN_PROGRESS_ABOVE_BAR;
            self.progress_foreground(fb, bar_y - 3, bar_y, bar_y + COLUMN_TIMES_BELOW_BAR, track)
        }
    }

    // ----------------------------------------------------------- split

    /// Clears `area` (outside the tile) to Split's background: the field of a
    /// layer with a backdrop (keyed for an 18-bit panel, composed otherwise),
    /// else the flat BACKGROUND.
    fn split_background(&self, fb: &mut FrameBuffer565, art: Option<&ArtLayer<'_>>, area: Rectangle) -> Result<(), Infallible> {
        let Some(layer) = art.filter(|a| a.backdrop().is_some()) else {
            Canvas::flat(fb, |c| c.clear(area));
            return Ok(());
        };
        area.into_styled(PrimitiveStyle::with_fill(Rgb565::from(RawU16::new(ART_KEY)))).draw(fb)?;
        if !self.art666 {
            let (w, top) = (fb.width(), area.top_left.y as u32);
            layer.compose_565(fb.as_raw_u16_mut(), w, top, top + area.size.height);
        }
        Ok(())
    }

    fn split_full(&self, fb: &mut FrameBuffer565, art: Option<&ArtLayer<'_>>) -> Result<(), Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let geometry = self.split_geometry(w, h);
        let tile = geometry.tile;
        let (art_x, art_y, side) = (tile.top_left.x as usize, tile.top_left.y as u32, tile.size.width);
        // With a backdrop this composes the tile as well as the field.
        self.split_background(fb, art, Rectangle::new(Point::zero(), Size::new(w, h)))?;
        match art {
            Some(a) if !self.art666 => {
                if a.backdrop().is_none() {
                    a.compose_565(fb.as_raw_u16_mut(), w, art_y, art_y + side);
                }
            }
            _ => {
                let fill = if art.is_some() { ART_KEY } else { raw(palette::SURFACE) };
                let px = fb.as_raw_u16_mut();
                for r in 0..side as usize {
                    let at = (art_y as usize + r) * w as usize + art_x;
                    px[at..at + side as usize].fill(fill);
                }
            }
        }
        if art.is_none() {
            let inset = (side as i32 - 64) / 2;
            draw_note(fb, tile.top_left + Point::new(inset, inset), 64)?;
        }
        let color = if self.playing { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
        match geometry.text {
            TextBlock::Column { x, mut y } => {
                let budget = (w as i32 - x - MARGIN).max(0) as u32;
                let tf = font::name();
                for line in wrap(&tf, &self.title, budget, 4) {
                    let _ = tf.render_aligned(line.as_str(), Point::new(x, y), VerticalPosition::Top, HorizontalAlignment::Left, FontColor::Transparent(color), fb);
                    y += line_pitch(&tf);
                }
                if let Some(artist) = &self.artist {
                    let af = font::username();
                    y += 8;
                    for line in wrap(&af, artist, budget, 2) {
                        let _ = af.render_aligned(
                            line.as_str(),
                            Point::new(x, y),
                            VerticalPosition::Top,
                            HorizontalAlignment::Left,
                            FontColor::Transparent(palette::TEXT_SECONDARY),
                            fb,
                        );
                        y += line_pitch(&af);
                    }
                }
                self.split_muted(fb, w as i32 - MARGIN, (art_y + side) as i32 - 10, HorizontalAlignment::Right)?;
            }
            TextBlock::Centred { title_y, artist_y } => {
                let budget = w.saturating_sub(2 * MARGIN as u32);
                let title: String = truncate_to_width(&font::name(), &self.title, budget);
                let _ = font::name().render_aligned(
                    title.as_str(),
                    Point::new(w as i32 / 2, title_y),
                    VerticalPosition::Top,
                    HorizontalAlignment::Center,
                    FontColor::Transparent(color),
                    fb,
                );
                if let Some(artist) = &self.artist {
                    let artist = truncate_to_width(&font::username(), artist, budget);
                    let _ = font::username().render_aligned(
                        artist.as_str(),
                        Point::new(w as i32 / 2, artist_y),
                        VerticalPosition::Top,
                        HorizontalAlignment::Center,
                        FontColor::Transparent(palette::TEXT_SECONDARY),
                        fb,
                    );
                }
                self.split_muted(fb, w as i32 - MARGIN, 4, HorizontalAlignment::Right)?;
            }
        }
        let unlit = unlit_of(art);
        self.bar_body(fb, art.is_some())?;
        self.meter_body(fb, unlit)?;
        self.split_progress_body(fb, &geometry, unlit)
    }

    fn split_muted(&self, fb: &mut FrameBuffer565, x: i32, y: i32, align: HorizontalAlignment) -> Result<(), Infallible> {
        if self.shows_muted_label() {
            let _ = font::label().render_aligned("MUTED", Point::new(x, y), VerticalPosition::Top, align, FontColor::Transparent(palette::STATUS_WARNING), fb);
        }
        Ok(())
    }
}

/// What unlit meter segments and the progress track draw in over this layer.
fn unlit_of(art: Option<&ArtLayer<'_>>) -> Rgb565 {
    art.and_then(ArtLayer::backdrop).map_or(palette::DIVIDER, ArtField::unlit)
}

/// A dim eighth-note glyph in an `s`x`s` box (the "no art yet" mark).
fn draw_note(fb: &mut FrameBuffer565, origin: Point, s: i32) -> Result<(), Infallible> {
    let style = PrimitiveStyle::with_fill(palette::DIVIDER);
    let head = (s * 3 / 10).max(2);
    let head_left = s * 15 / 100;
    let head_top = s * 62 / 100;
    Circle::new(origin + Point::new(head_left, head_top), head as u32).into_styled(style).draw(fb)?;
    let stem_w = (s / 12).max(2);
    let stem_right = head_left + head;
    let stem_top = s / 10;
    Rectangle::new(origin + Point::new(stem_right - stem_w, stem_top), Size::new(stem_w as u32, (head_top + head / 2 - stem_top) as u32)).into_styled(style).draw(fb)?;
    Triangle::new(
        origin + Point::new(stem_right, stem_top),
        origin + Point::new(s * 80 / 100, s * 35 / 100),
        origin + Point::new(stem_right, s * 42 / 100),
    )
    .into_styled(style)
    .draw(fb)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::art_layer::ArtPixels;
    use crate::render::idle_view::MeterChannel;
    use alloc::vec;
    use alloc::vec::Vec;

    /// The compositor's 565 output for the whole cover.
    fn composed(a: &IdleArt<'_>, playing: bool) -> Vec<u16> {
        let (w, h) = (u32::from(a.w), u32::from(a.h));
        let mut out = vec![0u16; (w * h) as usize];
        content(IdleLayout::Cover, playing).usable(Some(a), w, h, None).unwrap().compose_565(&mut out, w, 0, h);
        out
    }

    fn art_px(w: u32, h: u32) -> Vec<u16> {
        (0..w * h).map(|i| (((i % w) * 31 / w) << 11 | ((i / w) * 63 / h) << 5 | ((i % w + i / w) & 31)) as u16 | 0x0841).collect()
    }

    fn content(layout: IdleLayout, playing: bool) -> IdleViewContent {
        IdleViewContent {
            layout,
            track_id: 1,
            title: "Everything In Its Right Place".into(),
            artist: Some("Radiohead".into()),
            playing,
            muted: false,
            progress: Some((83_000, 255_000)),
            art666: false,
            meter: LevelMeter::Off,
            bar: None,
        }
    }

    fn art(px: &[u16], w: u16, h: u16, generation: u32) -> IdleArt<'_> {
        IdleArt { pixels: ArtPixels::Rgb565(px), w, h, generation }
    }

    #[test]
    fn cover_keys_split_into_art_band_and_progress() {
        let px = art_px(240, 240);
        let a = art(&px, 240, 240, 4);
        let c = content(IdleLayout::Cover, true);
        let k = c.keys(240, 240, Some(&a), None);
        // New image: art key only.
        let k2 = c.keys(240, 240, Some(&art(&px, 240, 240, 5)), None);
        assert_ne!(k.art, k2.art);
        assert_eq!(k.band, k2.band);
        // Title change: band key, not art.
        let mut t = c.clone();
        t.title = "Idioteque".into();
        let k3 = t.keys(240, 240, Some(&a), None);
        assert_eq!((k.art, k.band == k3.band), (k3.art, false));
        // Progress only.
        let mut p = c.clone();
        p.progress = Some((130_000, 255_000));
        let k4 = p.keys(240, 240, Some(&a), None);
        assert_eq!((k.art, k.band), (k4.art, k4.band));
        assert_ne!(k.progress, k4.progress);
        // Pause dims the art: art key moves.
        assert_ne!(k.art, content(IdleLayout::Cover, false).keys(240, 240, Some(&a), None).art);
        // Art vs no art differ; a wrong-size image counts as none.
        let none = c.keys(240, 240, None, None);
        assert_ne!(k.art, none.art);
        let bad = art(&px[..160 * 160], 160, 160, 4);
        assert_eq!(c.keys(240, 240, Some(&bad), None).art, none.art);
    }

    #[test]
    fn cover_paints_art_dims_the_band_and_repaints_only_what_changed() {
        let px = art_px(240, 240);
        let a = art(&px, 240, 240, 1);
        let mut fb = FrameBuffer565::new(240, 240);
        let c = content(IdleLayout::Cover, true);
        let (keys, dmg) = c.render(&mut fb, Some(&a), None).unwrap();
        assert_eq!((dmg.top_left, dmg.size), (Point::zero(), Size::new(240, 240)));
        let at = |fb: &FrameBuffer565, x: usize, y: usize| fb.as_raw_u16()[y * 240 + x];
        assert_eq!(at(&fb, 200, 100), px[100 * 240 + 200], "art above the band is untouched");
        let want = composed(&a, true);
        for (x, y) in [(200, 156), (200, 160), (235, 200)] {
            assert_eq!(at(&fb, x, y), want[y * 240 + x], "darkened band at {x},{y}");
        }
        assert_ne!(at(&fb, 235, 200), px[200 * 240 + 235]);

        // Nothing changed: zero damage.
        let (_, dmg) = c.render(&mut fb, Some(&a), Some(keys)).unwrap();
        assert_eq!(dmg.size, Size::zero());

        // Progress tick: exactly rows 211..234, nothing else moves.
        let before = fb.as_raw_u16().to_vec();
        let mut p = c.clone();
        p.progress = Some((130_000, 255_000));
        let (keys2, dmg) = p.render(&mut fb, Some(&a), Some(keys)).unwrap();
        assert_eq!((dmg.top_left.y, dmg.size.height, dmg.size.width), (211, 23, 240));
        let mut changed = 0;
        for (i, (b, n)) in before.iter().zip(fb.as_raw_u16()).enumerate() {
            if b != n {
                changed += 1;
                assert!((211..234).contains(&(i / 240)), "pixel row {} changed outside the progress rect", i / 240);
            }
        }
        assert!(changed > 0);

        // Title change: band rows only (156..), art rows untouched.
        let before = fb.as_raw_u16().to_vec();
        let mut t = p.clone();
        t.title = "Idioteque".into();
        let (_, dmg) = t.render(&mut fb, Some(&a), Some(keys2)).unwrap();
        assert_eq!((dmg.top_left.y, dmg.size.height), (156, 84));
        assert!(before[..156 * 240] == fb.as_raw_u16()[..156 * 240]);
        assert!(before[156 * 240..] != fb.as_raw_u16()[156 * 240..]);
    }

    #[test]
    fn paused_cover_dims_the_art_to_half_but_not_the_band() {
        let px = art_px(240, 240);
        let a = art(&px, 240, 240, 1);
        let mut fb = FrameBuffer565::new(240, 240);
        let mut playing = FrameBuffer565::new(240, 240);
        content(IdleLayout::Cover, false).render(&mut fb, Some(&a), None).unwrap();
        content(IdleLayout::Cover, true).render(&mut playing, Some(&a), None).unwrap();
        assert_eq!(fb.as_raw_u16()[100 * 240..101 * 240], composed(&a, false)[100 * 240..101 * 240]);
        assert!(fb.as_raw_u16()[100 * 240..101 * 240] != px[100 * 240..101 * 240]);
        assert_eq!(fb.as_raw_u16()[235 + 200 * 240], playing.as_raw_u16()[235 + 200 * 240]);
    }

    #[test]
    fn missing_loading_or_failed_art_draws_the_field_and_note_and_keeps_the_band() {
        let mut fb = FrameBuffer565::new(240, 240);
        content(IdleLayout::Cover, true).render(&mut fb, None, None).unwrap();
        let raw_surface = raw(palette::SURFACE);
        assert_eq!(fb.as_raw_u16()[5 * 240 + 5], raw_surface);
        assert!(fb.as_raw_u16()[..156 * 240].iter().any(|&p| p == raw(palette::DIVIDER)), "note glyph drawn");
        assert_eq!(fb.as_raw_u16()[200 * 240 + 235], (raw_surface >> 3) & 0x18E3, "band over the field");
        // Wrong-size art is the same picture as no art.
        let px = art_px(160, 160);
        let mut fb2 = FrameBuffer565::new(240, 240);
        content(IdleLayout::Cover, true).render(&mut fb2, Some(&art(&px, 160, 160, 3)), None).unwrap();
        assert!(fb.as_raw_u16() == fb2.as_raw_u16());
    }

    #[test]
    fn split_places_the_tile_per_face_and_repaints_the_strip_under_it() {
        for (w, tile_x, strip_top, strip_rows) in [(240u32, 40usize, 220i32, 10u32), (320, 12, 194, 24)] {
            let px = art_px(160, 160);
            let a = art(&px, 160, 160, 1);
            let mut fb = FrameBuffer565::new(w, 240);
            let c = content(IdleLayout::Split, true);
            let (keys, _) = c.render(&mut fb, Some(&a), None).unwrap();
            let at = |x: usize, y: usize| fb.as_raw_u16()[y * w as usize + x];
            assert_eq!(at(tile_x, 12), px[0]);
            assert_eq!(at(tile_x + 159, 171), px[160 * 160 - 1]);
            assert_eq!(at(tile_x + 160 - 4, 100) == raw(palette::BACKGROUND), false, "inside the tile");
            assert_eq!(at(tile_x - 2, 100), raw(palette::BACKGROUND), "outside the tile");
            let before = fb.as_raw_u16().to_vec();
            let mut p = c.clone();
            p.progress = Some((130_000, 255_000));
            let (_, dmg) = p.render(&mut fb, Some(&a), Some(keys)).unwrap();
            assert_eq!((dmg.top_left.y, dmg.size.height), (strip_top, strip_rows), "{w}");
            for (i, (b, n)) in before.iter().zip(fb.as_raw_u16()).enumerate() {
                let row = (i / w as usize) as i32;
                assert!(b == n || (strip_top..strip_top + strip_rows as i32).contains(&row), "{w}: row {row} changed outside the strip");
            }
        }
    }

    #[test]
    fn split_geometry_pins_every_row_of_the_design_table() {
        // (w, bar, meter, tile side/x/y, meter top, title y or column x, progress top)
        let table: [(u32, bool, bool, u32, i32, i32, Option<i32>, i32, i32); 8] = [
            (240, false, false, 160, 40, 12, None, 180, 220),
            (240, false, true, 148, 46, 12, Some(164), 178, 218),
            (240, true, false, 148, 46, 26, None, 182, 222),
            (240, true, true, 136, 52, 26, Some(166), 180, 220),
            (320, false, false, 160, 12, 12, None, 188, 194),
            (320, false, true, 160, 12, 12, Some(176), 188, 194),
            (320, true, false, 164, 12, 26, None, 192, 200),
            (320, true, true, 164, 12, 26, Some(194), 192, 208),
        ];
        for (w, bar, meter, side, x, y, meter_top, text, progress_top) in table {
            let g = SplitGeometry::of(w, 240, bar, meter);
            let row = (w, bar, meter);
            assert_eq!(g.tile, Rectangle::new(Point::new(x, y), Size::new(side, side)), "{row:?}");
            assert_eq!(g.meter, meter_top.map(|t| Rectangle::new(Point::new(x, t), Size::new(side, 7))), "{row:?}");
            let wide = w > 240;
            let want_text = if wide { TextBlock::Column { x: text, y } } else { TextBlock::Centred { title_y: text, artist_y: text + 19 } };
            assert_eq!(g.text, want_text, "{row:?}");
            let rows = if wide { 24 } else { 10 };
            assert_eq!(g.progress, Rectangle::new(Point::new(0, progress_top), Size::new(w, rows)), "{row:?}");
            assert_eq!(g.progress_inline, !wide, "{row:?}");
            assert_eq!(g.bar, bar.then(|| Rectangle::new(Point::zero(), Size::new(w, 20))), "{row:?}");
            // The blocks stack without touching and stay 8 rows off the edges.
            let end = |r: Rectangle| r.top_left.y + r.size.height as i32;
            assert!(g.tile.top_left.y >= g.bar.map_or(8, |b| end(b) + 6), "{row:?}");
            assert!(g.meter.map_or(end(g.tile), end) < progress_top, "{row:?}");
            // The wide strip's last rows are blank: its times end 15 rows in.
            let ink_end = if wide { progress_top + 6 + 6 + 9 } else { end(g.progress) };
            assert!(ink_end <= 232, "{row:?}");
        }
    }

    #[test]
    fn split_ink_stays_eight_pixels_off_every_edge_on_both_faces() {
        let live = LevelMeter::Live([MeterChannel { lit: 32, hold: Some(31) }; 2]);
        for w in [240u32, 320] {
            for (playing, meter) in [(true, LevelMeter::Off), (false, LevelMeter::Off), (true, live)] {
                let mut c = content(IdleLayout::Split, playing);
                c.meter = meter;
                c.title = "A very long title that cannot possibly fit on one line of this panel".into();
                c.progress = Some((3_599_000, 7_200_000));
                let mut fb = FrameBuffer565::new(w, 240);
                c.render(&mut fb, None, None).unwrap();
                let bg = raw(palette::BACKGROUND);
                for (i, &p) in fb.as_raw_u16().iter().enumerate() {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    assert!(p == bg || ((8..w - 8).contains(&x) && (8..232).contains(&y)), "{w}: ink at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn switching_the_meter_repaints_a_split_frame_even_without_art() {
        let mut c = content(IdleLayout::Split, true);
        let mut fb = FrameBuffer565::new(240, 240);
        let (keys, _) = c.render(&mut fb, None, None).unwrap();
        c.meter = LevelMeter::Hidden;
        let (_, dmg) = c.render(&mut fb, None, Some(keys)).unwrap();
        assert_eq!(dmg.size, Size::new(240, 240));
    }

    #[test]
    fn the_240_progress_is_one_row_with_the_bar_between_the_times() {
        let c = content(IdleLayout::Split, true);
        let mut fb = FrameBuffer565::new(240, 240);
        c.render(&mut fb, None, None).unwrap();
        let bg = raw(palette::BACKGROUND);
        let inked = |y: usize| fb.as_raw_u16()[y * 240..(y + 1) * 240].iter().any(|&p| p != bg);
        assert!(inked(220) && inked(228), "glyph spans the row");
        assert!((229..240).all(|y| !inked(y)), "11 clear rows at the bottom");
        let p = c.inline_progress(240).unwrap();
        assert!(p.bar_w >= 140, "bar {}", p.bar_w);
        let at = |x: i32| fb.as_raw_u16()[224 * 240 + x as usize];
        assert_eq!(at(p.bar_x), raw(palette::TEXT_PRIMARY), "filled start");
        assert_eq!(at(p.bar_x + p.bar_w as i32 - 1), raw(palette::DIVIDER), "track end");
        assert_eq!((at(p.bar_x - 1), at(p.bar_x + p.bar_w as i32)), (bg, bg));
    }

    #[test]
    fn the_inline_progress_key_follows_the_inline_bar() {
        let mut c = content(IdleLayout::Split, true);
        let mut prev: Option<(IdleKeys, Vec<u16>)> = None;
        // A long track, sampled finely: pixel steps fall inside one second.
        for pos in (100_000..140_000).step_by(100) {
            c.progress = Some((pos, 251_000));
            let mut fb = FrameBuffer565::new(240, 240);
            let (keys, _) = c.render(&mut fb, None, None).unwrap();
            if let Some((k, px)) = &prev {
                assert_eq!(k.progress == keys.progress, px[..] == *fb.as_raw_u16(), "at {pos}");
            }
            prev = Some((keys, fb.as_raw_u16().to_vec()));
        }
    }

    #[test]
    fn cover_on_the_320_face_uses_a_320_wide_image_and_a_wider_text_budget() {
        let px = art_px(320, 240);
        let a = art(&px, 320, 240, 1);
        let mut fb = FrameBuffer565::new(320, 240);
        let c = content(IdleLayout::Cover, true);
        c.render(&mut fb, Some(&a), None).unwrap();
        assert_eq!(fb.as_raw_u16()[100 * 320 + 310], px[100 * 320 + 310]);
        // A 240x240 image on the 320 face is the wrong size: placeholder.
        let small = art_px(240, 240);
        let mut fb2 = FrameBuffer565::new(320, 240);
        c.render(&mut fb2, Some(&art(&small, 240, 240, 1)), None).unwrap();
        assert_eq!(fb2.as_raw_u16()[5 * 320 + 5], raw(palette::SURFACE));
        assert_eq!(c.art_progress_rect(320, 240).size, Size::new(320, 23));
    }

    #[test]
    fn an_18_bit_panel_gets_the_key_colour_and_a_layer_and_ui_on_top() {
        for layout in [IdleLayout::Cover, IdleLayout::Split] {
            for w in [240u32, 320] {
                let (aw, ah) = if layout == IdleLayout::Cover { (w, 240) } else { (160, 160) };
                let px = art_px(aw, ah);
                let a = art(&px, aw as u16, ah as u16, 1);
                let mut c = content(layout, true);
                c.muted = true;
                let mut plain = FrameBuffer565::new(w, 240);
                let (plain_keys, _) = c.render(&mut plain, Some(&a), None).unwrap();
                assert!(c.art_layer(w, 240, Some(&a)).is_none(), "off by default");
                assert!(!plain.as_raw_u16().contains(&ART_KEY));

                c.art666 = true;
                let mut keyed = FrameBuffer565::new(w, 240);
                let (_, dmg) = c.render(&mut keyed, Some(&a), Some(plain_keys)).unwrap();
                assert_eq!(dmg.size, Size::new(w, 240), "switching the capability repaints everything");
                let p = c.art_layer(w, 240, Some(&a)).expect("layer").placement();
                let inside = |i: usize| {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    x >= p.x && x < p.x + p.w && y >= p.y && y < p.y + p.h
                };
                let mut keys = 0;
                for (i, (&k, &n)) in keyed.as_raw_u16().iter().zip(plain.as_raw_u16()).enumerate() {
                    if k == ART_KEY {
                        assert!(inside(i), "key outside the art rect");
                        keys += 1;
                    } else if !inside(i) {
                        assert_eq!(k, n, "UI outside the art is the same either way");
                    }
                }
                assert!(keys > (p.w * p.h / 2) as usize);
            }
        }
    }

    #[test]
    fn frames_without_art_have_no_layer_and_do_not_depend_on_the_capability() {
        for layout in [IdleLayout::Cover, IdleLayout::Split] {
            let c = content(layout, false);
            let mut c666 = c.clone();
            c666.art666 = true;
            let (mut a, mut b) = (FrameBuffer565::new(320, 240), FrameBuffer565::new(320, 240));
            let (ka, _) = c.render(&mut a, None, None).unwrap();
            let (kb, _) = c666.render(&mut b, None, None).unwrap();
            assert!(a.as_raw_u16() == b.as_raw_u16());
            assert_eq!(ka, kb);
            assert!(c666.art_layer(320, 240, None).is_none());
        }
    }

    #[test]
    fn muted_cover_shows_the_warning_label_in_the_band() {
        let mut fb = FrameBuffer565::new(240, 240);
        let mut c = content(IdleLayout::Cover, true);
        c.muted = true;
        c.render(&mut fb, None, None).unwrap();
        let warn = raw(palette::STATUS_WARNING);
        assert!(fb.as_raw_u16()[188 * 240..205 * 240].iter().any(|&p| p == warn));
    }
}
