//! The idle now-playing view. Text layout (bead `pico-link-24wp.23`; design
//! `.planning/design/2026-12-06-now-playing-ui.md` 2.4 "Without art", also the
//! ALBUM ART Off layout of 2.5) lives here; the art layouts Cover and Split
//! (bead `pico-link-24wp.24`, design 2.4/2.5/3.2) live in `idle_art.rs`.
//! [`IdleViewContent::render`] picks the layout and the cheapest repaint.
//!
//! Art reaches the renderer as a borrowed [`IdleArt`] slice (C owns the PSRAM
//! buffer; the FFI hands a view valid only while core's own ready-art state
//! still names it). The renderer never keeps the slice across frames.
//!
//! No title bar and no button rail: every input only wakes (D3). The art
//! layouts can carry a stereo level meter, and every layout a status bar
//! ([`IdleBar`]), each with a paint key of its own. Two paint
//! keys, folding only what is drawn: the **static** key (title, artist, MUTED,
//! playing colour, panel size) repaints the whole panel; the **progress** key
//! (state glyph, bar pixel, displayed `m:ss` strings) repaints only the bottom
//! band, which is opaque on all its rows.

use alloc::string::String;
use alloc::vec::Vec;
use core::convert::Infallible;

use embedded_graphics::prelude::{Point, Primitive, Size};
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle, Triangle};
use embedded_graphics::Drawable;
use u8g2_fonts::types::{FontColor, HorizontalAlignment, VerticalPosition};
use u8g2_fonts::FontRenderer;

use super::art_field::ArtField;
use super::art_layer::ArtPixels;
use super::framebuffer::FrameBuffer565;
use super::hero::truncate_to_width;
use super::idle_bar::IdleBar;
use crate::render::damage::Damage;
use super::paint_key::PaintKey;
use super::theme::{font, palette};

pub(super) const MARGIN: i32 = 12;
const LABEL_TOP: i32 = 12;
const TITLE_TOP: i32 = 32;
const TITLE_MAX_LINES: usize = 3;
const ARTIST_MAX_LINES: usize = 2;
/// Gap between the title block and the artist.
const TITLE_TO_ARTIST: i32 = 8;
/// Bottom band (glyph, bar, times) top row, measured from the panel bottom.
const BAND_FROM_BOTTOM: i32 = 34;
const BAND_HEIGHT: u32 = 28;
pub(super) const BAR_X: i32 = 26;
pub(super) const BAR_HEIGHT: u32 = 2;
const BAR_TOP_IN_BAND: i32 = 4;
const TIMES_TOP_IN_BAND: i32 = 14;
const SEED_STATIC: u64 = 71;
pub(super) const SEED_ART: u64 = 73;
pub(super) const SEED_BAND: u64 = 74;
const SEED_PROGRESS: u64 = 72;
const SEED_NO_BAR: u64 = 79;

/// Which composition the view uses (VIEW STYLE, or Text when ALBUM ART is Off
/// or the board cannot hold art).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdleLayout {
    #[default]
    Text,
    Cover,
    Split,
}

/// One displayed album image, borrowed for a single render call: row-major,
/// `w*h` pixels in either [`ArtPixels`] format. `generation` identifies the
/// image (core's xfer id) so a new image repaints.
#[derive(Debug, Clone, Copy)]
pub struct IdleArt<'a> {
    pub pixels: ArtPixels<'a>,
    pub w: u16,
    pub h: u16,
    pub generation: u32,
}

/// What one meter channel draws: lit segments (0..=32) and the segment the
/// peak-hold cap sits on. Quantised, so a paint key folds only what shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeterChannel {
    pub lit: u8,
    pub hold: Option<u8>,
}

/// The art layouts' level meter (bead `pico-link-3ij0`, design
/// `.planning/design/2026-12-07-cover-visualizer-ux.md` option A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelMeter {
    /// LEVEL METER Off: no meter rows; Cover's band and Split's tile keep
    /// their meterless positions.
    #[default]
    Off,
    /// On, but nothing to show (stale, paused, muted, volume 0): the layout
    /// still makes room and the meter rows are plain background.
    Hidden,
    /// Left and right.
    Live([MeterChannel; 2]),
}

