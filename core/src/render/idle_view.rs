//! The idle now-playing view (bead `pico-link-isko.19`; design
//! `.planning/design/2026-12-08-field-impl.md` section 7, "Album views").
//! This module holds what the view draws, its paint keys and the repaint;
//! the three layouts (Cover, Split, and Text when ALBUM ART is Off) are in
//! `idle_art.rs`.
//!
//! Art reaches the renderer as a borrowed [`IdleArt`] slice (C owns the PSRAM
//! buffer; the FFI hands a view valid only while core's own ready-art state
//! still names it). The renderer never keeps the slice across frames.
//!
//! No title bar and no button rail: every input only wakes (D3).
//!
//! A repaint clears the damaged bands to key pixels, draws the whole layout
//! clipped to them and, on a 565 panel, resolves the keys with the
//! [`Compositor`]. Each paint key folds only what its region draws.

use alloc::string::String;
use core::convert::Infallible;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use super::art_layer::ArtPixels;
use super::backdrop::{Backdrop, Compositor, Resolve};
use super::canvas::Canvas;
use super::framebuffer::FrameBuffer565;
use super::idle_bar::IdleBar;
use super::meter::MeterRow;
use super::paint_key::PaintKey;
use super::theme;
use crate::render::damage::Damage;

const SEED_STATIC: u64 = 71;
const SEED_PROGRESS: u64 = 72;
const SEED_ART: u64 = 73;
const SEED_METER: u64 = 76;
const SEED_NO_BAR: u64 = 79;
const SEED_CODEC: u64 = 82;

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

/// The art layouts' level meter (bead `pico-link-3ij0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelMeter {
    /// LEVEL METER Off.
    #[default]
    Off,
    /// On, but nothing to show (stale, paused, muted, volume 0): the meter
    /// rows are plain background.
    Hidden,
    /// Left and right.
    Live([MeterRow; 2]),
}

/// The live codec, as Split draws it when there is no status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleCodec {
    pub word: String,
    pub kbps: Option<u32>,
}

impl IdleCodec {
    /// One line: `LDAC 990`, or the codec word alone (only LDAC's bitrate
    /// tells anything the word does not).
    #[must_use]
    pub fn readout(&self) -> String {
        match self.telling_kbps() {
            Some(kbps) => alloc::format!("{} {kbps}", self.word),
            None => self.word.clone(),
        }
    }

    /// The bitrate, only where it tells something the word does not (LDAC).
    #[must_use]
    pub fn telling_kbps(&self) -> Option<u32> {
        self.kbps.filter(|_| self.word == "LDAC")
    }
}

