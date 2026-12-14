//! The volume toast as the renderer is told about it: a phase and a body.
//! The renderer owns geometry; `App` owns the clock (`app/volume_toast.rs`).
//!
//! The toast is a pill in the 24-row strip that the status line normally
//! owns (design `.planning/design/2026-12-10-volume-toast.md`, sections 2 and
//! 10.3). [`resolve`] is the one place that decides geometry and which text
//! is drawn; [`toast_key`] folds its output and [`draw_toast`] draws it, so
//! the key can only ever name what is painted.

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::app::VolumeState;

use super::backdrop::Lift;
use super::canvas::Canvas;
use super::paint::Paint;
use super::paint_key::PaintKey;
use super::status_bar::{draw_mic_chip, mic_chip_margin_left};
use super::text::{face, Anchor, Role};
use super::theme::ink;

use super::hero::{HeroVolume, HeroVolumeSource, Silenced};
use crate::app::VolumeSource;

/// Where the toast is in its life: two steps down from above, rest, one step
/// back up (design 3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastPhase {
    Enter1,
    Enter2,
    Rest,
    Exit1,
}

/// What the pill says: the level, or the same words Home uses when silenced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastBody {
    Level { percent: u8 },
    Words(&'static str),
}

impl ToastBody {
    /// The drawn body of a reading. Muted outranks zero, as on Home. While
    /// muted the percent is not drawn, so it is not part of the body.
    #[must_use]
    pub fn of(volume: &VolumeState) -> Self {
        let hero = HeroVolume {
            percent: volume.percent(),
            muted: volume.muted,
            source: match volume.source {
                VolumeSource::Host => HeroVolumeSource::Host,
                VolumeSource::Sink | VolumeSource::Device => HeroVolumeSource::Other,
            },
        };
        match Silenced::of(hero) {
            Some(silenced) => Self::Words(silenced.label()),
            None => Self::Level { percent: hero.percent },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeToast {
    pub phase: ToastPhase,
    pub body: ToastBody,
}

// --- Geometry (design section 2.1, amended by Andreas' review 2026-12-09) ---
//
// The strip stays 24 rows: the navigator's content starts at row 24, so a
// taller strip would overlap the first list row and cost more per frame. The
// 4 px top margin comes from an 18 px pill (rows 4..22) instead.

/// Rows between the strip's top and the pill's.
const PILL_TOP: i32 = 4;
const PILL_HEIGHT: u32 = 18;
/// Between a capsule and the Home card's 10 px, tuned for 18 rows.
const PILL_RADIUS_16: u16 = 6 * 16;
/// The pill and its bar on the 320 px panel; the 240 px panel's are narrower.
const WIDE_STRIP_MIN: u32 = 260;
const PILL_WIDTH_WIDE: u32 = 180;
const PILL_WIDTH_NARROW: u32 = 140;
const TRACK_WIDTH_WIDE: u32 = 100;
const TRACK_WIDTH_NARROW: u32 = 60;
const PAD: i32 = 10;
const LABEL_SLOT: i32 = 22;
const GAP_LABEL: i32 = 5;
const NUMBER_SLOT: i32 = 24;
const GAP_NUMBER: i32 = 9;
const TRACK_HEIGHT: u32 = 3;
/// Rows from the strip's top to the bar's top.
const TRACK_TOP: i32 = 11;
/// The status line's baseline, so text does not jump on the swap.
const BASELINE: i32 = 17;
const RING_ALPHA: u8 = ink::percent(35);
const TOAST_KEY_SEED: u64 = 2;
/// The short form of a muted phrase that does not fit the pill.
const SHORT_MUTED: &str = "MUTED";

/// What [`resolve`] decided to draw inside the pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Drawn {
    Level { percent: u8, fill_px: u32, track_px: u32 },
    Words(&'static str),
}

/// The resolved toast: where the pill is and what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ToastDrawn {
    pub pill: Rectangle,
    pub drawn: Drawn,
}

/// The pill's rows from its rest position, for a phase. The pill's top row in
/// the strip is -10, -2, 4 (rest) and -6: 8, 16, 18 and 12 rows showing.
/// Negative tops are sound for the canvas (it clips; `paint.rs` surface).
const ENTER1_OFFSET: i32 = -14;
const ENTER2_OFFSET: i32 = -6;
const EXIT1_OFFSET: i32 = -10;

fn phase_offset(phase: ToastPhase) -> i32 {
    match phase {
        ToastPhase::Enter1 => ENTER1_OFFSET,
        ToastPhase::Enter2 => ENTER2_OFFSET,
        ToastPhase::Rest => 0,
        ToastPhase::Exit1 => EXIT1_OFFSET,
    }
}

/// Geometry and drawn text of `toast` in `strip`. Pure: the strip and the
/// toast are its only inputs. The pill is sized to clear the MIC chip on
/// every panel, so `mic_live` changes nothing here.
pub(super) fn resolve(strip: Rectangle, toast: &VolumeToast) -> ToastDrawn {
    let wide = strip.size.width >= WIDE_STRIP_MIN;
    let width = if wide { PILL_WIDTH_WIDE } else { PILL_WIDTH_NARROW }.min(strip.size.width);
    let left = strip.top_left.x + (strip.size.width - width) as i32 / 2;
    let top = strip.top_left.y + PILL_TOP + phase_offset(toast.phase);
    let pill = Rectangle::new(Point::new(left, top), Size::new(width, PILL_HEIGHT));
    let drawn = match toast.body {
        ToastBody::Level { percent } => {
            let track_px = if wide { TRACK_WIDTH_WIDE } else { TRACK_WIDTH_NARROW };
            let fill_px = if percent == 0 { 0 } else { (u32::from(percent.min(100)) * track_px / 100).max(2) };
            Drawn::Level { percent, fill_px, track_px }
        }
        ToastBody::Words(words) => {
            let usable = width.saturating_sub(2 * PAD as u32);
            let fits = face(Role::Micro).width(words) <= usable;
            Drawn::Words(if fits || !words.starts_with(SHORT_MUTED) { words } else { SHORT_MUTED })
        }
    };
    ToastDrawn { pill, drawn }
}

/// The strip's paint key with a toast up: its own seed, the pill rect, the
/// text drawn, the fill in px and the MIC chip. Never the clock, the raw
/// level, the source, or any status-line field (design 10.3).
pub(crate) fn toast_key(strip_width: u32, toast: &VolumeToast, mic_live: bool) -> PaintKey {
    let strip = Rectangle::new(Point::zero(), Size::new(strip_width, PILL_TOP as u32 + PILL_HEIGHT));
    let d = resolve(strip, toast);
    let key = PaintKey::of(TOAST_KEY_SEED)
        .fold(d.pill.top_left.x as u64)
        .fold(d.pill.top_left.y as u64)
        .fold(u64::from(d.pill.size.width))
        .fold(u64::from(d.pill.size.height));
    let key = match d.drawn {
        Drawn::Level { percent, fill_px, track_px } => key.fold(1).fold(u64::from(percent)).fold(u64::from(fill_px)).fold(u64::from(track_px)),
        Drawn::Words(words) => key.fold(2).fold_str(words),
    };
    key.fold(u64::from(mic_live))
}

/// Draws the toast into `strip` (already cleared). The MIC chip, when live,
/// sits at the strip's right margin.
pub(crate) fn draw_toast(c: &mut Canvas<'_>, strip: Rectangle, toast: &VolumeToast, mic_live: bool) {
    let d = resolve(strip, toast);
    c.fill_rrect(d.pill, PILL_RADIUS_16, Paint::Surface(Lift::Selected));
    c.stroke_rrect(d.pill, PILL_RADIUS_16, 16, ink::text(RING_ALPHA));
    let shift = phase_offset(toast.phase);
    let baseline = strip.top_left.y + BASELINE + shift;
    match d.drawn {
        Drawn::Level { percent, fill_px, track_px } => {
            let left = d.pill.top_left.x + PAD;
            face(Role::Micro).draw(c, "VOL", Point::new(left, baseline), Anchor::LeftBaseline, ink::text(ink::HINT));
            let number_right = left + LABEL_SLOT + GAP_LABEL + NUMBER_SLOT;
            let text = alloc::format!("{percent}");
            face(Role::MetaStrong).draw(c, &text, Point::new(number_right, baseline), Anchor::RightBaseline, ink::text(ink::VOLUME));
            let track = Rectangle::new(
                Point::new(number_right + GAP_NUMBER, strip.top_left.y + TRACK_TOP + shift),
                Size::new(track_px, TRACK_HEIGHT),
            );
            c.fill_rrect(track, 24, Paint::Ink(ink::text(ink::TRACK)));
            if fill_px > 0 {
                c.fill_rrect(Rectangle::new(track.top_left, Size::new(fill_px, TRACK_HEIGHT)), 24, Paint::Ink(ink::text(ink::PRIMARY)));
            }
        }
        Drawn::Words(words) => {
            let centre = Point::new(d.pill.top_left.x + d.pill.size.width as i32 / 2, baseline);
            face(Role::Micro).draw(c, words, centre, Anchor::CenterBaseline, ink::of(ink::WARN, ink::PRIMARY));
        }
    }
    if mic_live {
        draw_mic_chip(c, strip.top_left.x + mic_chip_margin_left(strip.size.width), strip.top_left.y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUTED_COMPUTER: &str = "MUTED ON THE COMPUTER";
    const MUTED_HEADPHONES: &str = "MUTED ON THE HEADPHONES";

    fn toast(body: ToastBody) -> VolumeToast {
        VolumeToast { phase: ToastPhase::Rest, body }
    }

    fn level(percent: u8) -> VolumeToast {
        toast(ToastBody::Level { percent })
    }

    fn strip(w: u32) -> Rectangle {
        Rectangle::new(Point::zero(), Size::new(w, 24))
    }

    #[test]
    fn pill_geometry_table() {
        // (strip width, pill x, pill width, track px): the pill is centred,
        // rows 4..22 of the 24-row strip.
        for (w, x, pw, track) in [(240, 50, 140, 60), (320, 70, 180, 100)] {
            let d = resolve(strip(w), &level(62));
            assert_eq!(d.pill, Rectangle::new(Point::new(x, 4), Size::new(pw, 18)), "{w}");
            assert_eq!(d.drawn, Drawn::Level { percent: 62, fill_px: 62 * track / 100, track_px: track }, "{w}");
            assert!(d.pill.bottom_right().unwrap().y < 24, "inside the 24-row strip");
        }
    }

    #[test]
    fn motion_positions_are_negative_top_rects_that_still_touch_the_strip() {
        for (phase, top) in [(ToastPhase::Enter1, -10), (ToastPhase::Enter2, -2), (ToastPhase::Rest, 4), (ToastPhase::Exit1, -6)] {
            for w in [240, 320] {
                let d = resolve(strip(w), &VolumeToast { phase, body: ToastBody::Level { percent: 62 } });
                assert_eq!(d.pill.top_left.y, top, "{phase:?} {w}");
                assert_eq!(d.pill.size, Size::new(if w == 240 { 140 } else { 180 }, 18));
                assert!(d.pill.bottom_right().unwrap().y >= 0, "{phase:?} shows rows");
            }
        }
    }

    #[test]
    fn motion_frames_key_apart_by_position_never_by_clock() {
        let k = |phase| toast_key(320, &VolumeToast { phase, body: ToastBody::Level { percent: 62 } }, false);
        let all = [k(ToastPhase::Enter1), k(ToastPhase::Enter2), k(ToastPhase::Rest), k(ToastPhase::Exit1)];
        for i in 0..4 {
            for j in i + 1..4 {
                assert_ne!(all[i], all[j]);
            }
        }
    }

    #[test]
    fn fill_is_zero_two_or_proportional() {
        let fill = |p| match resolve(strip(240), &level(p)).drawn {
            Drawn::Level { fill_px, .. } => fill_px,
            Drawn::Words(_) => unreachable!(),
        };
        assert_eq!((fill(0), fill(1), fill(2), fill(50), fill(100)), (0, 2, 2, 30, 60));
    }

    #[test]
    fn the_pill_clears_the_mic_chip_on_240() {
        let chip_left = mic_chip_margin_left(240);
        assert_eq!(chip_left, 198);
        let d = resolve(strip(240), &level(100));
        assert!(d.pill.top_left.x + d.pill.size.width as i32 + 8 <= chip_left);
    }

    /// Every text slot of the level pill holds its text, measured with the
    /// real faces: `VOL`, the widest number, and the bar after them.
    #[test]
    fn the_level_text_slots_hold_their_text() {
        assert!(face(Role::Micro).width("VOL") as i32 <= LABEL_SLOT, "VOL is {}", face(Role::Micro).width("VOL"));
        for n in ["0", "5", "62", "100"] {
            let w = face(Role::MetaStrong).width(n) as i32;
            assert!(w <= NUMBER_SLOT, "{n} is {w}");
        }
        for (pill, track) in [(PILL_WIDTH_NARROW, TRACK_WIDTH_NARROW), (PILL_WIDTH_WIDE, TRACK_WIDTH_WIDE)] {
            let used = PAD + LABEL_SLOT + GAP_LABEL + NUMBER_SLOT + GAP_NUMBER + track as i32 + PAD;
            assert_eq!(used, pill as i32);
        }
    }

    #[test]
    fn muted_words_are_full_on_320_and_short_on_240() {
        for (words, short) in [(MUTED_COMPUTER, SHORT_MUTED), (MUTED_HEADPHONES, SHORT_MUTED)] {
            let at = |w| resolve(strip(w), &toast(ToastBody::Words(words))).drawn;
            assert_eq!(at(320), Drawn::Words(words), "{words} fits the 320 pill");
            assert_eq!(at(240), Drawn::Words(short), "{words} does not fit the 240 pill");
        }
        // The zero label has no short form and must fit both.
        let zero = "VOLUME AT 0";
        for w in [240, 320] {
            assert_eq!(resolve(strip(w), &toast(ToastBody::Words(zero))).drawn, Drawn::Words(zero), "{w}");
            let usable = resolve(strip(w), &level(1)).pill.size.width - 2 * PAD as u32;
            assert!(face(Role::Micro).width(zero) <= usable, "{w}");
        }
    }

    #[test]
    fn key_folds_what_is_drawn_and_only_that() {
        let k = |t: &VolumeToast, mic| toast_key(320, t, mic);
        assert_eq!(k(&level(62), false), k(&level(62), false));
        assert_ne!(k(&level(62), false), k(&level(63), false), "percent");
        assert_ne!(k(&level(62), false), k(&level(62), true), "mic");
        assert_ne!(k(&level(62), false), k(&toast(ToastBody::Words(MUTED_COMPUTER)), false), "words");
        assert_ne!(k(&toast(ToastBody::Words(MUTED_COMPUTER)), false), k(&toast(ToastBody::Words(MUTED_HEADPHONES)), false));
        // A toast never equals a status line, whatever it holds.
        let line = super::super::status_bar::status_bar_key(&super::super::status_bar::StatusBarContent {
            title: "",
            crumb: None,
            readout: None,
            volume: None,
            battery: None,
            status: None,
            link: None,
            mic_live: false,
        });
        assert_ne!(k(&level(62), false), line);
    }

    #[test]
    fn two_phase_readings_of_one_drawn_body_key_equal_at_rest() {
        // The words 240 shortens to `MUTED` key by what is drawn: both muted
        // phrases are one key there, two on 320.
        let k = |w, words| toast_key(w, &toast(ToastBody::Words(words)), false);
        assert_eq!(k(240, MUTED_COMPUTER), k(240, MUTED_HEADPHONES));
        assert_ne!(k(320, MUTED_COMPUTER), k(320, MUTED_HEADPHONES));
    }
}