/// The paint keys (design 3.2): art (full repaint), band (text rows),
/// progress (bar and times only), meter (its rows only), bar (the status
/// bar's rows only). Each folds only what its region draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleKeys {
    pub art: PaintKey,
    pub band: PaintKey,
    pub progress: PaintKey,
    pub meter: PaintKey,
    pub bar: PaintKey,
}

/// Everything the view draws, already sanitised by the now-playing model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleViewContent {
    pub layout: IdleLayout,
    /// Folded into the art key: a new track must repaint even if the art
    /// generation happened to repeat.
    pub track_id: u32,
    pub title: String,
    pub artist: Option<String>,
    pub playing: bool,
    pub muted: bool,
    /// `(position_ms, duration_ms)`; `None` omits bar and times.
    pub progress: Option<(u32, u32)>,
    /// The panel takes 18-bit art: the art rect is filled with
    /// [`ART_KEY`](super::art_layer::ART_KEY) and composed at blit time. Off:
    /// the art is composed into the RGB565 framebuffer.
    pub art666: bool,
    /// Drawn by the Cover and Split layouts.
    pub meter: LevelMeter,
    /// `None` with STATUS BAR Off. When present it is the only mute
    /// indicator.
    pub bar: Option<IdleBar>,
}

fn band_top(h: u32) -> i32 {
    h as i32 - BAND_FROM_BOTTOM
}

/// The bottom band's rectangle (the progress key's damage sub-rect).
#[must_use]
pub fn progress_rect(w: u32, h: u32) -> Rectangle {
    Rectangle::new(Point::new(0, band_top(h)), Size::new(w, BAND_HEIGHT))
}

pub(super) fn bar_width(w: u32) -> u32 {
    (w as i32 - MARGIN - BAR_X).max(0) as u32
}

pub(super) fn fmt_time(ms: u32, negative: bool) -> String {
    let secs = ms / 1000;
    let t = alloc::format!("{}:{:02}", secs / 60, secs % 60);
    if negative {
        alloc::format!("-{t}")
    } else {
        t
    }
}

impl IdleViewContent {
    /// Bar fill in pixels, the displayed elapsed and remaining strings.
    pub(super) fn progress_drawn(&self, w: u32) -> Option<(u32, String, String)> {
        let (pos, dur) = self.progress?;
        if dur == 0 {
            return None;
        }
        let pos = pos.min(dur);
        let fill = (u64::from(pos) * u64::from(bar_width(w)) / u64::from(dur)) as u32;
        // Remaining rounds UP so it flips on the same instant as elapsed.
        Some((fill, fmt_time(pos, false), fmt_time((dur - pos).div_ceil(1000) * 1000, true)))
    }

    /// Time until the displayed `m:ss` next changes (Playing only).
    #[must_use]
    pub fn next_change_in_ms(&self) -> Option<u32> {
        if !self.playing {
            return None;
        }
        let (pos, dur) = self.progress?;
        if dur == 0 || pos >= dur {
            return None;
        }
        Some(1000 - pos % 1000)
    }

    /// Whether the layout draws its own MUTED label.
    pub(super) fn shows_muted_label(&self) -> bool {
        self.muted && self.bar.is_none()
    }

    /// Folds what the status bar draws; constant with no bar.
    pub(super) fn bar_key(&self) -> PaintKey {
        self.bar.as_ref().map_or(PaintKey::of(SEED_NO_BAR), IdleBar::key)
    }

    #[must_use]
    pub fn static_key(&self, w: u32, h: u32) -> PaintKey {
        PaintKey::of(SEED_STATIC)
            .fold(u64::from(w))
            .fold(u64::from(h))
            .fold_str(&self.title)
            .fold_opt_str(self.artist.as_deref())
            .fold(u64::from(self.shows_muted_label()))
            .fold(u64::from(self.playing))
    }