/// The paint keys: art (full repaint), band (text; Cover repaints its text
/// rows, the others everything), then one per partial region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleKeys {
    pub art: PaintKey,
    pub band: PaintKey,
    pub progress: PaintKey,
    pub meter: PaintKey,
    pub codec: PaintKey,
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
    /// The panel takes 18-bit rows: key pixels are left for the blit-time
    /// compositor. Off: they are resolved into the RGB565 framebuffer.
    pub art666: bool,
    /// Drawn by the Cover and Split layouts.
    pub meter: LevelMeter,
    /// `None` with STATUS BAR Off. When present it is the only mute and codec
    /// indicator.
    pub bar: Option<IdleBar>,
    pub codec: Option<IdleCodec>,
    /// The volume toast, drawn last over the strip rows. `App` passes `None`
    /// whenever `bar` is `Some`; the two are mutually exclusive.
    pub toast: Option<super::volume_toast::VolumeToast>,
    /// The MIC chip the toast draws at the strip's right margin.
    pub mic_live: bool,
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
    /// Fill of a `bar_w`-pixel progress bar, the displayed elapsed and
    /// remaining strings.
    pub(super) fn progress_drawn(&self, bar_w: u32) -> Option<(u32, String, String)> {
        let (pos, dur) = self.progress?;
        if dur == 0 {
            return None;
        }
        let pos = pos.min(dur);
        let fill = (u64::from(pos) * u64::from(bar_w) / u64::from(dur)) as u32;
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

    /// The strip's key: the bar's, else the toast's, else a constant. The
    /// toast reaches no other key (a change to `keys.art` is 240 rows).
    fn bar_key(&self, w: u32) -> PaintKey {
        match (&self.bar, &self.toast) {
            (Some(bar), _) => bar.key(),
            (None, Some(toast)) => super::volume_toast::toast_key(w, toast, self.mic_live),
            (None, None) => PaintKey::of(SEED_NO_BAR),
        }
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

    /// Folds what the progress rows draw: the fill, and the glyph and times
    /// where the layout has them.
    #[must_use]
    pub fn progress_key(&self, w: u32, h: u32) -> PaintKey {
        let times = self.progress_has_times(w);
        let key = PaintKey::of(SEED_PROGRESS).fold(u64::from(w)).fold(u64::from(h)).fold(u64::from(times && self.playing));
        match self.progress_drawn(self.progress_track(w).size.width) {
            None => key.fold(0),
            Some((fill, elapsed, remaining)) if times => key.fold(1).fold(u64::from(fill)).fold_str(&elapsed).fold_str(&remaining),
            Some((fill, ..)) => key.fold(1).fold(u64::from(fill)),
        }
    }

    /// Folds what the meter rows draw; constant wherever there is no meter.
    fn meter_key(&self) -> PaintKey {
        let key = PaintKey::of(SEED_METER);
        match self.meter {
            LevelMeter::Live(rows) if self.layout != IdleLayout::Text => rows.iter().fold(key.fold(1), |k, row| row.fold_into(k)),
            _ => key.fold(0),
        }
    }

    /// Folds Split's own codec readout; constant where it draws none.
    fn codec_key(&self) -> PaintKey {
        let key = PaintKey::of(SEED_CODEC);
        match &self.codec {
            Some(c) if self.layout == IdleLayout::Split && self.bar.is_none() => key.fold_str(&c.word).fold(c.kbps.map_or(0, |k| u64::from(k) + 1)),
            _ => key.fold(0),
        }
    }

    /// The paint keys for this frame. `art` must be the slice that will be
    /// rendered; an image of the wrong size counts as no art.
    #[must_use]
    pub fn keys(&self, w: u32, h: u32, art: Option<&IdleArt<'_>>) -> IdleKeys {
        let generation = art.filter(|a| self.usable(Some(a), w, h).is_some()).map_or(0, |a| u64::from(a.generation) + 1);
        let mut key = PaintKey::of(SEED_ART)
            .fold(match self.layout {
                IdleLayout::Text => 0,
                IdleLayout::Cover => 1,
                IdleLayout::Split => 2,
            })
            .fold(u64::from(w))
            .fold(u64::from(h))
            .fold(generation)
            .fold(u64::from(self.art666))
            // The bar moves Split's tile and darkens Cover's top rows.
            .fold(u64::from(self.bar.is_some()));
        if self.layout != IdleLayout::Text {
            key = key.fold(u64::from(self.track_id));
        }
        if self.layout == IdleLayout::Cover {
            // Paused dims the whole cover; the meter raises the scrim.
            key = key.fold(u64::from(self.playing)).fold(u64::from(self.meter != LevelMeter::Off));
        }
        IdleKeys { art: key, band: self.static_key(w, h), progress: self.progress_key(w, h), meter: self.meter_key(), codec: self.codec_key(), bar: self.bar_key(w) }
    }

    /// [`Self::render_bands`] over a flat ground, reporting one rect over all
    /// the damage (`Rectangle::zero()` when nothing changed).
    ///
    /// # Errors
    /// Never (`Infallible`).
    pub fn render(&self, fb: &mut FrameBuffer565, art: Option<&IdleArt<'_>>, prev: Option<IdleKeys>) -> Result<(IdleKeys, Rectangle), Infallible> {
        let (keys, damage) = self.render_bands(fb, art, &Backdrop::flat(theme::BACKGROUND), prev)?;
        Ok((keys, damage.bounding()))
    }

    /// Repaints whatever changed since `prev` (everything when `None`) over
    /// `backdrop` and returns the new keys plus the damaged bands.
    ///
    /// # Errors
    /// Never (`Infallible`).
    pub fn render_bands(
        &self,
        fb: &mut FrameBuffer565,
        art: Option<&IdleArt<'_>>,
        backdrop: &Backdrop,
        prev: Option<IdleKeys>,
    ) -> Result<(IdleKeys, Damage), Infallible> {
        let (w, h) = (fb.width(), fb.height());
        let mut keys = self.keys(w, h, art);
        // A new field or accent repaints everything.
        keys.art = keys.art.fold_key(backdrop.key());
        let full = Rectangle::new(Point::zero(), Size::new(w, h));
        let damage = match prev {
            Some(p) if p.art == keys.art && (p.band == keys.band || self.layout == IdleLayout::Cover) => {
                let mut damage = Damage::none();
                let regions = [
                    (p.band != keys.band, Some(self.cover_text_rect(w, h))),
                    (p.progress != keys.progress, Some(self.progress_rect(w))),
                    (p.meter != keys.meter, self.meter_rect(w)),
                    (p.codec != keys.codec, self.codec_rect(w)),
                    (p.bar != keys.bar, Some(super::idle_bar::bar_rect(w))),
                ];
                for rect in regions.into_iter().filter_map(|(changed, rect)| rect.filter(|_| changed)) {
                    damage.push(rect);
                }
                damage
            }
            _ => full.into(),
        };
        if damage.rects().is_empty() {
            return Ok((keys, damage));
        }
        let layer = self.usable(art, w, h);
        let compositor = Compositor { backdrop, art: layer, resolve: Resolve::Keys };
        let mut canvas = Canvas::banded(fb, &compositor, &damage);
        for band in damage.rects() {
            canvas.clear(*band);
        }
        self.draw(&mut canvas, w, layer.is_some());
        if !self.art666 {
            for band in damage.rects() {
                let top = band.top_left.y.max(0) as u32;
                compositor.compose_565(fb.as_raw_u16_mut(), w, top, top + band.size.height);
            }
        }
        Ok((keys, damage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(playing: bool, pos: Option<(u32, u32)>) -> IdleViewContent {
        IdleViewContent {
            layout: IdleLayout::Text,
            track_id: 1,
            title: "Everything In Its Right Place".into(),
            artist: Some("Radiohead".into()),
            playing,
            muted: false,
            progress: pos,
            art666: false,
            meter: LevelMeter::Off,
            bar: None,
            codec: None,
            toast: None,
            mic_live: false,
        }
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
    fn progress_repaint_stays_inside_its_rect() {
        let mut fb = FrameBuffer565::new(240, 240);
        let (keys, _) = content(true, Some((83_000, 251_000))).render(&mut fb, None, None).unwrap();
        let before = fb.as_raw_u16().to_vec();
        let c = content(true, Some((130_000, 251_000)));
        let (_, damage) = c.render(&mut fb, None, Some(keys)).unwrap();
        assert_eq!(damage, c.progress_rect(240));
        let mut changed = 0;
        for (i, (was, now)) in before.iter().zip(fb.as_raw_u16()).enumerate() {
            if was != now {
                changed += 1;
                assert!(damage.contains(Point::new(i as i32 % 240, i as i32 / 240)), "pixel {i} changed outside the band");
            }
        }
        assert!(changed > 0);
    }

    /// Test K, album half (design 10.3): the toast folds into the strip key and
    /// into no other, least of all `keys.art`.
    #[test]
    fn a_toast_moves_only_the_strip_key() {
        use super::super::volume_toast::{ToastBody, ToastPhase, VolumeToast};
        let toast = |percent| Some(VolumeToast { phase: ToastPhase::Rest, body: ToastBody::Level { percent } });
        for layout in [IdleLayout::Cover, IdleLayout::Split, IdleLayout::Text] {
            for w in [240, 320] {
                let mut plain = content(true, Some((1000, 251_000)));
                plain.layout = layout;
                let mut up = plain.clone();
                up.toast = toast(62);
                let (a, b) = (plain.keys(w, 240, None), up.keys(w, 240, None));
                assert_eq!((a.art, a.band, a.progress, a.meter, a.codec), (b.art, b.band, b.progress, b.meter, b.codec), "{layout:?} {w}");
                assert_ne!(a.bar, b.bar, "{layout:?} {w}: the strip key must see the toast");
                let mut step = up.clone();
                step.toast = toast(63);
                assert_ne!(step.keys(w, 240, None).bar, b.bar);
                assert_eq!(step.keys(w, 240, None).art, b.art);
                // The raw level and the clock are not here to fold; the mic chip is.
                let mut mic = up.clone();
                mic.mic_live = true;
                assert_ne!(mic.keys(w, 240, None).bar, b.bar);
                // A bar wins the strip: the toast is then not in its key.
                let mut with_bar = plain.clone();
                with_bar.bar = Some(IdleBar::default());
                let mut both = with_bar.clone();
                both.toast = toast(62);
                assert_eq!(with_bar.keys(w, 240, None).bar, both.keys(w, 240, None).bar);
            }
        }
    }
}
