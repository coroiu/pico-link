//! `HeroStatusView`: the Home status face (design
//! `.planning/design/2026-12-08-field-impl.md` sections 5.2 and 7).
//!
//! The top block is a label row, the hero number and a horizontal level
//! meter; muted, volume, voice and no-link states take the same places.
//! Below it sits the track card, whose place the fault panel takes while
//! any fault shows.
//!
//! The FX name is right-aligned on the label row. When it does not fit there
//! it wraps to its own line under the label, and the rest of the face moves
//! down to make room ([`Layout`]).
//!
//! What the top block shows is resolved once into a [`Top`] value, which both
//! the painter and the paint plan read, so a damage key can only fold what is
//! drawn.

#![allow(
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use alloc::format;
use alloc::string::{String, ToString};
use core::convert::Infallible;
use core::time::Duration;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::app::{FaultGlyphClass, FaultKey, FaultLog, FaultSeverity};
use crate::platform::Instant;

use super::backdrop::{Lift, THUMB_SIDE};
use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::meter::{self, draw_meter, MeterRow};
use super::paint::Paint;
use super::paint_key::{PaintKey, PaintPlan};
use super::text::{face, Anchor, Icon, Role};
use super::theme::ink;
use super::widget::{BatteryChrome, ChromeContribution, VolumeChrome, Widget};

const FRAME_KEY_SEED: u64 = 14;
const LOWER_KEY_SEED: u64 = 15;
const PROGRESS_KEY_SEED: u64 = 16;
const METER_PAINT_KEY_SEED: u64 = 17;
const LABEL_KEY_SEED: u64 = 18;
const MAIN_KEY_SEED: u64 = 19;
const SLOT_KEY_SEED: u64 = 20;
const STAT_KEY_SEED: u64 = 21;

/// The panel row the content area starts on: the mockups' y are panel rows.
const CONTENT_TOP: i32 = 24;
const fn row(panel_y: i32) -> i32 {
    panel_y - CONTENT_TOP
}

// Top block: columns, from the mock generator.
const TEXT_X: i32 = 14;
/// The big digits and the headline start a little left of the text column.
const NUMBER_X: i32 = 12;
const HEADLINE_X: i32 = 13;
const VOLUME_BAR_HEIGHT: u32 = 6;
const NO_LINK_HELP_BASELINE: i32 = row(110);
const NO_LINK_HELP_PITCH: i32 = 18;
/// The narrowest face that takes the large no-link headline.
const LARGE_HEADLINE_MIN_WIDTH: u32 = THUMB_MIN_WIDTH;
const UNIT_GAP: i32 = 6;
const PERCENT_GAP: i32 = 4;
const QUALIFIER_GAP: i32 = 9;
/// The least space between the codec row and an FX name beside it.
const FX_GAP: u32 = 12;
const METER_REGION_HEIGHT: u32 = meter::HEIGHT + 1;

// The track card, from the mock generator.
const CARD_X: i32 = 8;
const CARD_RADIUS_16: u16 = 10 * 16;
const CARD_PAD: i32 = 20;
const THUMB_RADIUS_16: u16 = 5 * 16;
const THUMB_GAP: i32 = 14;
/// The narrowest face that has room for the thumbnail.
const THUMB_MIN_WIDTH: u32 = 260;
const BAR_HEIGHT: u32 = 3;
/// From the state glyph's left edge to the elapsed time.
const ELAPSED_X: i32 = 13;

/// The vertical positions of the face. Paint regions are `(top, height)` rows
/// of the area, each a full-width damage band.
#[derive(Debug, PartialEq, Eq)]
struct Layout {
    label_baseline: i32,
    number_baseline: i32,
    headline_baseline: i32,
    voice_hint_baseline: i32,
    meter_top: i32,
    help_baseline: i32,
    label_rows: (i32, u32),
    main_rows: (i32, u32),
    /// The volume bar or the muted help line, in the meter's place.
    slot_rows: (i32, u32),
    /// The wrapped FX line, under the label row.
    fx_rows: (i32, u32),
    fx_baseline: i32,
    /// The card and everything under it.
    lower_top: i32,
    card_height: u32,
    thumb_top: i32,
    title_baseline: i32,
    artist_baseline: i32,
    bar_top: i32,
    glyph_top: i32,
    time_baseline: i32,
    /// The card's progress bar, state glyph and times.
    progress_rows: (i32, u32),
}

/// No FX line, or one that fits on the label row.
const COMPACT: Layout = Layout {
    label_baseline: row(50),
    number_baseline: row(98),
    headline_baseline: row(86),
    voice_hint_baseline: row(102),
    meter_top: row(119),
    help_baseline: row(120),
    label_rows: (row(38), 18),
    main_rows: (row(56), 50),
    slot_rows: (row(104), 26),
    fx_rows: (row(50), 15),
    fx_baseline: row(60),
    lower_top: row(140),
    card_height: 90,
    thumb_top: row(152),
    title_baseline: row(171),
    artist_baseline: row(189),
    bar_top: row(201),
    glyph_top: row(211),
    time_baseline: row(219),
    progress_rows: (row(199), 23),
};

/// The FX name wrapped under the label: the label moves up, the number and
/// meter down, and the card starts lower and loses five rows.
const WRAPPED: Layout = Layout {
    label_baseline: row(45),
    number_baseline: row(107),
    headline_baseline: row(91),
    voice_hint_baseline: row(108),
    meter_top: row(126),
    help_baseline: row(129),
    label_rows: (row(33), 18),
    main_rows: (row(65), 49),
    slot_rows: (row(118), 22),
    fx_rows: (row(50), 15),
    fx_baseline: row(60),
    lower_top: row(147),
    card_height: 85,
    thumb_top: row(156),
    title_baseline: row(175),
    artist_baseline: row(193),
    bar_top: row(205),
    glyph_top: row(215),
    time_baseline: row(223),
    progress_rows: (row(203), 23),
};

const NO_LINK_LABEL: &str = "NOT CONNECTED";
const NO_LINK_HEADLINE: &str = "Pair headphones";
const NO_LINK_HELP: &str = "Press A to pick a saved pair, or to put a new one in pairing mode.";
/// The status line's name when there is no link.
const NO_DEVICE_TITLE: &str = "No headphones";
const VOLUME_LABEL: &str = "VOLUME";
const VOLUME_ZERO_LABEL: &str = "VOLUME AT 0";
const VOICE_QUALIFIER: &str = "VOICE";
const ADAPTIVE_QUALIFIER: &str = "ADAPTIVE";

/// `48 kHz`, `44.1 kHz`, `96 kHz`.
#[must_use]
pub(crate) fn format_khz(hz: u32) -> String {
    match (hz % 1000) / 100 {
        0 => alloc::format!("{} kHz", hz / 1000),
        tenth => alloc::format!("{}.{tenth} kHz", hz / 1000),
    }
}

/// The label row's qualifier for a plain link: the rate (only passed while USB
/// audio is Hi-res), then `ADAPTIVE`, joined by a middle dot.
fn link_qualifier(rate: Option<&str>, adaptive: bool) -> Option<String> {
    match (rate, adaptive) {
        (Some(rate), true) => Some(alloc::format!("{rate} \u{b7} {ADAPTIVE_QUALIFIER}")),
        (Some(rate), false) => Some(String::from(rate)),
        (None, true) => Some(String::from(ADAPTIVE_QUALIFIER)),
        (None, false) => None,
    }
}
const VOICE_STARTING_TEXT: &str = "Starting mic…";
const VOICE_STOPPING_TEXT: &str = "Back to music…";
const VOICE_HINT_TEXT: &str = "Music is mono, lower quality";

/// How long a volume step takes over the number.
pub(crate) const VOLUME_STEP_SHOWN_FOR: Duration = Duration::from_millis(1500);

/// Host says Playing but no PCM has reached the OUT meter for this long:
/// the state glyph goes hollow ("the host thinks it plays; nothing arrives").
pub(crate) const TRACK_NO_PCM_AFTER: Duration = Duration::from_secs(2);
/// How long a stale OUT-meter reading is still drawn before this widget
/// treats it as "no PCM" and blanks the meter: **never frozen**, since a
/// still meter reads as silence when it means no data. A small multiple of
/// C's `PL_A2DP_LEVEL_PUSH_INTERVAL_MS` (50ms), so one late reading does not
/// blank it.
pub(crate) const OUT_LEVEL_STALE_AFTER: Duration = Duration::from_millis(200);
/// The meter's own repaint cadence while live, between readings (see
/// [`HeroStatusView::redraw_after`]).
pub(crate) const OUT_LEVEL_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

// The fault panel, from the mock generator. It takes the card's place.
const PANEL_X: i32 = 8;
const PANEL_TOP: i32 = row(150);
const PANEL_HEIGHT: u32 = 80;
const PANEL_RADIUS_16: u16 = 10 * 16;
const FAULT_ROWS: usize = 3;
const FAULT_BASELINES: [i32; FAULT_ROWS] = [row(172), row(194), row(216)];
/// The fault marks' own origin column (see [`Icon`]).
const FAULT_ICON_X: i32 = 19;
const FAULT_NAME_X: i32 = 36;
/// From the face's right edge to the count's.
const FAULT_COUNT_INSET: i32 = 20;
const FAULT_COUNT_ALPHA: u8 = ink::percent(85);
/// A fault that stopped recurring keeps its colour at this opacity.
const FAULT_RECENT_ALPHA: u8 = ink::SECONDARY;

/// The link as the label row and number show it. The codec word in the
/// accent means "you got what you asked for"; in WARN it means a downgrade,
/// which is not an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecStatus {
    /// No active link: no number at all, never a frozen or faked one.
    NoLink,
    /// A connected link. `fallback`, when `Some`, says why the codec word
    /// reads WARN, and is shown beside it.
    Connected {
        word: String,
        fallback: Option<String>,
        bitrate: BitrateStatus,
    },
}

/// The number's content for a [`CodecStatus::Connected`] link. `adaptive`
/// is the stored quality setting, shown as the `ADAPTIVE` qualifier for as
/// long as it is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitrateStatus {
    /// Host connected but silent. Renders as a dimmed dash, never "0 kbps":
    /// a zero reads as broken, not quiet.
    Idle { adaptive: bool },
    /// A live figure. **Not** snapped to the nominal LDAC ladder
    /// (330/660/909/990) — superseded by bead pico-link-7jol.5: libldac can
    /// briefly report a non-ladder rate mid-step (bead pico-link-qx8's
    /// trap), and the quality-selector design requires showing exactly
    /// what the encoder reports. This widget only formats and left-aligns
    /// whatever it's given, it does not smooth or snap itself (that needs
    /// a clock/history the widget has no business owning).
    Kbps { kbps: u32, adaptive: bool },
}

/// One live OUT-meter reading, as this widget's own render-time clock
/// will judge it (bead pico-link-du0, design section 21 E17/C8). A
/// hero-local type, deliberately not `crate::app::OutLevelSample`
/// directly — same "the widget stays decoupled from `BtModel`" shape
/// [`CodecStatus`]/[`BitrateStatus`] already use; `render::home` is the
/// only place that translates live model data into this widget's own
/// vocabulary (see that module's `HomeView::new`).
///
/// `peak_l`/`peak_r`/`rms_l`/`rms_r`/`hold_l`/`hold_r` are linear 0-255
/// (255 == full-scale PCM / clipping). `received_at` is what
/// [`HeroStatusView::render`] and [`HeroStatusView::redraw_after`]
/// compare against [`RenderCtx::now`] to decide whether this reading is
/// still live or has gone stale — see [`OUT_LEVEL_STALE_AFTER`]'s doc
/// comment for why that comparison, not a boolean C sends, is the
/// mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutLevelDisplay {
    pub peak_l: u8,
    pub peak_r: u8,
    pub rms_l: u8,
    pub rms_r: u8,
    pub hold_l: u8,
    pub hold_r: u8,
    pub received_at: Instant,
    /// Release-ballistic attack anchor (bead pico-link-ajj, design
    /// requirement C) -- a field-for-field carry of
    /// `crate::app::OutLevelSample`'s own anchor fields; see
    /// [`crate::app::decay_peak`]'s doc comment for what this widget does
    /// with it at render time.
    pub attack_peak_l: u8,
    pub attack_peak_r: u8,
    pub attack_peak_l_at: Instant,
    pub attack_peak_r_at: Instant,
}