    #[must_use]
    pub fn progress_key(&self, w: u32, h: u32) -> PaintKey {
        let key = PaintKey::of(SEED_PROGRESS).fold(u64::from(w)).fold(u64::from(h)).fold(u64::from(self.playing));
        match self.progress_drawn(w) {
            None => key.fold(0),
            Some((fill, elapsed, remaining)) => key.fold(1).fold(u64::from(fill)).fold_str(&elapsed).fold_str(&remaining),
        }
    }

    /// The three paint keys for this frame. `art` must be the slice that
    /// will be rendered; an image of the wrong size counts as no art. `field`
    /// is that image's blurred backdrop; only Split draws it.
    #[must_use]
    pub fn keys<'a>(&self, w: u32, h: u32, art: Option<&IdleArt<'a>>, field: Option<&'a ArtField>) -> IdleKeys {
        match self.layout {
            IdleLayout::Text => IdleKeys {
                art: PaintKey::of(SEED_ART).fold(0).fold(u64::from(w)).fold(u64::from(h)).fold(u64::from(self.bar.is_some())),
                band: self.static_key(w, h),
                progress: self.progress_key(w, h),
                meter: self.meter_key(),
                bar: self.bar_key(),
            },
            IdleLayout::Cover | IdleLayout::Split => self.art_keys(w, h, art, field),
        }
    }

    /// [`Self::render_bands`] without a backdrop, reporting one rect over all
    /// the damage (`Rectangle::zero()` when nothing changed).
    ///
    /// # Errors
    /// Never (`Infallible`).
    pub fn render(&self, fb: &mut FrameBuffer565, art: Option<&IdleArt<'_>>, prev: Option<IdleKeys>) -> Result<(IdleKeys, Rectangle), Infallible> {
        let (keys, damage) = self.render_bands(fb, art, None, prev)?;
        Ok((keys, damage.bounding()))
    }

    /// Repaints whatever changed since `prev` (everything when `None`) and
    /// returns the new keys plus the damaged bands.
    ///
    /// # Errors
    /// Never (`Infallible`).
    pub fn render_bands<'a>(
        &self,
        fb: &mut FrameBuffer565,
        art: Option<&IdleArt<'a>>,
        field: Option<&'a ArtField>,
        prev: Option<IdleKeys>,
    ) -> Result<(IdleKeys, Damage), Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let keys = self.keys(w, h, art, field);
        let full = Rectangle::new(Point::zero(), Size::new(w, h));
        let damage = match prev {
            Some(p) if p == keys => Damage::none(),
            Some(p) if p.art == keys.art && p.band == keys.band => {
                let mut damage = Damage::none();
                if p.progress != keys.progress {
                    match self.layout {
                        IdleLayout::Text => self.render_progress(fb)?,
                        IdleLayout::Cover | IdleLayout::Split => self.render_art_progress(fb, art, field)?,
                    }
                    damage.push(self.progress_damage(w, h));
                }
                if p.meter != keys.meter {
                    damage.push(self.render_meter_rows(fb, art, field)?);
                }
                if p.bar != keys.bar {
                    damage.push(self.render_bar_rows(fb, art, field)?);
                }
                damage
            }
            Some(p) if p.art == keys.art && self.layout == IdleLayout::Cover => {
                let mut damage = Damage::from(self.render_cover_band(fb, art)?);
                if p.bar != keys.bar {
                    damage.push(self.render_bar_rows(fb, art, None)?);
                }
                damage
            }
            _ => {
                match self.layout {
                    IdleLayout::Text => self.render_full(fb)?,
                    IdleLayout::Cover | IdleLayout::Split => self.render_art_full(fb, art, field)?,
                }
                full.into()
            }
        };
        Ok((keys, damage))
    }

    /// The progress key's damage sub-rect for this layout.
    #[must_use]
    pub fn progress_damage(&self, w: u32, h: u32) -> Rectangle {
        match self.layout {
            IdleLayout::Text => progress_rect(w, h),
            IdleLayout::Cover | IdleLayout::Split => self.art_progress_rect(w, h),
        }
    }

    /// Full repaint: clears, draws label/title/artist, then the band.
    ///
    /// # Errors
    /// Never (`Infallible`).
    pub fn render_full(&self, fb: &mut FrameBuffer565) -> Result<(), Infallible> {
        let (w, h) = (fb.width(), fb.height());
        Rectangle::new(Point::zero(), Size::new(w, h)).into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND)).draw(fb)?;
        let budget = w.saturating_sub(2 * MARGIN as u32);
        // The status bar replaces the label.
        if self.bar.is_some() {
            self.bar_body(fb, false)?;
        } else {
            let (label, label_color) = if self.muted { ("MUTED", palette::STATUS_WARNING) } else { ("NOW PLAYING", palette::TEXT_SECONDARY) };
            let _ = font::label().render_aligned(
                label,
                Point::new(MARGIN, LABEL_TOP),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(label_color),
                fb,
            );
        }
        let title_font = font::name();
        let title_color = if self.playing { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
        let pitch = line_pitch(&title_font);
        let mut y = TITLE_TOP;
        for line in wrap(&title_font, &self.title, budget, TITLE_MAX_LINES) {
            let _ = title_font.render_aligned(
                line.as_str(),
                Point::new(MARGIN, y),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(title_color),
                fb,
            );
            y += pitch;
        }
        if let Some(artist) = &self.artist {
            let artist_font = font::username();
            y += TITLE_TO_ARTIST;
            let apitch = line_pitch(&artist_font);
            for line in wrap(&artist_font, artist, budget, ARTIST_MAX_LINES) {
                let _ = artist_font.render_aligned(
                    line.as_str(),
                    Point::new(MARGIN, y),
                    VerticalPosition::Top,
                    HorizontalAlignment::Left,
                    FontColor::Transparent(palette::TEXT_SECONDARY),
                    fb,
                );
                y += apitch;
            }
        }
        self.render_progress(fb)
    }

    /// Repaints only [`progress_rect`]: opaque background, state glyph, bar,
    /// times.
    ///
    /// # Errors
    /// Never (`Infallible`).
    pub fn render_progress(&self, fb: &mut FrameBuffer565) -> Result<(), Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let band = progress_rect(w, h);
        band.into_styled(PrimitiveStyle::with_fill(palette::BACKGROUND)).draw(fb)?;
        let top = band.top_left.y;
        let color = if self.playing { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
        let glyph = Point::new(MARGIN, top + BAR_TOP_IN_BAND - 3);
        if self.playing {
            Triangle::new(glyph, glyph + Point::new(0, 8), glyph + Point::new(7, 4)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
        } else {
            Rectangle::new(glyph, Size::new(3, 9)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
            Rectangle::new(glyph + Point::new(5, 0), Size::new(3, 9)).into_styled(PrimitiveStyle::with_fill(color)).draw(fb)?;
        }
        if let Some((fill, elapsed, remaining)) = self.progress_drawn(w) {
            let bar = Rectangle::new(Point::new(BAR_X, top + BAR_TOP_IN_BAND), Size::new(bar_width(w), BAR_HEIGHT));
            bar.into_styled(PrimitiveStyle::with_fill(palette::DIVIDER)).draw(fb)?;
            if fill > 0 {
                Rectangle::new(bar.top_left, Size::new(fill, BAR_HEIGHT)).into_styled(PrimitiveStyle::with_fill(palette::TEXT_SECONDARY)).draw(fb)?;
            }
            let f = font::hint();
            let _ = f.render_aligned(
                elapsed.as_str(),
                Point::new(BAR_X, top + TIMES_TOP_IN_BAND),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(palette::TEXT_SECONDARY),
                fb,
            );
            let _ = f.render_aligned(
                remaining.as_str(),
                Point::new(w as i32 - MARGIN, top + TIMES_TOP_IN_BAND),
                VerticalPosition::Top,
                HorizontalAlignment::Right,
                FontColor::Transparent(palette::TEXT_SECONDARY),
                fb,
            );
        }
        Ok(())
    }
}

pub(super) fn line_pitch(f: &FontRenderer) -> i32 {
    f.get_rendered_dimensions_aligned("Agjpqy", Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None)
        .map_or(16, |b| b.size.height as i32)
}

pub(super) fn width_of(f: &FontRenderer, s: &str) -> u32 {
    f.get_rendered_dimensions_aligned(s, Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left).unwrap_or(None).map_or(0, |b| b.size.width)
}

/// Greedy word wrap into at most `max_lines` lines of at most `budget` px; the
/// last line ends in an ellipsis if text remains. A single over-long word is
/// cut by [`truncate_to_width`].
pub(super) fn wrap(f: &FontRenderer, text: &str, budget: u32, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let candidate = if current.is_empty() { String::from(word) } else { alloc::format!("{current} {word}") };
        if width_of(f, &candidate) <= budget {
            current = candidate;
            continue;
        }
        if current.is_empty() {
            // One word wider than a whole line.
            let more = words.peek().is_some();
            let cut = if more { alloc::format!("{word} ...") } else { String::from(word) };
            lines.push(truncate_to_width(f, &cut, budget));
            if more || lines.len() == max_lines {
                return lines;
            }
            continue;
        }
        lines.push(core::mem::take(&mut current));
        if lines.len() == max_lines {
            // More text remains: ellipsise the final line.
            let last = lines.pop().unwrap_or_default();
            lines.push(truncate_to_width(f, &alloc::format!("{last} ..."), budget));
            return lines;
        }
        current = if width_of(f, word) > budget { truncate_to_width(f, word, budget) } else { String::from(word) };
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(playing: bool, pos: Option<(u32, u32)>) -> IdleViewContent {
        IdleViewContent { layout: IdleLayout::Text, track_id: 1, title: "Everything In Its Right Place".into(), artist: Some("Radiohead".into()), playing, muted: false, progress: pos, art666: false, meter: LevelMeter::Off, bar: None }
    }

    #[test]
    fn the_progress_key_ignores_sub_pixel_sub_second_motion_and_the_static_key_ignores_progress() {
        let a = content(true, Some((10_100, 251_000)));
        let b = content(true, Some((10_300, 251_000)));
        assert_eq!(a.progress_key(240, 240), b.progress_key(240, 240), "same displayed second and bar pixel");
        let c = content(true, Some((11_000, 251_000)));
        assert_ne!(a.progress_key(240, 240), c.progress_key(240, 240), "the m:ss changed");
        assert_eq!(a.static_key(240, 240), c.static_key(240, 240));
    }

    #[test]
    fn a_track_text_change_moves_only_the_static_key_and_pause_moves_both() {
        let a = content(true, Some((1000, 251_000)));
        let mut b = a.clone();
        b.title = "Idioteque".into();
        assert_ne!(a.static_key(240, 240), b.static_key(240, 240));
        assert_eq!(a.progress_key(240, 240), b.progress_key(240, 240));
        let p = content(false, Some((1000, 251_000)));
        assert_ne!(a.static_key(240, 240), p.static_key(240, 240));
        assert_ne!(a.progress_key(240, 240), p.progress_key(240, 240));
    }

    #[test]
    fn wrap_caps_lines_and_ellipsises() {
        let f = font::name();
        let long = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon";
        let lines = wrap(&f, long, 216, 3);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with("..."));
        assert!(lines.iter().all(|l| width_of(&f, l) <= 216));
    }

    #[test]
    fn progress_repaint_stays_inside_its_rect() {
        let mut fb = FrameBuffer565::new(240, 240);
        content(true, Some((83_000, 251_000))).render_full(&mut fb).unwrap();
        let before: Vec<_> = fb.pixels().map(|p| p.1).collect();
        content(true, Some((130_000, 251_000))).render_progress(&mut fb).unwrap();
        let band = progress_rect(240, 240);
        let mut changed = 0;
        for (i, p) in fb.pixels().enumerate() {
            if before[i] != p.1 {
                changed += 1;
                assert!(band.contains(p.0), "pixel {:?} changed outside the band", p.0);
            }
        }
        assert!(changed > 0);
    }
}