/// Who most recently drove [`HeroVolume`]'s reading -- a hero-local
/// two-way collapse of [`crate::app::VolumeSource`]'s three-way domain
/// enum (design `.planning/design/2026-09-07-volume-on-display.md`
/// section 4.2), deliberately not `crate::app::VolumeSource` directly:
/// same "the widget stays decoupled from `BtModel`" shape
/// [`OutLevelDisplay`]'s doc comment already establishes. This widget's
/// only use for the source is naming where to unmute, which only ever distinguishes "the host did
/// this" from everything else -- `Sink`/`Device` read identically here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeroVolumeSource {
    /// The USB host's feature-unit volume (the OS output slider) --
    /// "MUTED ON THE COMPUTER".
    Host,
    /// Anything else (the headphones' own dial today; a future on-device
    /// control) -- "MUTED ON THE HEADPHONES".
    Other,
}

/// One live volume reading, as this widget renders it -- `percent` is
/// already in the 0..100 display domain (see
/// [`crate::app::VolumeState::percent`]; this widget never sees the raw
/// 0..127 AVRCP level, matching design section 3's "never leak the
/// transport domain onto the screen" rule). Feeds both the status
/// line (via [`HeroStatusView::chrome_contribution`]) and this widget's
/// muted, volume-zero and volume-step states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeroVolume {
    pub percent: u8,
    pub muted: bool,
    pub source: HeroVolumeSource,
}

/// The Home track card's content -- already text-sanitised by
/// [`crate::app::now_playing::NowPlaying`]; `None` on the view means no
/// helper / no track / HOME BLOCK off, and Home then draws no card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackBlock {
    pub title: String,
    pub artist: Option<String>,
    /// `true` Playing, `false` Paused (or Stopped inside its grace window).
    pub playing: bool,
    /// `(position_ms, duration_ms)` as of the projection instant; `None`
    /// omits the bar and the times (streams, unknown position).
    pub progress: Option<(u32, u32)>,
}

impl TrackBlock {
    /// `(elapsed, total)` whole seconds: all that the bar and times draw.
    fn seconds(&self) -> Option<(u32, u32)> {
        let (pos, dur) = self.progress.filter(|&(_, dur)| dur >= 1000)?;
        Some((pos.min(dur) / 1000, dur / 1000))
    }

    /// Time until the elapsed second next changes, while Playing at rate 1.
    fn until_next_second(&self) -> Option<Duration> {
        let (pos, dur) = self.progress.filter(|_| self.playing && self.seconds().is_some())?;
        (pos < dur).then(|| Duration::from_millis(u64::from((1000 - pos % 1000).max(20))))
    }
}

/// `m:ss`, or `h:mm:ss` from an hour up.
fn clock(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// HD voice as the hero draws it (bead `pico-link-1q4u.9`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeroVoice {
    Starting,
    /// `quality` is the headline ("Voice 16 kHz").
    On { quality: &'static str },
    Stopping,
}

/// The headset microphone's meter reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicLevelDisplay {
    pub received_at: Instant,
    pub attack_peak: u8,
    pub attack_peak_at: Instant,
}

/// Why nothing can be heard. Muted outranks volume zero, which outranks the
/// volume step and a codec fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Silenced {
    Muted(HeroVolumeSource),
    /// 0% and not muted: in practice only the headphones' own dial.
    VolumeZero,
}

impl Silenced {
    /// Why this reading is silent, if it is: muted outranks volume zero.
    pub(crate) fn of(volume: HeroVolume) -> Option<Self> {
        if volume.muted {
            Some(Self::Muted(volume.source))
        } else if volume.percent == 0 {
            Some(Self::VolumeZero)
        } else {
            None
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Muted(HeroVolumeSource::Host) => "MUTED ON THE COMPUTER",
            Self::Muted(HeroVolumeSource::Other) => "MUTED ON THE HEADPHONES",
            Self::VolumeZero => VOLUME_ZERO_LABEL,
        }
    }

    /// The remedy: the long form, and the one for a narrow face.
    fn help(self) -> [&'static str; 2] {
        match self {
            Self::Muted(HeroVolumeSource::Host) => ["Unmute on the computer to hear audio.", "Unmute on the computer."],
            Self::Muted(HeroVolumeSource::Other) => ["Unmute on the headphones to hear audio.", "Unmute on the headphones."],
            Self::VolumeZero => ["Turn up the headphones to hear audio.", "Turn up the headphones."],
        }
    }
}

/// The label row's colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LabelTone {
    Accent,
    Warn,
    Quiet,
}

/// What stands on the number's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Main {
    Number { digits: String, unit: &'static str, dim: bool },
    /// Voice mode and its transitions.
    Words { headline: &'static str, hint: Option<&'static str>, dim: bool },
    NoLink,
}

/// What stands on the meter's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Meter([MeterRow; 2]),
    Help(Silenced),
    VolumeBar(u8),
    Empty,
}

/// The letter spacing before glyph `index` of a label-row qualifier: the
/// mocks track it like the label, 1.2px a glyph.
fn qualifier_tracking(index: usize) -> u32 {
    (index as u32 * 6) / 5
}

/// The drawn width of a label row, unclipped.
fn label_row_width(label: &str, qualifier: Option<&str>) -> u32 {
    let caption = face(Role::Caption);
    let extra = qualifier.map_or(0, |text| {
        let glyphs: u32 = text.char_indices().map(|(start, ch)| caption.width(&text[start..start + ch.len_utf8()])).sum();
        QUALIFIER_GAP as u32 + glyphs + qualifier_tracking(text.chars().count().saturating_sub(1))
    });
    face(Role::Label).width(label) + extra
}

/// The top block as drawn at one instant.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Top {
    label: String,
    tone: LabelTone,
    qualifier: Option<String>,
    main: Main,
    slot: Slot,
}

/// The Home status face's widget. Not focusable: Home has no focusable list.
pub struct HeroStatusView {
    device_name: String,
    status: CodecStatus,
    volume: Option<HeroVolume>,
    /// While `now` is before this, the volume takes over the number.
    volume_step_until: Option<Instant>,
    stat_line: Option<String>,
    /// Follows `stat_line` and survives its truncation.
    stat_suffix: Option<String>,
    out_level: Option<OutLevelDisplay>,
    /// The Home fault strip's data source (design
    /// `.planning/design/2026-09-07-home-fault-strip.md`). Freshness tiers
    /// and retirement are derived at render time.
    fault_log: FaultLog,
    /// The Home track card, `None` = absent.
    track: Option<TrackBlock>,
    /// Status-line battery gauge; the body never draws it.
    battery: Option<BatteryChrome>,
    /// `None` outside voice mode and its transitions.
    voice: Option<HeroVoice>,
    /// Drawn only in [`HeroVoice::On`].
    mic_level: Option<MicLevelDisplay>,
    /// The link's sample rate as text (`96 kHz`), set only while USB audio is
    /// Hi-res (bead `pico-link-f1rf.6`); `None` leaves the label row as it was.
    rate: Option<String>,
}

impl HeroStatusView {
    #[must_use]
    pub fn new(device_name: impl Into<String>, status: CodecStatus) -> Self {
        Self {
            device_name: device_name.into(),
            status,
            volume: None,
            volume_step_until: None,
            stat_line: None,
            stat_suffix: None,
            out_level: None,
            fault_log: FaultLog::default(),
            track: None,
            battery: None,
            voice: None,
            mic_level: None,
            rate: None,
        }
    }

    /// Shows the link's sample rate as a label-row qualifier (`96 kHz`); only
    /// Home in Hi-res mode passes one. A fallback reason or voice replaces it.
    #[must_use]
    pub fn with_rate(mut self, rate: Option<String>) -> Self {
        self.rate = rate;
        self
    }

    /// The live volume reading; `None` shows no volume anywhere.
    #[must_use]
    pub fn with_volume(mut self, volume: Option<HeroVolume>) -> Self {
        self.volume = volume;
        self
    }

    /// Shows the volume in the number's place until `until`.
    #[must_use]
    pub fn with_volume_step(mut self, until: Option<Instant>) -> Self {
        self.volume_step_until = until;
        self
    }

    /// The headphone battery percent for the status-line gauge.
    #[must_use]
    pub fn with_battery(mut self, percent: Option<u8>) -> Self {
        self.battery = percent.map(BatteryChrome::from_percent);
        self
    }

    /// The FX line.
    #[must_use]
    pub fn with_stat_line(mut self, line: impl Into<String>) -> Self {
        self.stat_line = Some(line.into());
        self
    }

    /// Appended to the stat line; the line is ellipsised to make room.
    #[must_use]
    pub fn with_stat_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.stat_suffix = Some(suffix.into());
        self
    }

    /// The OUT level reading. `None`, or a reading older than
    /// [`OUT_LEVEL_STALE_AFTER`] at render time, leaves the meter blank.
    #[must_use]
    pub fn with_out_level(mut self, level: Option<OutLevelDisplay>) -> Self {
        self.out_level = level;
        self
    }

    /// A raw [`FaultLog`] snapshot; an empty one draws nothing at all.
    #[must_use]
    pub fn with_fault_log(mut self, log: FaultLog) -> Self {
        self.fault_log = log;
        self
    }

    /// The Home track card. `None` draws nothing.
    #[must_use]
    pub fn with_track(mut self, track: Option<TrackBlock>) -> Self {
        self.track = track;
        self
    }

    #[must_use]
    pub fn with_voice(mut self, voice: Option<HeroVoice>) -> Self {
        self.voice = voice;
        self
    }

    #[must_use]
    pub fn with_mic_level(mut self, level: Option<MicLevelDisplay>) -> Self {
        self.mic_level = level;
        self
    }

    fn voice_on(&self) -> bool {
        matches!(self.voice, Some(HeroVoice::On { .. }))
    }

    fn no_link(&self) -> bool {
        self.status == CodecStatus::NoLink
    }

    /// The mic reading the meter draws at `now`, if any.
    fn live_mic_level(&self, now: Instant) -> Option<MicLevelDisplay> {
        self.mic_level.filter(|level| self.voice_on() && now.saturating_duration_since(level.received_at) < OUT_LEVEL_STALE_AFTER)
    }

    /// A track needs a link: without one the no-link help has its rows.
    fn track_shown(&self) -> Option<&TrackBlock> {
        self.track.as_ref().filter(|_| !self.no_link())
    }

    /// Whether the OUT meter has a live (fresh) reading at `now`.
    fn live_out_level(&self, now: Instant) -> Option<OutLevelDisplay> {
        self.out_level.filter(|level| now.saturating_duration_since(level.received_at) < OUT_LEVEL_STALE_AFTER)
    }

    /// Playing, but no PCM for [`TRACK_NO_PCM_AFTER`]: hollow state glyph.
    fn track_hollow(&self, track: &TrackBlock, now: Instant) -> bool {
        track.playing
            && self.out_level.as_ref().map_or(true, |level| now.saturating_duration_since(level.received_at) >= TRACK_NO_PCM_AFTER)
    }

    /// The track the card shows at `now`: the fault panel takes its place.
    fn card(&self, now: Instant) -> Option<&TrackBlock> {
        self.track_shown().filter(|_| !self.fault_log.has_visible_entry(now))
    }

    /// What the fault panel shows at `now`; `None` when no fault is visible.
    ///
    /// Keys are listed first-seen first, so a new one lands below the others
    /// and never moves them. Past [`FAULT_ROWS`] keys the last row counts the
    /// rest.
    fn fault_panel(&self, now: Instant) -> Option<FaultPanel> {
        let (keys, count) = visible_fault_keys(&self.fault_log, now);
        if count == 0 {
            return None;
        }
        let named = if count > FAULT_ROWS { FAULT_ROWS - 1 } else { count };
        let mut rows = [None; FAULT_ROWS];
        for (slot, key) in rows.iter_mut().zip(keys.into_iter().take(named).flatten()) {
            let entry = self.fault_log.entry(key).expect("visible_fault_keys only returns populated keys");
            *slot = Some(FaultRow {
                key,
                tier: FaultTier::of(now, entry.last_seen),
                count: u32::from(entry.count).min(FAULT_COUNT_CAP + 1),
                last_seen: entry.last_seen,
            });
        }
        Some(FaultPanel { rows, more: count - named })
    }

    /// The card's state glyph at `now`.
    fn track_glyph(&self, track: &TrackBlock, now: Instant) -> Icon {
        if !track.playing {
            Icon::Pause
        } else if self.track_hollow(track, now) {
            Icon::PlayOutline
        } else {
            Icon::Play
        }
    }

    /// The FX line needs a link too.
    fn stat_shown(&self) -> Option<&str> {
        self.stat_line.as_deref().filter(|_| !self.no_link())
    }

    fn silenced(&self) -> Option<Silenced> {
        Silenced::of(self.volume?)
    }

    /// The volume shown in the number's place at `now`.
    fn volume_step(&self, now: Instant) -> Option<u8> {
        let live = self.volume_step_until.is_some_and(|until| now < until) && !self.no_link() && self.silenced().is_none();
        self.volume.filter(|_| live).map(|volume| volume.percent)
    }

    /// Whether the codec link is in the fallback state.
    #[must_use]
    pub fn is_fallback(&self) -> bool {
        matches!(&self.status, CodecStatus::Connected { fallback: Some(_), .. })
    }

    /// The meter's two rules at `now`: left and right, or in voice mode the
    /// mono host mix and the microphone. The bar is the attack anchor decayed
    /// to `now`; a missing or stale reading is a blank rule.
    fn meter_rows(&self, now: Instant) -> [MeterRow; 2] {
        let out = self.live_out_level(now);
        let decayed = |peak, at| crate::app::decay_peak(peak, now.saturating_duration_since(at));
        if self.voice_on() {
            let host = out.map(|level| {
                let (peak, hold) = mono_out(&level, now);
                MeterRow::from_levels(peak, hold)
            });
            let mic = self.live_mic_level(now).map(|mic| MeterRow::from_levels(decayed(mic.attack_peak, mic.attack_peak_at), 0));
            [host.unwrap_or_default(), mic.unwrap_or_default()]
        } else {
            out.map_or_else(Default::default, |level| {
                [
                    MeterRow::from_levels(decayed(level.attack_peak_l, level.attack_peak_l_at), level.hold_l),
                    MeterRow::from_levels(decayed(level.attack_peak_r, level.attack_peak_r_at), level.hold_r),
                ]
            })
        }
    }

    /// Resolves what the top block shows at `now`.
    fn top(&self, now: Instant) -> Top {
        let CodecStatus::Connected { word, fallback, bitrate } = &self.status else {
            return Top { label: String::from(NO_LINK_LABEL), tone: LabelTone::Quiet, qualifier: None, main: Main::NoLink, slot: Slot::Empty };
        };
        if let Some(percent) = self.volume_step(now) {
            return Top {
                label: String::from(VOLUME_LABEL),
                tone: LabelTone::Accent,
                qualifier: None,
                main: Main::Number { digits: percent.to_string(), unit: "%", dim: false },
                slot: Slot::VolumeBar(percent),
            };
        }
        let silenced = self.silenced();
        let main = match self.voice {
            Some(HeroVoice::Starting) => Main::Words { headline: VOICE_STARTING_TEXT, hint: None, dim: true },
            Some(HeroVoice::Stopping) => Main::Words { headline: VOICE_STOPPING_TEXT, hint: None, dim: true },
            Some(HeroVoice::On { quality }) => {
                Main::Words { headline: quality, hint: silenced.is_none().then_some(VOICE_HINT_TEXT), dim: silenced.is_some() }
            }
            None => {
                let (digits, live) = match bitrate {
                    BitrateStatus::Idle { .. } => (String::from("–"), false),
                    BitrateStatus::Kbps { kbps, .. } => (kbps.to_string(), true),
                };
                Main::Number { digits, unit: "kbps", dim: !live || silenced.is_some() }
            }
        };
        let switching = matches!(self.voice, Some(HeroVoice::Starting | HeroVoice::Stopping));
        let slot = match silenced {
            Some(why) => Slot::Help(why),
            None if switching => Slot::Empty,
            None => Slot::Meter(self.meter_rows(now)),
        };
        if let Some(why) = silenced {
            return Top { label: String::from(why.label()), tone: LabelTone::Warn, qualifier: None, main, slot };
        }
        // An A2DP codec fallback says nothing about the voice link.
        let fallback = fallback.as_ref().filter(|_| !self.voice_on());
        let qualifier = if self.voice_on() {
            Some(String::from(VOICE_QUALIFIER))
        } else if let Some(reason) = fallback {
            Some(reason.to_uppercase())
        } else {
            let (BitrateStatus::Idle { adaptive } | BitrateStatus::Kbps { adaptive, .. }) = *bitrate;
            link_qualifier(self.rate.as_deref(), adaptive && self.voice.is_none())
        };
        let tone = if switching {
            LabelTone::Quiet
        } else if fallback.is_some() {
            LabelTone::Warn
        } else {
            LabelTone::Accent
        };
        Top { label: word.clone(), tone, qualifier, main, slot }
    }

    /// The widest the label row gets while the link stays as it is: the codec
    /// word with its qualifier, or `VOLUME` during a step. Live values and
    /// passing states do not enter it, so the layout does not move with them.
    fn resting_row_width(&self) -> u32 {
        let CodecStatus::Connected { word, fallback, bitrate } = &self.status else {
            return 0;
        };
        let (BitrateStatus::Idle { adaptive } | BitrateStatus::Kbps { adaptive, .. }) = *bitrate;
        let reason;
        let link;
        let qualifier = if self.voice_on() {
            Some(VOICE_QUALIFIER)
        } else if let Some(why) = fallback {
            reason = why.to_uppercase();
            Some(reason.as_str())
        } else {
            link = link_qualifier(self.rate.as_deref(), adaptive);
            link.as_deref()
        };
        label_row_width(word, qualifier).max(label_row_width(VOLUME_LABEL, None))
    }

    /// Where everything goes for a face `width` wide showing `top`, and the
    /// FX text: beside the label in [`COMPACT`], on its own line in
    /// [`WRAPPED`].
    ///
    /// The name wraps when it does not fit beside the resting row, or beside
    /// a longer muted or volume-zero label.
    fn arrange(&self, width: u32, top: &Top) -> (&'static Layout, Option<String>) {
        let Some(line) = self.stat_shown() else {
            return (&COMPACT, None);
        };
        let caption = face(Role::Caption);
        let suffix = self.stat_suffix.as_deref().unwrap_or_default();
        let room = width.saturating_sub(2 * TEXT_X as u32);
        let row = self.resting_row_width().max(label_row_width(&top.label, top.qualifier.as_deref()));
        if row + FX_GAP + caption.width(line) + caption.width(suffix) <= room {
            return (&COMPACT, Some(format!("{line}{suffix}")));
        }
        let line = caption.ellipsize(line, room.saturating_sub(caption.width(suffix)));
        (&WRAPPED, Some(format!("{line}{suffix}")))
    }

    /// Folds the card and the fault strip: everything under
    /// [`Layout::lower_top`] except the card's progress.
    ///
    /// Takes `now` only to derive the fault strip's tier/visibility and the
    /// track glyph's state.
    fn lower_paint_key(&self, now: Instant) -> PaintKey {
        let key = PaintKey::of(LOWER_KEY_SEED);

        // Progress is its own region, and time enters only as the quantised
        // glyph state, never a timestamp.
        let key = match self.card(now) {
            None => key.fold(0),
            Some(track) => key
                .fold(1)
                .fold_str(&track.title)
                .fold_opt_str(track.artist.as_deref())
                .fold(self.track_glyph(track, now) as u64)
                .fold(u64::from(track.seconds().is_some())),
        };

        // The panel folds what it draws: never a timestamp, which would change
        // the key every microsecond and repaint every frame.
        let Some(panel) = self.fault_panel(now) else {
            return key.fold(0);
        };
        let key = panel.rows.iter().flatten().fold(key.fold(1), |key, row| {
            key.fold_str(row.key.name()).fold(u64::from(row.tier == FaultTier::Live)).fold(u64::from(row.count))
        });
        key.fold(panel.more as u64)
    }

    /// The card's repaint schedule: the next second while Playing, and the
    /// instant the glyph goes hollow (no PCM for [`TRACK_NO_PCM_AFTER`]).
    /// Nothing scheduled when there is no card or it is paused.
    fn track_redraw_after(&self, now: Instant) -> Option<Duration> {
        let track = self.card(now)?;
        let second = track.until_next_second();
        let hollow = if track.playing && !self.track_hollow(track, now) {
            self.out_level.as_ref().map(|level| (level.received_at + TRACK_NO_PCM_AFTER).saturating_duration_since(now))
        } else {
            None
        };
        [second, hollow].into_iter().flatten().min()
    }

    /// The fault panel's repaint schedule: the next tier boundary of a named
    /// row, at most a second away so a rising count is seen. Nothing while the
    /// panel is absent.
    fn fault_redraw_after(&self, now: Instant) -> Option<Duration> {
        let panel = self.fault_panel(now)?;
        let boundary = panel.rows.iter().flatten().map(|row| {
            let window = match row.tier {
                FaultTier::Live => crate::run::FAULT_LIVE_WINDOW,
                FaultTier::Recent => crate::run::FAULT_RETIRE,
            };
            (row.last_seen + window).saturating_duration_since(now)
        });
        boundary.chain([Duration::from_secs(1)]).min()
    }
}

/// Voice mode's single OUT column: the louder channel, decayed to `now`, and
/// the louder hold cap.
fn mono_out(level: &OutLevelDisplay, now: Instant) -> (u8, u8) {
    let l = crate::app::decay_peak(level.attack_peak_l, now.saturating_duration_since(level.attack_peak_l_at));
    let r = crate::app::decay_peak(level.attack_peak_r, now.saturating_duration_since(level.attack_peak_r_at));
    (l.max(r), level.hold_l.max(level.hold_r))
}

/// `top..top + height` rows of `area`.
fn rows_of(area: Rectangle, (top, height): (i32, u32)) -> Rectangle {
    Rectangle::new(area.top_left + Point::new(0, top), Size::new(area.size.width, height))
}

fn draw_label_row(c: &mut Canvas<'_>, area: Rectangle, layout: &Layout, top: &Top, fx: Option<&str>) {
    if !c.needs(rows_of(area, layout.label_rows)) {
        return;
    }
    let at = |x| area.top_left + Point::new(x, layout.label_baseline);
    let right = area.size.width as i32 - TEXT_X;
    let colour = match top.tone {
        LabelTone::Accent => ink::of(c.accent(), ink::PRIMARY),
        LabelTone::Warn => ink::of(ink::WARN, ink::PRIMARY),
        LabelTone::Quiet => ink::of(ink::INK, ink::HALF),
    };
    let label = face(Role::Label);
    let text = label.ellipsize(&top.label, (right - TEXT_X).max(0) as u32);
    let width = label.draw(c, &text, at(TEXT_X), Anchor::LeftBaseline, colour) as i32;
    if let Some(qualifier) = &top.qualifier {
        let caption = face(Role::Caption);
        let x = TEXT_X + width + QUALIFIER_GAP;
        let room = ((right - x).max(0) as u32).saturating_sub(qualifier_tracking(qualifier.chars().count()));
        let text = caption.ellipsize(qualifier, room);
        let mut pen = x;
        for (i, (start, ch)) in text.char_indices().enumerate() {
            let glyph = &text[start..start + ch.len_utf8()];
            caption.draw(c, glyph, at(pen + qualifier_tracking(i) as i32), Anchor::LeftBaseline, ink::of(ink::INK, ink::TERTIARY));
            pen += caption.width(glyph) as i32;
        }
    }
    if let Some(fx) = fx {
        face(Role::Caption).draw(c, fx, at(right), Anchor::RightBaseline, ink::of(ink::INK, ink::HINT));
    }
}

fn draw_main(c: &mut Canvas<'_>, area: Rectangle, layout: &Layout, main: &Main) {
    let at = |x, y| area.top_left + Point::new(x, y);
    let full_width = area.size.width as i32 - 2 * TEXT_X;
    match main {
        Main::Number { digits, unit, dim } => {
            if !c.needs(rows_of(area, layout.main_rows)) {
                return;
            }
            let percent = *unit == "%";
            let (number_alpha, unit_alpha) = match (*dim, percent) {
                (true, _) => (ink::OFF, ink::SEPARATOR),
                (false, true) => (ink::PRIMARY, ink::HALF),
                (false, false) => (ink::PRIMARY, ink::NAV_VALUE),
            };
            let width = face(Role::Hero).draw(c, digits, at(NUMBER_X, layout.number_baseline), Anchor::LeftBaseline, ink::of(ink::INK, number_alpha)) as i32;
            let (role, gap) = if percent { (Role::Title, PERCENT_GAP) } else { (Role::RowLight, UNIT_GAP) };
            face(role).draw(c, unit, at(NUMBER_X + width + gap, layout.number_baseline), Anchor::LeftBaseline, ink::of(ink::INK, unit_alpha));
        }
        Main::Words { headline, hint, dim } => {
            if !c.needs(rows_of(area, layout.main_rows)) {
                return;
            }
            let alpha = if *dim { ink::HALF } else { ink::PRIMARY };
            face(Role::Display).draw(c, headline, at(HEADLINE_X, layout.headline_baseline), Anchor::LeftBaseline, ink::of(ink::INK, alpha));
            if let Some(hint) = hint {
                let small = face(Role::Small);
                let text = small.ellipsize(hint, full_width.max(0) as u32);
                small.draw(c, &text, at(TEXT_X, layout.voice_hint_baseline), Anchor::LeftBaseline, ink::of(ink::INK, ink::SECONDARY));
            }
        }
        Main::NoLink => {
            let role = if area.size.width >= LARGE_HEADLINE_MIN_WIDTH { Role::Headline } else { Role::Display };
            face(role).draw(c, NO_LINK_HEADLINE, at(HEADLINE_X, layout.headline_baseline), Anchor::LeftBaseline, ink::of(ink::INK, ink::PRIMARY));
            let meta = face(Role::Meta);
            let width = (area.size.width as i32 - 40).max(0) as u32;
            for (line, text) in meta.wrap(NO_LINK_HELP, width, 3).iter().enumerate() {
                let y = NO_LINK_HELP_BASELINE + line as i32 * NO_LINK_HELP_PITCH;
                meta.draw(c, text, at(TEXT_X, y), Anchor::LeftBaseline, ink::of(ink::INK, ink::SECONDARY));
            }
        }
    }
}

fn draw_slot(c: &mut Canvas<'_>, area: Rectangle, layout: &Layout, slot: Slot) {
    if !c.needs(rows_of(area, layout.slot_rows)) {
        return;
    }
    let width = (area.size.width as i32 - 2 * TEXT_X).max(0) as u32;
    match slot {
        Slot::Meter(rows) => draw_meter(c, area.top_left + Point::new(TEXT_X, layout.meter_top), area.size.width, rows),
        Slot::Help(why) => {
            let small = face(Role::Small);
            let [long, short] = why.help();
            let text = small.ellipsize(if small.width(long) <= width { long } else { short }, width);
            small.draw(c, &text, area.top_left + Point::new(TEXT_X, layout.help_baseline), Anchor::LeftBaseline, ink::of(ink::WARN, ink::VOLUME));
        }
        Slot::VolumeBar(percent) => {
            let track = Rectangle::new(area.top_left + Point::new(TEXT_X, layout.meter_top), Size::new(width, VOLUME_BAR_HEIGHT));
            c.fill_rrect(track, 3 * 16, Paint::Ink(ink::of(ink::INK, ink::percent(14))));
            let fill = (width * u32::from(percent) + 50) / 100;
            if fill > 0 {
                c.fill_rrect(Rectangle::new(track.top_left, Size::new(fill, VOLUME_BAR_HEIGHT)), 3 * 16, Paint::Ink(ink::of(ink::INK, ink::PRIMARY)));
            }
        }
        Slot::Empty => {}
    }
}

/// The card's lift, hairline, thumbnail and two text lines, and its progress
/// when the track has one.
fn draw_card(c: &mut Canvas<'_>, area: Rectangle, layout: &Layout, track: &TrackBlock, glyph: Icon) {
    let at = |x, y| area.top_left + Point::new(x, y);
    let card = Rectangle::new(at(CARD_X, layout.lower_top), Size::new((area.size.width as i32 - 2 * CARD_X).max(0) as u32, layout.card_height));
    if !c.needs(card) {
        return;
    }
    c.fill_rrect(card, CARD_RADIUS_16, Paint::Lift(Lift::Panel));
    c.stroke_rrect(card, CARD_RADIUS_16, 16, ink::of(ink::INK, ink::HAIRLINE));

    // No cover (art off, or none held) gives the text the whole card.
    let thumbnail = c.thumbnail().filter(|_| area.size.width >= THUMB_MIN_WIDTH);
    let x = match thumbnail {
        Some(pixels) => {
            c.image565(Rectangle::new(at(CARD_PAD, layout.thumb_top), Size::new_equal(THUMB_SIDE)), pixels, THUMB_RADIUS_16);
            CARD_PAD + THUMB_SIDE as i32 + THUMB_GAP
        }
        None => CARD_PAD,
    };
    let width = (area.size.width as i32 - CARD_PAD - x).max(0) as u32;

    let line = |c: &mut Canvas<'_>, role, text: &str, baseline, alpha| {
        let f = face(role);
        f.draw(c, &f.ellipsize(text, width), at(x, baseline), Anchor::LeftBaseline, ink::of(ink::INK, alpha));
    };
    line(c, Role::Row, &track.title, layout.title_baseline, ink::PRIMARY);
    if let Some(artist) = &track.artist {
        line(c, Role::Meta, artist, layout.artist_baseline, ink::percent(62));
    }

    c.icon(glyph, at(x, layout.glyph_top), Anchor::LeftBaseline, ink::of(ink::INK, ink::ROW_VALUE));
    let Some((elapsed, total)) = track.seconds() else {
        return;
    };
    let bar = Rectangle::new(at(x, layout.bar_top), Size::new(width, BAR_HEIGHT));
    c.fill_rrect(bar, 24, Paint::Ink(ink::of(ink::INK, ink::TRACK)));
    let fill = ((u64::from(elapsed) * u64::from(width) + u64::from(total) / 2) / u64::from(total)) as u32;
    if fill > 0 {
        c.fill_rrect(Rectangle::new(bar.top_left, Size::new(fill, BAR_HEIGHT)), 24, Paint::Ink(ink::of(ink::INK, ink::PRIMARY)));
    }
    let mono = face(Role::Mono);
    mono.draw(c, &clock(elapsed), at(x + ELAPSED_X, layout.time_baseline), Anchor::LeftBaseline, ink::of(ink::INK, ink::SECONDARY));
    let remaining = format!("-{}", clock(total - elapsed));
    mono.draw(c, &remaining, at(x + width as i32, layout.time_baseline), Anchor::RightBaseline, ink::of(ink::INK, ink::HINT));
}

/// A fault's freshness. A retired key is not in [`visible_fault_keys`] at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FaultTier {
    Live,
    Recent,
}

impl FaultTier {
    fn of(now: Instant, last_seen: Instant) -> Self {
        if now.saturating_duration_since(last_seen) < crate::run::FAULT_LIVE_WINDOW {
            FaultTier::Live
        } else {
            FaultTier::Recent
        }
    }
}

/// The largest count shown as itself.
const FAULT_COUNT_CAP: u32 = 99;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FaultRow {
    key: FaultKey,
    tier: FaultTier,
    /// Saturated one past [`FAULT_COUNT_CAP`].
    count: u32,
    last_seen: Instant,
}

/// What the fault panel draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FaultPanel {
    rows: [Option<FaultRow>; FAULT_ROWS],
    /// Visible keys without a row of their own.
    more: usize,
}

fn fault_icon(class: FaultGlyphClass) -> Icon {
    match class {
        FaultGlyphClass::Filled => Icon::FaultUp,
        FaultGlyphClass::Starved => Icon::FaultDown,
        FaultGlyphClass::Neutral => Icon::FaultSquare,
    }
}

/// The count column's text; a count of one is not worth saying.
fn fault_count_text(count: u32) -> Option<String> {
    match count {
        0 | 1 => None,
        n if n > FAULT_COUNT_CAP => Some(format!("×{FAULT_COUNT_CAP}+")),
        n => Some(format!("×{n}")),
    }
}

/// The alert lift and its rows: mark and name in the state colour, count at
/// the right.
fn draw_fault_panel(c: &mut Canvas<'_>, area: Rectangle, panel: &FaultPanel) {
    let at = |x, y| area.top_left + Point::new(x, y);
    let width = (area.size.width as i32 - 2 * PANEL_X).max(0) as u32;
    let rect = Rectangle::new(at(PANEL_X, PANEL_TOP), Size::new(width, PANEL_HEIGHT));
    if !c.needs(rect) {
        return;
    }
    c.fill_rrect(rect, PANEL_RADIUS_16, Paint::Lift(Lift::Alert));

    let name = face(Role::Meta);
    let mono = face(Role::MonoL);
    for (row, &baseline) in panel.rows.iter().zip(&FAULT_BASELINES) {
        let Some(row) = row else { continue };
        let rgb = match row.key.severity() {
            FaultSeverity::Audible => ink::ERR,
            FaultSeverity::Concealed => ink::WARN,
        };
        let (alpha, count_alpha) = match row.tier {
            FaultTier::Live => (ink::PRIMARY, FAULT_COUNT_ALPHA),
            FaultTier::Recent => (FAULT_RECENT_ALPHA, FAULT_RECENT_ALPHA),
        };
        c.icon(fault_icon(row.key.glyph()), at(FAULT_ICON_X, baseline), Anchor::LeftBaseline, ink::of(rgb, alpha));
        name.draw(c, row.key.name(), at(FAULT_NAME_X, baseline), Anchor::LeftBaseline, ink::of(rgb, alpha));
        if let Some(count) = fault_count_text(row.count) {
            let right = area.size.width as i32 - FAULT_COUNT_INSET;
            mono.draw(c, &count, at(right, baseline), Anchor::RightBaseline, ink::of(rgb, count_alpha));
        }
    }
    if panel.more > 0 {
        let text = format!("+{} more", panel.more);
        let baseline = FAULT_BASELINES[FAULT_ROWS - 1];
        name.draw(c, &text, at(FAULT_NAME_X, baseline), Anchor::LeftBaseline, ink::text(ink::SECONDARY));
    }
}

/// Every non-retired key of `log`, first-seen ascending. A fixed array: there
/// are few keys, and this runs on the render path.
fn visible_fault_keys(log: &FaultLog, now: Instant) -> ([Option<FaultKey>; FaultKey::ALL.len()], usize) {
    let mut keys = [None; FaultKey::ALL.len()];
    let mut count = 0;
    for key in FaultKey::ALL {
        if let Some(entry) = log.entry(key) {
            if now.saturating_duration_since(entry.last_seen) < crate::run::FAULT_RETIRE {
                keys[count] = Some(key);
                count += 1;
            }
        }
    }
    // Unstable sort (no 4 KB driftsort frame on the main stack, fl24.2); the
    // `ALL` position tiebreak keeps equal first-seen keys in the stable order.
    keys[..count].sort_unstable_by_key(|key| {
        let key = key.expect("populated above");
        (log.entry(key).expect("just confirmed present").first_seen.as_micros(), FaultKey::ALL.iter().position(|k| *k == key))
    });
    (keys, count)
}

impl HeroStatusView {
    /// [`Widget::render`], on a canvas already clipped to `area`.
    fn render_clipped(&self, area: Rectangle, ctx: &RenderCtx, clipped: &mut Canvas<'_>) {
        let top = self.top(ctx.now());
        let (layout, fx) = self.arrange(area.size.width, &top);
        let (beside, wrapped) = if *layout == COMPACT { (fx.as_deref(), None) } else { (None, fx.as_deref()) };
        draw_label_row(clipped, area, layout, &top, beside);
        draw_main(clipped, area, layout, &top.main);
        draw_slot(clipped, area, layout, top.slot);

        if let Some(fx) = wrapped.filter(|_| clipped.needs(rows_of(area, layout.fx_rows))) {
            let at = area.top_left + Point::new(TEXT_X, layout.fx_baseline);
            face(Role::Caption).draw(clipped, fx, at, Anchor::LeftBaseline, ink::of(ink::INK, ink::HINT));
        }

        // Below the top block: the card, or the fault panel in its place.
        if let Some(track) = self.card(ctx.now()) {
            draw_card(clipped, area, layout, track, self.track_glyph(track, ctx.now()));
        }
        if let Some(panel) = self.fault_panel(ctx.now()) {
            draw_fault_panel(clipped, area, &panel);
        }
    }
}

impl Widget for HeroStatusView {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        constraints
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        target.with_clip(area, |clipped| self.render_clipped(area, ctx, clipped));
        Ok(())
    }

    /// One region per element, so a meter tick, a bitrate change or a
    /// progress step damages only its own rows. The first covers everything
    /// and changes only when the link comes or goes.
    ///
    /// The meter folds its drawn segments, never the clock or the sample's
    /// age, so a tick that lights nothing new costs nothing.
    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        let top = self.top(ctx.now());
        let (layout, fx) = self.arrange(area.size.width, &top);
        let mut plan = PaintPlan::new(area);
        plan.push(area, PaintKey::of(FRAME_KEY_SEED).fold(u64::from(self.no_link())).fold(u64::from(*layout == WRAPPED)));

        let label = PaintKey::of(LABEL_KEY_SEED)
            .fold_str(&top.label)
            .fold(top.tone as u64)
            .fold_opt_str(top.qualifier.as_deref())
            .fold_opt_str(fx.as_deref().filter(|_| *layout == COMPACT));
        plan.push(rows_of(area, layout.label_rows), label);

        let main = PaintKey::of(MAIN_KEY_SEED);
        let main = match &top.main {
            Main::Number { digits, unit, dim } => main.fold(0).fold_str(digits).fold_str(unit).fold(u64::from(*dim)),
            Main::Words { headline, hint, dim } => main.fold(1).fold_str(headline).fold_opt_str(*hint).fold(u64::from(*dim)),
            Main::NoLink => main.fold(2),
        };
        plan.push(rows_of(area, layout.main_rows), main);

        let slot = PaintKey::of(SLOT_KEY_SEED);
        let slot = match top.slot {
            Slot::Meter(_) => slot.fold(0),
            Slot::Help(why) => slot.fold(1).fold_str(why.label()),
            Slot::VolumeBar(percent) => slot.fold(2).fold(u64::from(percent)),
            Slot::Empty => slot.fold(3),
        };
        plan.push(rows_of(area, layout.slot_rows), slot);

        let meter = PaintKey::of(METER_PAINT_KEY_SEED);
        let meter = match top.slot {
            Slot::Meter([left, right]) => right.fold_into(left.fold_into(meter.fold(1))),
            _ => meter.fold(0),
        };
        plan.push(rows_of(area, (layout.meter_top, METER_REGION_HEIGHT)), meter);

        let wrapped = fx.as_deref().filter(|_| *layout == WRAPPED);
        plan.push(rows_of(area, layout.fx_rows), PaintKey::of(STAT_KEY_SEED).fold_opt_str(wrapped));

        let lower = (layout.lower_top, area.size.height.saturating_sub(layout.lower_top as u32));
        plan.push(rows_of(area, lower), self.lower_paint_key(ctx.now()));
        // The drawn seconds only, never the position in ms.
        let seconds = self.card(ctx.now()).and_then(TrackBlock::seconds);
        let progress = seconds.map_or(0, |(elapsed, total)| (u64::from(total) << 32 | u64::from(elapsed)) + 1);
        plan.push(rows_of(area, layout.progress_rows), PaintKey::of(PROGRESS_KEY_SEED).fold(progress));
        plan
    }
    /// The status line: the device's name, the volume (hidden while the
    /// number shows it) and the battery; plus the fallback flag.
    fn chrome_contribution(&self, ctx: &RenderCtx) -> Option<ChromeContribution> {
        // The status line's name. With no link and nothing to name it
        // says so; otherwise the screen's own title stands.
        let title = match (self.device_name.is_empty(), &self.status) {
            (false, _) => Some(self.device_name.clone()),
            (true, CodecStatus::NoLink) => Some(String::from(NO_DEVICE_TITLE)),
            (true, CodecStatus::Connected { .. }) => None,
        };
        Some(ChromeContribution {
            title,
            fallback: self.is_fallback(),
            volume: self
                .volume
                .filter(|_| self.volume_step(ctx.now()).is_none())
                .map(|volume| VolumeChrome { percent: volume.percent, muted: volume.muted }),
            battery: self.battery,
            ..Default::default()
        })
    }

    /// The next instant something drawn changes with no new event: the meter
    /// decaying or going stale, the volume step ending, a fault aging or the
    /// progress bar stepping.
    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        let now = ctx.now();
        let stale_in = |received_at| {
            let age = now.saturating_duration_since(received_at);
            (age < OUT_LEVEL_STALE_AFTER).then(|| OUT_LEVEL_REFRESH_INTERVAL.min(OUT_LEVEL_STALE_AFTER.saturating_sub(age)))
        };
        let out_level = self.out_level.and_then(|level| stale_in(level.received_at));
        let mic = self.live_mic_level(now).and_then(|mic| stale_in(mic.received_at));
        let volume = self.volume_step(now).and(self.volume_step_until).map(|until| until.saturating_duration_since(now));
        [out_level, mic, volume, self.fault_redraw_after(now), self.track_redraw_after(now)].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use crate::render::backdrop::{Backdrop, Compositor, Resolve};
    use crate::render::damage::Damage;
    use crate::render::FrameBuffer565;
    use super::*;
    use crate::render::theme;
    use crate::platform::Instant;
    use crate::render::widget::FocusEvent;

    const AREA: Rectangle = Rectangle::new(Point::new(0, 0), Size::new(240, 224));

    fn test_ctx() -> RenderCtx {
        RenderCtx::at(Instant::from_micros(0))
    }

    fn nominal() -> HeroStatusView {
        HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 660, adaptive: false } },
        )
        .with_stat_line("USB 48k 24-bit")
    }

    fn render(view: &HeroStatusView) -> FrameBuffer565 {
        let mut fb = FrameBuffer565::new(240, 224);
        Canvas::flat(&mut fb, |c| view.render(AREA, &test_ctx(), c)).unwrap();
        fb
    }

    // --- Not focusable: Home has no focusable list (design section 4's
    // Home exception) --------------------------------------------------

    #[test]
    fn is_not_focusable() {
        assert!(!nominal().is_focusable());
    }

    #[test]
    fn on_focus_is_a_harmless_noop() {
        let mut view = nominal();
        let action = view.on_focus(FocusEvent::Activated);
        assert!(matches!(action, super::super::widget::Action::None));
    }

    // --- What the top block shows --------------------------------------

    impl HeroStatusView {
        /// The same link with an FX line.
        fn clone_with_fx(&self, name: &str) -> Self {
            Self::new(self.device_name.clone(), self.status.clone()).with_stat_line(name)
        }
    }

    fn connected(bitrate: BitrateStatus) -> HeroStatusView {
        HeroStatusView::new("Sony WH-1000XM5", CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate })
    }

    fn fallback() -> HeroStatusView {
        HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected {
                word: String::from("SBC"),
                fallback: Some(String::from("Headphones don't support LDAC")),
                bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false },
            },
        )
    }

    #[allow(clippy::unnecessary_wraps)] // what `with_volume` takes.
    fn volume(percent: u8, muted: bool, source: HeroVolumeSource) -> Option<HeroVolume> {
        Some(HeroVolume { percent, muted, source })
    }

    fn top(view: &HeroStatusView) -> Top {
        view.top(Instant::from_micros(0))
    }

    fn number(digits: &str, unit: &'static str, dim: bool) -> Main {
        Main::Number { digits: String::from(digits), unit, dim }
    }

    #[test]
    fn the_label_row_is_the_codec_word_with_the_adaptive_qualifier() {
        let t = top(&connected(BitrateStatus::Kbps { kbps: 660, adaptive: true }));
        assert_eq!((t.label.as_str(), t.tone, t.qualifier.as_deref()), ("LDAC", LabelTone::Accent, Some("ADAPTIVE")));
        assert_eq!(t.main, number("660", "kbps", false));
        assert_eq!(t.slot, Slot::Meter(Default::default()), "no reading is a blank meter");
    }

    #[test]
    fn a_fallback_is_warn_with_its_reason_never_err() {
        let t = top(&fallback());
        assert_eq!((t.label.as_str(), t.tone), ("SBC", LabelTone::Warn));
        assert_eq!(t.qualifier.as_deref(), Some("HEADPHONES DON'T SUPPORT LDAC"));
    }

    #[test]
    fn idle_is_a_dimmed_dash_never_zero_kbps() {
        assert_eq!(top(&connected(BitrateStatus::Idle { adaptive: false })).main, number("–", "kbps", true));
    }

    #[test]
    fn no_link_has_no_number_and_no_meter() {
        let t = top(&HeroStatusView::new("", CodecStatus::NoLink));
        assert_eq!((t.label.as_str(), t.main, t.slot), (NO_LINK_LABEL, Main::NoLink, Slot::Empty));
    }

    #[test]
    fn muted_names_where_to_unmute_and_replaces_the_meter() {
        for (source, label) in [(HeroVolumeSource::Host, "MUTED ON THE COMPUTER"), (HeroVolumeSource::Other, "MUTED ON THE HEADPHONES")] {
            let t = top(&nominal().with_volume(volume(42, true, source)));
            assert_eq!((t.label.as_str(), t.tone, t.slot), (label, LabelTone::Warn, Slot::Help(Silenced::Muted(source))));
            assert_eq!(t.main, number("660", "kbps", true));
        }
    }

    #[test]
    fn volume_zero_has_its_own_label_and_muted_outranks_it() {
        let zero = top(&nominal().with_volume(volume(0, false, HeroVolumeSource::Other)));
        assert_eq!((zero.label.as_str(), zero.slot), (VOLUME_ZERO_LABEL, Slot::Help(Silenced::VolumeZero)));
        let view = fallback().with_volume(volume(0, true, HeroVolumeSource::Host));
        assert_eq!(top(&view).label, "MUTED ON THE COMPUTER");
        assert!(view.is_fallback());
    }

    #[test]
    fn a_volume_step_takes_the_number_then_gives_it_back() {
        let until = Instant::from_micros(1_500_000);
        let view = nominal().with_volume(volume(62, false, HeroVolumeSource::Host)).with_volume_step(Some(until));
        let during = view.top(Instant::from_micros(0));
        assert_eq!((during.label.as_str(), during.slot), (VOLUME_LABEL, Slot::VolumeBar(62)));
        assert_eq!(during.main, number("62", "%", false));
        assert_eq!(view.top(until).label, "LDAC");

        let chrome = |us| view.chrome_contribution(&at(us)).and_then(|c| c.volume);
        assert_eq!(chrome(0), None, "the status line hides what the number shows");
        assert!(chrome(1_500_000).is_some());
        assert!(view.redraw_after(&at(0)).is_some_and(|d| d <= VOLUME_STEP_SHOWN_FOR));
    }

    #[test]
    fn a_volume_step_never_covers_a_muted_or_unlinked_face() {
        let step = Some(Instant::from_micros(1_500_000));
        let muted = nominal().with_volume(volume(62, true, HeroVolumeSource::Host)).with_volume_step(step);
        assert_eq!(top(&muted).tone, LabelTone::Warn);
        let unlinked = HeroStatusView::new("", CodecStatus::NoLink).with_volume(volume(62, false, HeroVolumeSource::Host)).with_volume_step(step);
        assert_eq!(top(&unlinked).main, Main::NoLink);
    }

    #[test]
    fn voice_shows_its_quality_and_meters_the_host_mix_over_the_mic() {
        let now = Instant::from_micros(0);
        let view = connected(BitrateStatus::Idle { adaptive: false })
            .with_voice(Some(HeroVoice::On { quality: "Voice 16 kHz" }))
            .with_mic_level(Some(MicLevelDisplay { received_at: now, attack_peak: 255, attack_peak_at: now }));
        let t = top(&view);
        assert_eq!(t.qualifier.as_deref(), Some("VOICE"));
        assert_eq!(t.main, Main::Words { headline: "Voice 16 kHz", hint: Some(VOICE_HINT_TEXT), dim: false });
        assert_eq!(t.slot, Slot::Meter([MeterRow::default(), MeterRow::from_levels(255, 0)]));
        assert_eq!(top(&nominal().with_voice(Some(HeroVoice::Starting))).slot, Slot::Empty);
    }

    #[test]
    fn a_fallback_label_paints_warn_and_no_err_ink() {
        let fb = render(&fallback());
        let solid = |rgb: [u8; 3]| embedded_graphics::pixelcolor::Rgb565::new(rgb[0] >> 3, rgb[1] >> 2, rgb[2] >> 3);
        assert!(fb.pixels().any(|p| close(p.1, solid(ink::WARN))));
        assert!(!fb.pixels().any(|p| close(p.1, solid(ink::ERR))));
    }

    fn close(a: embedded_graphics::pixelcolor::Rgb565, b: embedded_graphics::pixelcolor::Rgb565) -> bool {
        use embedded_graphics::prelude::RgbColor;
        a.r().abs_diff(b.r()) <= 1 && a.g().abs_diff(b.g()) <= 1 && a.b().abs_diff(b.b()) <= 1
    }

    // --- ChromeContribution: fallback is exposed, rail is not painted -

    #[test]
    fn chrome_contribution_reports_fallback_true_when_degraded() {
        let view = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected {
                word: String::from("SBC"),
                fallback: Some(String::from("Headphones don't support LDAC")),
                bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false },
            },
        );
        let contribution = view.chrome_contribution(&test_ctx()).expect("hero widget always reports a contribution");
        assert!(contribution.fallback);
    }

    #[test]
    fn chrome_contribution_reports_fallback_false_when_nominal() {
        let contribution = nominal().chrome_contribution(&test_ctx()).expect("hero widget always reports a contribution");
        assert!(!contribution.fallback);
    }

    // --- Device name: ellipsis truncation, not marquee, not overflow --

    #[test]
    fn the_device_name_goes_to_the_status_line_not_the_body() {
        let connected = || CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Idle { adaptive: false } };
        let ctx = RenderCtx::at(Instant::from_micros(0));
        let title = |view: &HeroStatusView| view.chrome_contribution(&ctx).and_then(|c| c.title);
        let named = HeroStatusView::new("Sony WH-1000XM5", connected());
        assert_eq!(title(&named).as_deref(), Some("Sony WH-1000XM5"));
        assert_eq!(title(&HeroStatusView::new("", CodecStatus::NoLink)).as_deref(), Some(NO_DEVICE_TITLE));
        assert_eq!(title(&HeroStatusView::new("", connected())), None);
        let other = HeroStatusView::new("Other", connected());
        assert!(render(&named).pixels().eq(render(&other).pixels()), "the body must not draw the name");
    }

    // --- paint_key (bead pico-link-7h5.5): the time-folding trap -------

    fn out_level_at(received_at: Instant) -> OutLevelDisplay {
        OutLevelDisplay {
            peak_l: 200,
            peak_r: 180,
            rms_l: 120,
            rms_r: 100,
            hold_l: 150,
            hold_r: 140,
            received_at,
            attack_peak_l: 120,
            attack_peak_r: 100,
            attack_peak_l_at: received_at,
            attack_peak_r_at: received_at,
        }
    }

    #[test]
    fn paint_key_is_stable_across_calls_with_no_state_change() {
        let view = nominal();
        assert_eq!(view.paint_plan(AREA, &test_ctx()), view.paint_plan(AREA, &test_ctx()));
    }

    #[test]
    fn paint_key_does_not_change_from_ctx_now_alone_with_no_out_level() {
        // No `out_level` at all: this widget's own appearance has nothing
        // time-driven left to fold (`redraw_after` returns `None` in this
        // case too -- see that method), so advancing the clock alone must
        // not change the key.
        let view = nominal();
        let t0 = RenderCtx::at(Instant::from_micros(0));
        let t1 = RenderCtx::at(Instant::from_micros(10_000_000));
        assert_eq!(view.paint_plan(AREA, &t0), view.paint_plan(AREA, &t1), "advancing the clock alone must not dirty a widget with no live OUT sample");
    }

    #[test]
    fn paint_key_does_not_change_from_ctx_now_alone_while_the_out_level_is_still_fresh() {
        // Same `OutLevelDisplay`, same `received_at` -- only `ctx.now()`
        // moves, by an amount too small for the release ballistic to
        // cross even one of the meter's 32
        // segment boundaries (1ms of decay is well under 1% of any
        // starting value -- see `decay_peak`'s own doc comment for the
        // decay curve). This is the "folding raw now() makes the widget
        // permanently dirty" failure mode this test exists to rule out --
        // NOT a claim that no time span ever changes the key while
        // "fresh": `paint_key_changes_as_the_release_ballistic_crosses_a_
        // segment_boundary_with_no_new_sample` below proves the opposite
        // for a span long enough to matter, which is the whole point of
        // this bead's fix.
        let received_at = Instant::from_micros(1_000_000);
        let view = nominal().with_out_level(Some(out_level_at(received_at)));
        let t0 = RenderCtx::at(received_at);
        let t1 = RenderCtx::at(received_at + Duration::from_millis(1));
        assert_eq!(
            view.paint_plan(AREA, &t0),
            view.paint_plan(AREA, &t1),
            "the paint key must not change purely from ctx.now() advancing by an amount too small to move any segment"
        );
    }

    #[test]
    fn a_meter_going_stale_changes_the_key_with_no_new_sample() {
        let received_at = Instant::from_micros(1_000_000);
        let view = nominal().with_out_level(Some(out_level_at(received_at)));
        let before = RenderCtx::at(received_at + Duration::from_millis(1));
        let after = RenderCtx::at(received_at + OUT_LEVEL_STALE_AFTER);
        assert_ne!(view.paint_plan(AREA, &before), view.paint_plan(AREA, &after));
    }

    #[test]
    fn a_new_sample_that_lights_the_same_segments_costs_nothing() {
        let ctx = test_ctx();
        let a = nominal().with_out_level(Some(out_level_at(Instant::from_micros(0))));
        let b = nominal().with_out_level(Some(out_level_at(Instant::from_micros(1))));
        assert_eq!(a.paint_plan(AREA, &ctx), b.paint_plan(AREA, &ctx));
    }

    #[test]
    fn paint_key_changes_when_a_level_or_hold_moves() {
        let received_at = Instant::from_micros(0);
        let a = nominal().with_out_level(Some(out_level_at(received_at)));
        for change in [|s: &mut OutLevelDisplay| s.attack_peak_l = 255, |s: &mut OutLevelDisplay| s.hold_l = 255] {
            let mut sample = out_level_at(received_at);
            change(&mut sample);
            let b = nominal().with_out_level(Some(sample));
            assert_ne!(a.paint_plan(AREA, &test_ctx()), b.paint_plan(AREA, &test_ctx()));
        }
    }

    /// The release ballistic decays between publishes: the same sample at a
    /// later instant must repaint, or the damage pass freezes the meter.
    #[test]
    fn paint_key_changes_as_the_release_ballistic_crosses_a_segment_boundary_with_no_new_sample() {
        let received_at = Instant::from_micros(1_000_000);
        let mut sample = out_level_at(received_at);
        sample.attack_peak_l = 200;
        sample.attack_peak_l_at = received_at;
        let view = nominal().with_out_level(Some(sample));

        let t0 = RenderCtx::at(received_at);
        let t1 = RenderCtx::at(received_at + Duration::from_millis(1000));
        assert_ne!(view.paint_plan(AREA, &t0), view.paint_plan(AREA, &t1));
    }

    // --- paint plan -------------------------------------------------------

    /// The rects `Screen` would damage going from `old` at `t0` to `new` at `t1`.
    fn changed(old: &HeroStatusView, t0: &RenderCtx, new: &HeroStatusView, t1: &RenderCtx) -> alloc::vec::Vec<Rectangle> {
        let mut out = alloc::vec::Vec::new();
        new.paint_plan(AREA, t1).changes_since(&old.paint_plan(AREA, t0), |r| out.push(r));
        out
    }

    /// `AREA`'s rows of `r`, across the whole framebuffer, as `Screen` damages them.
    fn row_band(r: Rectangle) -> Rectangle {
        Rectangle::new(Point::new(0, r.top_left.y), Size::new(240, r.size.height))
    }

    /// Renders `old` in full, then repaints only the changed row bands with
    /// `new`, and requires the result to equal a full render of `new`.
    fn assert_partial_equals_full(old: &HeroStatusView, t0: &RenderCtx, new: &HeroStatusView, t1: &RenderCtx) {
        let backdrop = Backdrop::flat(theme::BACKGROUND);
        let comp = Compositor { backdrop: &backdrop, art: None, resolve: Resolve::Keys };
        let cleared = |view: &HeroStatusView, ctx: &RenderCtx| {
            let mut fb = FrameBuffer565::new(240, 224);
            let mut canvas = Canvas::new(&mut fb, &comp);
            canvas.clear(Rectangle::new(Point::zero(), Size::new(240, 224)));
            view.render(AREA, ctx, &mut canvas).unwrap();
            fb
        };
        let mut fb = cleared(old, t0);
        let mut damage = Damage::none();
        for r in changed(old, t0, new, t1) {
            damage.push(row_band(r));
        }
        let mut canvas = Canvas::banded(&mut fb, &comp, &damage);
        for &band in damage.rects() {
            canvas.clear(band);
        }
        new.render(AREA, t1, &mut canvas).unwrap();

        assert!(fb.as_raw_u16() == cleared(new, t1).as_raw_u16(), "partial repaint differs from full");
    }

    #[test]
    fn a_meter_decay_with_no_new_sample_changes_only_the_meter_region_and_repaints_exactly() {
        let received_at = Instant::from_micros(1_000_000);
        let mut sample = out_level_at(received_at);
        sample.attack_peak_l = 200;
        sample.attack_peak_l_at = received_at;
        let view = nominal().with_out_level(Some(sample));

        let t0 = RenderCtx::at(received_at);
        let t1 = RenderCtx::at(received_at + Duration::from_millis(1000));
        assert_eq!(changed(&view, &t0, &view, &t1), [rows_of(AREA, (COMPACT.meter_top, METER_REGION_HEIGHT))]);
        assert_partial_equals_full(&view, &t0, &view, &t1);
    }

    fn damaged_rows(old: &HeroStatusView, new: &HeroStatusView) -> u32 {
        let ctx = test_ctx();
        let mut damage = Damage::none();
        for r in changed(old, &ctx, new, &ctx) {
            damage.push(row_band(r));
        }
        damage.rects().iter().map(|r| r.size.height).sum()
    }

    #[test]
    fn a_meter_tick_damages_at_most_10_rows() {
        let mut sample = out_level_at(Instant::from_micros(0));
        let a = nominal().with_out_level(Some(sample));
        sample.attack_peak_l = 255;
        let b = nominal().with_out_level(Some(sample));
        assert!(damaged_rows(&a, &b) <= 10);
        assert_partial_equals_full(&a, &test_ctx(), &b, &test_ctx());
    }

    #[test]
    fn a_bitrate_change_damages_at_most_52_rows() {
        let a = connected(BitrateStatus::Kbps { kbps: 990, adaptive: true });
        let b = connected(BitrateStatus::Kbps { kbps: 660, adaptive: true });
        assert!((1..=52).contains(&damaged_rows(&a, &b)));
        assert_partial_equals_full(&a, &test_ctx(), &b, &test_ctx());
    }

    #[test]
    fn every_state_change_repaints_exactly() {
        let until = Some(Instant::from_micros(1));
        let states = [
            nominal(),
            HeroStatusView::new("", CodecStatus::NoLink),
            fallback(),
            nominal().with_volume(volume(42, true, HeroVolumeSource::Host)),
            nominal().with_volume(volume(0, false, HeroVolumeSource::Other)),
            nominal().with_volume(volume(62, false, HeroVolumeSource::Host)).with_volume_step(until),
            nominal().with_voice(Some(HeroVoice::On { quality: "Voice 16 kHz" })),
            nominal().with_voice(Some(HeroVoice::Starting)),
            nominal().with_track(Some(track(true, 10_000))),
            nominal().with_track(Some(track(false, 200_000))),
            connected(BitrateStatus::Idle { adaptive: false }).with_track(Some(track(true, 10_000))),
        ];
        for old in &states {
            for new in &states {
                assert_partial_equals_full(old, &test_ctx(), new, &test_ctx());
            }
        }
    }

    #[test]
    fn paint_key_changes_with_the_codec_word_fallback_bitrate_and_stat_line() {
        let base = nominal().paint_plan(AREA, &test_ctx());
        for other in [
            fallback(),
            connected(BitrateStatus::Kbps { kbps: 328, adaptive: false }).with_stat_line("USB 48k 24-bit"),
            connected(BitrateStatus::Kbps { kbps: 660, adaptive: false }),
            HeroStatusView::new("Sony WH-1000XM5", CodecStatus::NoLink),
        ] {
            assert_ne!(base, other.paint_plan(AREA, &test_ctx()));
        }
    }

    #[test]
    fn a_percent_only_change_without_a_step_damages_nothing_in_the_body() {
        let ctx = test_ctx();
        let at_40 = nominal().with_volume(volume(40, false, HeroVolumeSource::Host));
        let at_41 = nominal().with_volume(volume(41, false, HeroVolumeSource::Host));
        assert_eq!(at_40.paint_plan(AREA, &ctx), at_41.paint_plan(AREA, &ctx));
    }

    // --- The fault panel ------------------------------------------------

    use crate::app::{FaultKey, FaultLog};

    #[test]
    fn visible_fault_keys_orders_first_seen_ascending() {
        let mut log = FaultLog::default();
        log.record(FaultKey::EncResync, Instant::from_micros(30), None, 1);
        log.record(FaultKey::BufStarved, Instant::from_micros(10), None, 1);
        log.record(FaultKey::AirCongested, Instant::from_micros(20), None, 1);
        let (keys, count) = visible_fault_keys(&log, Instant::from_micros(30));
        assert_eq!(count, 3);
        assert_eq!(&keys[..3], &[Some(FaultKey::BufStarved), Some(FaultKey::AirCongested), Some(FaultKey::EncResync)]);
    }

    #[test]
    fn visible_fault_keys_excludes_retired_entries() {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufStarved, Instant::from_micros(0), None, 1);
        let now = Instant::from_micros(0) + crate::run::FAULT_RETIRE;
        let (_, count) = visible_fault_keys(&log, now);
        assert_eq!(count, 0, "a key at exactly FAULT_RETIRE must already be retired (design's `<` boundary)");
    }

    #[test]
    fn fault_tier_is_live_inside_the_window_and_recent_just_after() {
        let last_seen = Instant::from_micros(0);
        let almost_closed = Instant::from_micros((crate::run::FAULT_LIVE_WINDOW.as_micros() - 1) as u64);
        let closed = Instant::from_micros(crate::run::FAULT_LIVE_WINDOW.as_micros() as u64);
        assert_eq!(FaultTier::of(last_seen, last_seen), FaultTier::Live);
        assert_eq!(FaultTier::of(almost_closed, last_seen), FaultTier::Live);
        assert_eq!(FaultTier::of(closed, last_seen), FaultTier::Recent);
    }

    #[test]
    fn empty_fault_log_draws_nothing_below_the_top_block() {
        let with_default_log = nominal().with_fault_log(FaultLog::default());
        assert!(differing_rows(&with_default_log, &nominal(), &test_ctx()).is_empty());
        assert!(nominal().fault_panel(Instant::from_micros(0)).is_none());
    }

    /// A log with `keys` raised one microsecond apart, in order.
    fn log_of(keys: &[(FaultKey, u16)]) -> FaultLog {
        let mut log = FaultLog::default();
        for (i, &(key, count)) in keys.iter().enumerate() {
            log.record(key, Instant::from_micros(i as u64), None, count);
        }
        log
    }
    fn faulted(keys: &[(FaultKey, u16)]) -> HeroStatusView {
        nominal().with_fault_log(log_of(keys))
    }
    fn named(view: &HeroStatusView, now_us: u64) -> (alloc::vec::Vec<FaultKey>, usize) {
        let panel = view.fault_panel(Instant::from_micros(now_us)).expect("a visible fault");
        (panel.rows.iter().flatten().map(|r| r.key).collect(), panel.more)
    }

    #[test]
    fn the_panel_stands_on_panel_rows_150_to_230() {
        let rows = differing_rows(&nominal(), &faulted(&[(FaultKey::BufStarved, 1)]), &test_ctx());
        assert_eq!((rows.first().copied(), rows.last().copied()), (Some(row(150)), Some(row(229))));
    }

    #[test]
    fn a_new_key_lands_below_and_moves_nothing() {
        let two = [(FaultKey::EncResync, 1), (FaultKey::BufStarved, 1)];
        assert_eq!(named(&faulted(&two), 5), (alloc::vec![FaultKey::EncResync, FaultKey::BufStarved], 0));
        let three = [two[0], two[1], (FaultKey::AirCongested, 1)];
        assert_eq!(named(&faulted(&three), 5).0, [FaultKey::EncResync, FaultKey::BufStarved, FaultKey::AirCongested]);
    }

    #[test]
    fn past_three_keys_the_third_row_counts_the_rest() {
        let keys = [FaultKey::EncResync, FaultKey::BufOverflow, FaultKey::AirCongested, FaultKey::AirLinkLost, FaultKey::UsbSupplyLow].map(|k| (k, 1));
        assert_eq!(named(&faulted(&keys[..3]), 5).1, 0);
        assert_eq!(named(&faulted(&keys[..4]), 5), (alloc::vec![FaultKey::EncResync, FaultKey::BufOverflow], 2));
        assert_eq!(named(&faulted(&keys), 5), (alloc::vec![FaultKey::EncResync, FaultKey::BufOverflow], 3));
        let ctx = at(5);
        assert_ne!(faulted(&keys[..4]).paint_plan(AREA, &ctx), faulted(&keys).paint_plan(AREA, &ctx));
    }

    /// The panel's mark pixel inside the first row's square, and its bare lift.
    fn mark_and_lift(view: &HeroStatusView, now_us: u64) -> (embedded_graphics::pixelcolor::Rgb565, embedded_graphics::pixelcolor::Rgb565) {
        let fb = on_ground(view, &at(now_us));
        let pixel = |x, y| fb.pixels().find(|p| p.0 == Point::new(x, y)).unwrap().1;
        let baseline = FAULT_BASELINES[0];
        (pixel(FAULT_ICON_X + 4, baseline - 4), pixel(FAULT_NAME_X, PANEL_TOP + 4))
    }

    #[test]
    fn a_live_fault_is_in_its_state_colour_and_a_recent_one_at_60_percent() {
        use embedded_graphics::pixelcolor::raw::RawU16;
        use embedded_graphics::prelude::IntoStorage;
        let blend = |under: embedded_graphics::pixelcolor::Rgb565, alpha| {
            embedded_graphics::pixelcolor::Rgb565::from(RawU16::new(crate::render::text::blend565(under.into_storage(), ink::WARN, alpha)))
        };
        let view = faulted(&[(FaultKey::AirCongested, 3)]);
        let (live, lift) = mark_and_lift(&view, 0);
        assert_eq!(live, blend(lift, ink::PRIMARY));
        let (recent, lift) = mark_and_lift(&view, crate::run::FAULT_LIVE_WINDOW.as_micros() as u64);
        assert_eq!(recent, blend(lift, ink::percent(60)));
        assert_ne!(live, recent);
    }

    #[test]
    fn counts_start_at_two_and_saturate_past_99() {
        assert_eq!(fault_count_text(1), None);
        assert_eq!(fault_count_text(2).as_deref(), Some("×2"));
        assert_eq!(fault_count_text(99).as_deref(), Some("×99"));
        assert_eq!(fault_count_text(100).as_deref(), Some("×99+"));
        let ctx = at(0);
        let plan = |count| faulted(&[(FaultKey::BufOverflow, count)]).paint_plan(AREA, &ctx);
        assert_eq!(plan(100), plan(500), "two counts drawn alike must key alike");
        assert_ne!(plan(1), plan(2));
    }

    #[test]
    fn every_name_clears_the_widest_count_on_the_narrow_face() {
        let widest = face(Role::MonoL).width("×99+") as i32;
        // The 240 panel's content width.
        for key in FaultKey::ALL {
            let name_right = FAULT_NAME_X + face(Role::Meta).width(key.name()) as i32;
            assert!(name_right + 4 <= 206 - FAULT_COUNT_INSET - widest, "{}", key.name());
        }
    }

    #[test]
    fn card_to_fault_panel_and_back_repaints_exactly() {
        let card = nominal().with_track(Some(track(true, 83_000)));
        let fault = card_faulted();
        let ctx = at(0);
        assert_partial_equals_full(&card, &ctx, &fault, &ctx);
        assert_partial_equals_full(&fault, &ctx, &card, &ctx);
        // Retirement hands the rows back to the card with no new event.
        assert_partial_equals_full(&fault, &ctx, &fault, &at(crate::run::FAULT_RETIRE.as_micros() as u64));
    }
    fn card_faulted() -> HeroStatusView {
        nominal().with_track(Some(track(true, 83_000))).with_fault_log(log_of(&[(FaultKey::BufStarved, 9)]))
    }

    #[test]
    fn the_headline_face_has_every_glyph_of_the_no_link_headline() {
        // The face is a subset baked for this one string; a missing glyph is
        // skipped silently.
        let headline = face(Role::Headline);
        for ch in NO_LINK_HEADLINE.chars() {
            let mut one = [0; 4];
            assert!(headline.width(ch.encode_utf8(&mut one)) > 0, "no glyph for {ch:?}; update HEADLINE in tools/fontbake/bake.py");
        }
    }

    #[test]
    fn body_paint_key_is_unchanged_by_now_alone_while_a_fault_stays_in_the_same_tier() {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 5);
        let view = nominal().with_fault_log(log);
        let ctx_a = RenderCtx::at(Instant::from_micros(0));
        let ctx_b = RenderCtx::at(Instant::from_micros(1_000_000)); // 1s later, still Live (<20s)
        assert_eq!(
            view.paint_plan(AREA, &ctx_a),
            view.paint_plan(AREA, &ctx_b),
            "the fold must not change merely because `now` advanced within the same tier (design §6.5's timestamp-folding trap)"
        );
    }

    #[test]
    fn body_paint_key_changes_when_a_fault_crosses_from_live_to_recent() {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 5);
        let view = nominal().with_fault_log(log);
        let live = RenderCtx::at(Instant::from_micros(0));
        let recent = RenderCtx::at(Instant::from_micros(crate::run::FAULT_LIVE_WINDOW.as_micros() as u64));
        assert_ne!(view.paint_plan(AREA, &live), view.paint_plan(AREA, &recent), "crossing the Live->Recent boundary must change the fold");
    }

    #[test]
    fn body_paint_key_changes_when_the_strip_empties_on_retirement() {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 5);
        let view = nominal().with_fault_log(log);
        let live = RenderCtx::at(Instant::from_micros(0));
        let retired = RenderCtx::at(Instant::from_micros(crate::run::FAULT_RETIRE.as_micros() as u64));
        assert_ne!(view.paint_plan(AREA, &live), view.paint_plan(AREA, &retired), "retirement (the row disappearing) must change the fold");
        assert_eq!(
            view.paint_plan(AREA, &retired),
            nominal().paint_plan(AREA, &retired),
            "once retired, the key must fold identically to a view with no fault log at all"
        );
    }

    #[test]
    fn redraw_after_schedules_nothing_when_the_strip_is_empty() {
        let ctx = test_ctx();
        assert_eq!(nominal().redraw_after(&ctx), None, "an empty strip (and no OUT level) must schedule no redraw at all");
    }

    #[test]
    fn redraw_after_is_bounded_by_one_second_while_the_strip_is_live() {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 5);
        let view = nominal().with_fault_log(log);
        let ctx = test_ctx();
        let scheduled = view.redraw_after(&ctx).expect("a non-empty strip must schedule a redraw");
        assert!(scheduled <= Duration::from_secs(1), "design §6.5: count updates at most 1Hz, so redraw_after must never exceed 1s while non-empty");
    }

    #[test]
    fn redraw_after_targets_the_live_to_recent_boundary_when_sooner_than_one_second() {
        let mut log = FaultLog::default();
        // last_seen 19.5s ago -- the Live->Recent boundary (20s) is 0.5s away, well under the 1s cap.
        let last_seen_us = 0u64;
        let now_us = crate::run::FAULT_LIVE_WINDOW.as_micros() as u64 - 500_000;
        log.record(FaultKey::BufOverflow, Instant::from_micros(last_seen_us), None, 1);
        let view = nominal().with_fault_log(log);
        let ctx = RenderCtx::at(Instant::from_micros(now_us));
        let scheduled = view.redraw_after(&ctx).expect("a live fault must schedule a redraw");
        assert!(scheduled <= Duration::from_millis(500), "must schedule at (or before) the imminent tier boundary, got {scheduled:?}");
    }

    // --- The track card -------------------------------------------------

    fn track(playing: bool, pos_ms: u32) -> TrackBlock {
        TrackBlock {
            title: String::from("Everything In Its Right Place"),
            artist: Some(String::from("Radiohead")),
            playing,
            progress: Some((pos_ms, 255_000)),
        }
    }
    fn at(us: u64) -> RenderCtx {
        RenderCtx::at(Instant::from_micros(us))
    }
    fn is_ink(c: embedded_graphics::pixelcolor::Rgb565) -> bool {
        use embedded_graphics::prelude::RgbColor;
        c != embedded_graphics::pixelcolor::Rgb565::BLACK && c != theme::BACKGROUND
    }
    /// The view drawn as `Screen` does it: ground cleared first.
    fn on_ground(view: &HeroStatusView, ctx: &RenderCtx) -> FrameBuffer565 {
        let mut fb = FrameBuffer565::new(240, 224);
        Canvas::flat(&mut fb, |c| {
            c.clear(AREA);
            view.render(AREA, ctx, c)
        })
        .unwrap();
        fb
    }
    /// The rows on which `a` and `b` differ.
    fn differing_rows(a: &HeroStatusView, b: &HeroStatusView, ctx: &RenderCtx) -> alloc::vec::Vec<i32> {
        let (a, b) = (on_ground(a, ctx), on_ground(b, ctx));
        let mut rows: alloc::vec::Vec<i32> = a.pixels().zip(b.pixels()).filter(|(x, y)| x != y).map(|(x, _)| x.0.y).collect();
        rows.dedup();
        rows
    }

    #[test]
    fn no_track_draws_no_card() {
        let fb = on_ground(&nominal(), &test_ctx());
        assert!(fb.pixels().filter(|p| p.0.y >= COMPACT.lower_top).all(|p| !is_ink(p.1)));
    }

    #[test]
    fn the_card_stands_on_panel_rows_140_to_230() {
        let rows = differing_rows(&nominal(), &nominal().with_track(Some(track(true, 83_000))), &test_ctx());
        assert_eq!((rows.first().copied(), rows.last().copied()), (Some(row(140)), Some(row(229))));
    }

    #[test]
    fn the_fx_name_stands_on_the_label_row_and_never_shows_without_a_link() {
        let plain = connected(BitrateStatus::Kbps { kbps: 660, adaptive: false });
        let rows = differing_rows(&plain, &plain.clone_with_fx("FX Meetings"), &test_ctx());
        assert!(!rows.is_empty() && rows.iter().all(|&y| (row(38)..row(56)).contains(&y)), "{rows:?}");

        let unlinked = HeroStatusView::new("", CodecStatus::NoLink);
        let with_fx = HeroStatusView::new("", CodecStatus::NoLink).with_stat_line("FX Meetings");
        assert!(differing_rows(&unlinked, &with_fx, &test_ctx()).is_empty());
        assert_eq!(unlinked.paint_plan(AREA, &test_ctx()), with_fx.paint_plan(AREA, &test_ctx()));
    }

    // --- Where the FX name goes ----------------------------------------

    const LONG_FX: &str = "FX Late Night Warm1";

    fn adaptive(kbps: u32) -> HeroStatusView {
        connected(BitrateStatus::Kbps { kbps, adaptive: true })
    }

    fn placed(view: &HeroStatusView, width: u32) -> &'static Layout {
        view.arrange(width, &top(view)).0
    }

    #[test]
    fn a_name_that_does_not_fit_beside_the_row_wraps() {
        assert_eq!(placed(&adaptive(990).with_stat_line("FX XM3"), 240), &COMPACT);
        assert_eq!(placed(&adaptive(990).with_stat_line(LONG_FX), 240), &WRAPPED);
        assert_eq!(placed(&adaptive(990).with_stat_line(LONG_FX), 320), &COMPACT);
        assert_eq!(placed(&fallback().with_stat_line("FX XM3"), 240), &WRAPPED);
        let voice = connected(BitrateStatus::Idle { adaptive: false }).with_voice(Some(HeroVoice::On { quality: "Voice 16 kHz" }));
        assert_eq!(placed(&voice.with_stat_line(LONG_FX).with_stat_suffix(" \u{b7} mic +12"), 240), &WRAPPED);
        assert_eq!(placed(&nominal().with_stat_line("x"), 240), &COMPACT);
    }

    #[test]
    fn a_wrapped_name_stands_alone_between_the_label_and_the_number() {
        let plain = adaptive(990);
        let view = adaptive(990).with_stat_line(LONG_FX);
        let fb = on_ground(&view, &test_ctx());
        let mut without = on_ground(&view, &test_ctx());
        Canvas::flat(&mut without, |c| c.clear(rows_of(AREA, (WRAPPED.fx_baseline - 9, 12))));
        let inked = |fb: &FrameBuffer565, rows: core::ops::Range<i32>| fb.pixels().any(|p| rows.contains(&p.0.y) && is_ink(p.1));
        let band = WRAPPED.fx_baseline - 9..WRAPPED.fx_baseline + 3;
        assert!(inked(&fb, band.clone()) && !inked(&without, band));
        // A clear row above and below the line.
        assert!(!inked(&fb, WRAPPED.fx_baseline - 12..WRAPPED.fx_baseline - 10));
        assert!(!inked(&fb, WRAPPED.fx_baseline + 4..WRAPPED.fx_baseline + 8));
        assert_eq!(placed(&plain, 240), &COMPACT, "no FX line, no wrap");
    }

    #[test]
    fn live_values_and_passing_states_never_move_the_layout() {
        let now = Instant::from_micros(0);
        let step = Some(Instant::from_micros(1_500_000));
        for name in ["FX XM3", "FX Meetings", "FX Night Warm", LONG_FX, "FX WWWWWWWWWWWWWWWW"] {
            for width in [240, 320] {
                let resting = placed(&adaptive(990).with_stat_line(name), width);
                let others = [
                    adaptive(330).with_stat_line(name),
                    connected(BitrateStatus::Idle { adaptive: true }).with_stat_line(name),
                    adaptive(990).with_stat_line(name).with_volume(volume(62, false, HeroVolumeSource::Host)).with_volume_step(step),
                    adaptive(990).with_stat_line(name).with_voice(Some(HeroVoice::Starting)),
                ];
                for other in others {
                    assert_eq!(other.arrange(width, &other.top(now)).0, resting, "{name} at {width}");
                }
            }
        }
    }

    #[test]
    fn a_muted_label_too_long_for_the_name_wraps_it() {
        let view = adaptive(990).with_stat_line("FX Meetings");
        assert_eq!(placed(&view, 240), &COMPACT);
        let muted = view.with_volume(volume(42, true, HeroVolumeSource::Other));
        assert_eq!(placed(&muted, 240), &WRAPPED);
        assert_eq!(placed(&muted, 320), &COMPACT);
    }

    #[test]
    fn a_name_beside_the_codec_row_keeps_its_gap() {
        for view in [adaptive(990), connected(BitrateStatus::Kbps { kbps: 660, adaptive: false }), fallback()] {
            for name in ["FX XM3", "FX Meetings", LONG_FX, "FX WWWWWWWWWWWWWWWW"] {
                let with_fx = view.clone_with_fx(name);
                if placed(&with_fx, 240) != &COMPACT {
                    continue;
                }
                let t = top(&with_fx);
                let row_end = TEXT_X + label_row_width(&t.label, t.qualifier.as_deref()) as i32;
                let (a, b) = (on_ground(&view, &test_ctx()), on_ground(&with_fx, &test_ctx()));
                let first = a.pixels().zip(b.pixels()).filter(|(x, y)| x != y).map(|(x, _)| x.0.x).min().unwrap();
                assert!(first >= row_end + FX_GAP as i32 - 1, "{name}: FX at {first}, row ends {row_end}");
            }
        }
    }

    /// Repainting only the damaged rows gives the same frame as a full paint,
    /// across every move of the FX name and of the layout.
    #[test]
    fn moving_the_fx_name_damages_every_row_that_changes() {
        let muted = volume(42, true, HeroVolumeSource::Other);
        let card = || Some(track(true, 83_000));
        let faces = [
            adaptive(990).with_track(card()),
            adaptive(990).with_track(card()).with_stat_line("FX XM3"),
            adaptive(990).with_track(card()).with_stat_line("FX Meetings"),
            adaptive(990).with_track(card()).with_stat_line("FX Meetings").with_volume(muted),
            adaptive(990).with_track(card()).with_stat_line(LONG_FX),
            adaptive(990).with_track(card()).with_stat_line(LONG_FX).with_volume(muted),
            HeroStatusView::new("", CodecStatus::NoLink),
        ];
        let ctx = test_ctx();
        for old in &faces {
            for new in &faces {
                assert_partial_equals_full(old, &ctx, new, &ctx);
            }
        }
    }

    #[test]
    fn muted_keeps_the_card_and_no_link_or_a_fault_takes_it() {
        let now = Instant::from_micros(0);
        let muted = volume(0, true, HeroVolumeSource::Other);
        assert!(nominal().with_volume(muted).with_track(Some(track(true, 0))).card(now).is_some());
        assert!(HeroStatusView::new("", CodecStatus::NoLink).with_track(Some(track(true, 0))).card(now).is_none());
        let mut log = FaultLog::default();
        log.record(FaultKey::BufStarved, now, None, 1);
        let faulted = nominal().with_track(Some(track(true, 0))).with_fault_log(log);
        assert!(faulted.card(now).is_none());
        assert_eq!(faulted.track_redraw_after(now), None);
    }

    #[test]
    fn a_long_title_stays_inside_the_card() {
        let mut long = track(true, 0);
        long.title = String::from("An Extremely Long Track Title That Cannot Possibly Fit In The Column");
        let mut short = long.clone();
        short.title = String::new();
        let (a, b) = (on_ground(&nominal().with_track(Some(long)), &test_ctx()), on_ground(&nominal().with_track(Some(short)), &test_ctx()));
        let right = AREA.size.width as i32 - CARD_PAD;
        assert!(a.pixels().zip(b.pixels()).filter(|(x, y)| x != y).all(|(x, _)| x.0.x < right));
    }

    #[test]
    fn a_track_without_a_position_has_no_bar_or_times() {
        let mut stream = track(true, 0);
        stream.progress = None;
        let fb = on_ground(&nominal().with_track(Some(stream)), &test_ctx());
        // Only the state glyph is left on the progress rows, inside the card.
        let bar = |y| (COMPACT.bar_top..COMPACT.bar_top + BAR_HEIGHT as i32).contains(&y);
        let lift = fb.pixels().find(|p| p.0 == Point::new(120, COMPACT.bar_top - 2)).unwrap().1;
        assert!(fb.pixels().filter(|p| bar(p.0.y) && (CARD_PAD..220).contains(&p.0.x)).all(|p| p.1 == lift));
    }

    #[test]
    fn clock_formats_minutes_and_hours() {
        assert_eq!([clock(0), clock(83), clock(172), clock(3_725)], ["0:00", "1:23", "2:52", "1:02:05"]);
    }

    #[test]
    fn the_glyph_is_filled_hollow_or_paused() {
        let playing = track(true, 0);
        let live = nominal().with_track(Some(playing.clone())).with_out_level(Some(out_level_at(Instant::from_micros(0))));
        let glyph = |view: &HeroStatusView, t: &TrackBlock, us| view.track_glyph(t, Instant::from_micros(us));
        assert_eq!(glyph(&live, &playing, 0), Icon::Play);
        assert_eq!(glyph(&live, &playing, 3_000_000), Icon::PlayOutline);
        assert_eq!(glyph(&live, &track(false, 0), 0), Icon::Pause);
    }

    #[test]
    fn a_progress_tick_damages_only_the_progress_rows_with_or_without_a_live_meter() {
        let ctx = at(100_000);
        for level in [None, Some(out_level_at(Instant::from_micros(100_000)))] {
            let a = nominal().with_track(Some(track(true, 10_000))).with_out_level(level);
            let b = nominal().with_track(Some(track(true, 11_000))).with_out_level(level);
            assert_eq!(changed(&a, &ctx, &b, &ctx), [rows_of(AREA, COMPACT.progress_rows)]);
            assert_partial_equals_full(&a, &ctx, &b, &ctx);
            // A change within one second moves nothing.
            let same_second = nominal().with_track(Some(track(true, 10_900))).with_out_level(level);
            assert!(changed(&a, &ctx, &same_second, &ctx).is_empty());
        }
    }

    #[test]
    fn paint_key_ignores_the_clock_while_a_track_plays_in_one_glyph_state() {
        let v = nominal().with_track(Some(track(true, 10_000)));
        assert_eq!(v.paint_plan(AREA, &at(1_000_000)), v.paint_plan(AREA, &at(1_900_000)));
    }

    #[test]
    fn hollow_transition_is_folded_and_scheduled() {
        let t0 = Instant::from_micros(0);
        let v = nominal().with_track(Some(track(true, 10_000))).with_out_level(Some(out_level_at(t0)));
        assert_ne!(v.paint_plan(AREA, &at(1_000_000)), v.paint_plan(AREA, &at(2_500_000)));
        let due = v.track_redraw_after(Instant::from_micros(1_500_000)).unwrap();
        assert!(due <= Duration::from_millis(500), "must wake at the 2s hollow boundary, got {due:?}");
    }

    #[test]
    fn a_playing_track_wakes_at_the_next_second_and_a_paused_one_never() {
        let now = Instant::from_micros(0);
        assert_eq!(nominal().with_track(Some(track(true, 10_400))).track_redraw_after(now), Some(Duration::from_millis(600)));
        assert_eq!(nominal().track_redraw_after(now), None);
        assert_eq!(nominal().with_track(Some(track(false, 10_000))).track_redraw_after(now), None);
    }
}
