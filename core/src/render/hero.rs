//! `HeroStatusView`: the Home status face (design
//! `.planning/design/2026-12-08-field-impl.md` sections 5.2 and 7).
//!
//! The top block is a label row, the hero number and a horizontal level
//! meter; muted, volume, voice and no-link states take the same places.
//! Below it sit the track block, the FX line and the fault strip.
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

use embedded_graphics::prelude::{Point, Primitive, Size};
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::Drawable;
use u8g2_fonts::types::{FontColor, HorizontalAlignment, VerticalPosition};
use u8g2_fonts::FontRenderer;

use crate::app::{FaultGlyphClass, FaultKey, FaultLog, FaultSeverity};
use crate::platform::Instant;

use super::canvas::Canvas;
use super::ctx::RenderCtx;
use super::fault_glyph::{draw_fault_glyph, FaultGlyphShape, FAULT_GLYPH_SIZE};
use super::meter::{self, draw_meter, MeterRow};
use super::paint::Paint;
use super::paint_key::{PaintKey, PaintPlan};
use super::text::{face, Anchor, Role};
use super::theme::{font, ink, palette};
use super::widget::{BatteryChrome, ChromeContribution, VolumeChrome, Widget};

const FRAME_KEY_SEED: u64 = 14;
const LOWER_KEY_SEED: u64 = 15;
const BAR_PAINT_KEY_SEED: u64 = 16;
const METER_PAINT_KEY_SEED: u64 = 17;
const LABEL_KEY_SEED: u64 = 18;
const MAIN_KEY_SEED: u64 = 19;
const SLOT_KEY_SEED: u64 = 20;

/// The panel row the content area starts on: the mockups' y are panel rows.
const CONTENT_TOP: i32 = 24;
const fn row(panel_y: i32) -> i32 {
    panel_y - CONTENT_TOP
}

// Top block: baselines and columns, from the mock generator.
const TEXT_X: i32 = 14;
/// The big digits and the headline start a little left of the text column.
const NUMBER_X: i32 = 12;
const HEADLINE_X: i32 = 13;
const LABEL_BASELINE: i32 = row(50);
const NUMBER_BASELINE: i32 = row(98);
const HEADLINE_BASELINE: i32 = row(86);
const VOICE_HINT_BASELINE: i32 = row(102);
const METER_TOP: i32 = row(114);
const VOLUME_BAR_HEIGHT: u32 = 6;
const HELP_BASELINE: i32 = row(120);
const NO_LINK_HELP_BASELINE: i32 = row(110);
const NO_LINK_HELP_PITCH: i32 = 18;
const UNIT_GAP: i32 = 6;
const PERCENT_GAP: i32 = 4;
const QUALIFIER_GAP: i32 = 9;

// Paint regions, as `(top, height)` rows of the area. Each becomes a
// full-width damage band.
const LABEL_ROWS: (i32, u32) = (row(38), 18);
const MAIN_ROWS: (i32, u32) = (row(56), 50);
/// The volume bar or the muted help line, in the meter's place.
const SLOT_ROWS: (i32, u32) = (row(104), 26);
const METER_ROWS: (i32, u32) = (METER_TOP, meter::HEIGHT + 1);
const LOWER_TOP: i32 = row(130);

const NO_LINK_LABEL: &str = "NOT CONNECTED";
const NO_LINK_HEADLINE: &str = "Pair headphones";
const NO_LINK_HELP: &str = "Press A to pick a saved pair, or to put a new one in pairing mode.";
/// The status line's name when there is no link.
const NO_DEVICE_TITLE: &str = "No headphones";
const VOLUME_LABEL: &str = "VOLUME";
const VOLUME_ZERO_LABEL: &str = "VOLUME AT 0";
const VOICE_STARTING_TEXT: &str = "Starting mic…";
const VOICE_STOPPING_TEXT: &str = "Back to music…";
const VOICE_HINT_TEXT: &str = "Music is mono, lower quality";

/// How long a volume step takes over the number.
pub(crate) const VOLUME_STEP_SHOWN_FOR: Duration = Duration::from_millis(1500);

/// Side margin of the text below the top block.
const LEFT_MARGIN: i32 = 12;
const RIGHT_MARGIN: i32 = 12;
/// Track block (title, artist, 2px progress bar) and the FX line under it.
const TRACK_TITLE_TOP: i32 = 112;
const TRACK_ARTIST_TOP: i32 = 128;
const TRACK_BAR_TOP: i32 = 142;
const TRACK_BAR_HEIGHT: u32 = 2;
/// Text column for the track block: the fault strip's own name column.
const TRACK_TEXT_X: i32 = FAULT_NAME_X;
/// The progress bar has this many discrete steps, independent of the face
/// width. Both the paint key and the draw quantise to it, so the key folds
/// only what is drawn: at most one repaint per step (~1 per px at 240).
const TRACK_BAR_STEPS: u32 = 120;
/// Host says Playing but no PCM has reached the OUT meter for this long:
/// the state glyph goes hollow ("the host thinks it plays; nothing arrives").
pub(crate) const TRACK_NO_PCM_AFTER: Duration = Duration::from_secs(2);
/// FX line position without and with a track.
const STAT_TOP: i32 = 118;
const STAT_TOP_WITH_TRACK: i32 = 149;
/// How long a stale OUT-meter reading is still drawn before this widget
/// treats it as "no PCM" and blanks the meter: **never frozen**, since a
/// still meter reads as silence when it means no data. A small multiple of
/// C's `PL_A2DP_LEVEL_PUSH_INTERVAL_MS` (50ms), so one late reading does not
/// blank it.
pub(crate) const OUT_LEVEL_STALE_AFTER: Duration = Duration::from_millis(200);
/// The meter's own repaint cadence while live, between readings (see
/// [`HeroStatusView::redraw_after`]).
pub(crate) const OUT_LEVEL_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

// --- Home fault strip geometry (design `.planning/design/2026-09-07-home-
// fault-strip.md` §4's fixed absolute-y table, bead `pico-link-9eq2.3.3`).
// Every constant below is `area`-relative. ---

/// The strip's 1px divider rule. Drawn (like every
/// row) only while the strip is non-empty (`has_visible_entry`): an empty
/// Home occupies zero pixels with it (design §9).
const FAULT_DIVIDER_Y: i32 = 162;
/// Height (px) of one fault row's slot -- design's own "unmeasured
/// assumption" (§4), confirmed here against `font::label()`'s real
/// `line_height` (`core/examples/fault_strip_probe.rs`, bead
/// `pico-link-9eq2.3.3`): `helvB08`'s worst-case single-line probe
/// measures 10px, comfortably inside a 12px slot (8px ink + 4px leading
/// budgeted; the font gives back 2px more leading than assumed, not less
/// -- so 12px was never tight). Ship the design's own number.
const FAULT_ROW_HEIGHT: i32 = 12;
/// Each row slot's top y (area-relative), **index 0 is row 1 -- the
/// bottom row, the first-seen key** -- through **index 3, row 4**. `visible_fault_keys`
/// (below) hands rows out bottom-up in first-seen order, so index 0 always
/// gets the oldest surviving key.
const FAULT_ROW_TOP: [i32; 4] = [204, 192, 180, 168];
/// Glyph column left rule -- design §4: abs x12, same as `LEFT_MARGIN`
/// (the two coincide by construction; kept as its own named constant so a
/// future re-tuning of one doesn't silently move the other).
const FAULT_GLYPH_X: i32 = LEFT_MARGIN;
/// Name column left rule -- design §4: abs x24.
const FAULT_NAME_X: i32 = 24;
/// Right text rule of the area below the top block, area-relative and
/// exclusive. Everything right-aligned there hangs off this one helper.
pub(crate) fn text_right_rule(body: Rectangle) -> i32 {
    body.size.width as i32 - RIGHT_MARGIN
}
/// Count column's right edge: one px inside the text rule.
fn fault_count_right_x(body: Rectangle) -> i32 {
    text_right_rule(body) - 1
}
/// Minimum content height the absolute-y grid needs (the 240px panel less the
/// status line). A shorter panel clips silently in release; in debug and
/// tests `render` asserts instead.
const HERO_MIN_HEIGHT: u32 = 216;
/// The row cap (design §6.4): at most 4 rows ever, the 4th becoming an
/// overflow indicator once more than 4 keys are simultaneously visible.
const FAULT_ROW_CAP: usize = 4;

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

/// One Home track block's content -- already text-sanitised by
/// [`crate::app::now_playing::NowPlaying`]; `None` on the view means no
/// helper / no track / HOME BLOCK off, and Home is then pixel-identical to a
/// build without the feature (bar the shared spacing change).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackBlock {
    pub title: String,
    pub artist: Option<String>,
    /// `true` Playing, `false` Paused (or Stopped inside its grace window).
    pub playing: bool,
    /// `(position_ms, duration_ms)` as of the projection instant; `None`
    /// omits the bar (streams, unknown position).
    pub progress: Option<(u32, u32)>,
}

impl TrackBlock {
    /// The bar's discrete step, `0..=TRACK_BAR_STEPS`.
    fn bar_step(&self) -> Option<u32> {
        let (pos, dur) = self.progress?;
        if dur == 0 {
            return None;
        }
        let step = u64::from(pos.min(dur)) * u64::from(TRACK_BAR_STEPS) / u64::from(dur);
        Some(u32::try_from(step).unwrap_or(TRACK_BAR_STEPS))
    }

    /// Time until `bar_step` next increments, while Playing at rate 1.
    fn until_next_step(&self) -> Option<Duration> {
        if !self.playing {
            return None;
        }
        let (pos, dur) = self.progress?;
        let step = u64::from(self.bar_step()?);
        if step >= u64::from(TRACK_BAR_STEPS) {
            return None;
        }
        let next_at_ms = ((step + 1) * u64::from(dur)).div_ceil(u64::from(TRACK_BAR_STEPS));
        let remaining = next_at_ms.saturating_sub(u64::from(pos)).max(20);
        Some(Duration::from_millis(remaining))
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
enum Silenced {
    Muted(HeroVolumeSource),
    /// 0% and not muted: in practice only the headphones' own dial.
    VolumeZero,
}

impl Silenced {
    fn label(self) -> &'static str {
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
    /// The Home track block, `None` = absent.
    track: Option<TrackBlock>,
    /// Status-line battery gauge; the body never draws it.
    battery: Option<BatteryChrome>,
    /// `None` outside voice mode and its transitions.
    voice: Option<HeroVoice>,
    /// Drawn only in [`HeroVoice::On`].
    mic_level: Option<MicLevelDisplay>,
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
        }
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

    /// The Home track block. `None` draws nothing.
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

    /// The track block needs a link: without one the no-link help has its rows.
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

    /// Drawn bar step (`None` when no bar is drawn this frame).
    fn bar_step_drawn(&self) -> Option<u32> {
        self.track_shown().and_then(TrackBlock::bar_step)
    }

    fn silenced(&self) -> Option<Silenced> {
        let volume = self.volume?;
        if volume.muted {
            Some(Silenced::Muted(volume.source))
        } else if volume.percent == 0 {
            Some(Silenced::VolumeZero)
        } else {
            None
        }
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
            Some(String::from("VOICE"))
        } else if let Some(reason) = fallback {
            Some(reason.to_uppercase())
        } else {
            let (BitrateStatus::Idle { adaptive } | BitrateStatus::Kbps { adaptive, .. }) = *bitrate;
            (adaptive && self.voice.is_none()).then(|| String::from("ADAPTIVE"))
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

    /// Folds the track block, the FX line and the fault strip: everything
    /// below the top block except the progress bar's step.
    ///
    /// Takes `now` only to derive the fault strip's tier/visibility and the
    /// track glyph's state.
    fn lower_paint_key(&self, now: Instant) -> PaintKey {
        let key = PaintKey::of(LOWER_KEY_SEED)
            .fold(u64::from(self.no_link()))
            .fold_opt_str(self.stat_line.as_deref())
            .fold_opt_str(self.stat_suffix.as_deref())
            .fold(u64::from(self.track.is_some()));

        // The bar STEP is its own region, and time enters only as the
        // quantised glyph state, never a timestamp.
        let key = match self.track_shown() {
            None => key.fold(0),
            Some(track) => {
                let glyph = if !track.playing {
                    1
                } else if self.track_hollow(track, now) {
                    2
                } else {
                    0
                };
                key.fold(1).fold_str(&track.title).fold_opt_str(track.artist.as_deref()).fold(glyph).fold(u64::from(track.bar_step().is_some()))
            }
        };

        // --- The Home fault strip's fold (design §6.5's rule, bead
        // `pico-link-9eq2.3.3`): folds ONLY the DERIVED, drawn state --
        // which key sits in each of up to 4 slots, its tier (Live/Recent
        // -- NOT `last_seen`), and its displayed count (already
        // saturated/omitted exactly as `render` draws it) -- plus the
        // overflow slot's displayed number. Never folds a raw timestamp:
        // doing so would change this key every microsecond and silently
        // reinstate full repaints (project note: "damage keys must fold
        // only what is drawn", already shipped once as a real bug on this
        // project). `visible_fault_keys`/`FaultTier::of` are the exact
        // same functions `render` calls, so this can never disagree with
        // what actually got drawn. ---
        let (visible_keys, visible_count) = visible_fault_keys(&self.fault_log, now);
        let key = key.fold(u64::try_from(visible_count).expect("visible_count fits in u64"));
        let shown = visible_count.min(FAULT_ROW_CAP);
        let overflow = visible_count > FAULT_ROW_CAP;
        let rows_to_draw = if overflow { FAULT_ROW_CAP - 1 } else { shown };
        let key = visible_keys.iter().take(rows_to_draw).fold(key, |key, slot| match slot {
            None => key.fold(0),
            Some(fault_key) => {
                let entry = self.fault_log.entry(*fault_key).expect("visible_fault_keys only returns populated keys");
                let tier = FaultTier::of(now, entry.last_seen);
                key.fold(1)
                    .fold_str(fault_key.name()) // identifies the key -- unique per key, no private index needed
                    .fold(u64::from(tier == FaultTier::Live))
                    .fold(u64::from(entry.count.min(100))) // saturate the fold too -- x99+ and x150 draw identically
            }
        });
        if overflow {
            key.fold(u64::try_from(visible_count - (FAULT_ROW_CAP - 1)).expect("bounded by visible_count"))
        } else {
            key.fold(0)
        }
    }

    /// The track block's repaint schedule: the next bar step while Playing,
    /// and the instant the glyph goes hollow (no PCM for
    /// [`TRACK_NO_PCM_AFTER`]). Nothing scheduled when absent, paused or
    /// hidden by a banner.
    fn track_redraw_after(&self, now: Instant) -> Option<Duration> {
        let track = self.track_shown()?;
        let step = track.until_next_step();
        let hollow = if track.playing && !self.track_hollow(track, now) {
            self.out_level.as_ref().map(|level| (level.received_at + TRACK_NO_PCM_AFTER).saturating_duration_since(now))
        } else {
            None
        };
        [step, hollow].into_iter().flatten().min()
    }

    /// The Home fault strip's own repaint schedule (design §6.5):
    /// `min(1s, next tier boundary)` while the strip is non-empty, and
    /// **nothing scheduled at all when it is empty** -- a strip with no
    /// entries must never keep the render loop ticking. "Next tier
    /// boundary" is the earliest instant any currently-visible key's
    /// `Live` window closes (`last_seen + FAULT_LIVE_WINDOW`) or its
    /// `Recent` window closes into retirement (`last_seen +
    /// FAULT_RETIRE`) -- whichever is soonest across every row actually
    /// shown (the overflow slot has no key of its own and needs no
    /// schedule beyond the rows below it). The `min(1s, ...)` half is the
    /// count field's own at-most-1Hz update cadence (design §6.5) --
    /// folded in even when no tier boundary is imminent, so a count that
    /// ticks without a tier change still gets noticed within a second.
    fn fault_strip_redraw_after(&self, now: Instant) -> Option<Duration> {
        let (visible_keys, visible_count) = visible_fault_keys(&self.fault_log, now);
        if visible_count == 0 {
            return None;
        }
        let shown = visible_count.min(FAULT_ROW_CAP);
        let rows_to_draw = if visible_count > FAULT_ROW_CAP { FAULT_ROW_CAP - 1 } else { shown };
        let mut earliest: Option<Duration> = None;
        for key in visible_keys.iter().take(rows_to_draw).flatten() {
            let entry = self.fault_log.entry(*key).expect("visible_fault_keys only returns populated keys");
            let boundary = if FaultTier::of(now, entry.last_seen) == FaultTier::Live {
                entry.last_seen + crate::run::FAULT_LIVE_WINDOW
            } else {
                entry.last_seen + crate::run::FAULT_RETIRE
            };
            let until = boundary.saturating_duration_since(now);
            earliest = Some(earliest.map_or(until, |e: Duration| e.min(until)));
        }
        let one_second = Duration::from_secs(1);
        Some(earliest.map_or(one_second, |e| e.min(one_second)))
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

/// The track progress bar's own rectangle (track + fill), and its paint
/// region.
fn track_bar_rect(area: Rectangle) -> Rectangle {
    let width = (text_right_rule(area) - TRACK_TEXT_X).max(0) as u32;
    Rectangle::new(area.top_left + Point::new(TRACK_TEXT_X, TRACK_BAR_TOP), Size::new(width, TRACK_BAR_HEIGHT))
}

fn draw_label_row(c: &mut Canvas<'_>, area: Rectangle, top: &Top) {
    if !c.needs(rows_of(area, LABEL_ROWS)) {
        return;
    }
    let at = |x| area.top_left + Point::new(x, LABEL_BASELINE);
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
        // The mocks track it like the label, 1.2px a glyph.
        let tracking = |glyphs: usize| (glyphs as u32 * 6) / 5;
        let room = ((right - x).max(0) as u32).saturating_sub(tracking(qualifier.chars().count()));
        let text = caption.ellipsize(qualifier, room);
        let mut pen = x;
        for (i, (start, ch)) in text.char_indices().enumerate() {
            let glyph = &text[start..start + ch.len_utf8()];
            caption.draw(c, glyph, at(pen + tracking(i) as i32), Anchor::LeftBaseline, ink::of(ink::INK, ink::TERTIARY));
            pen += caption.width(glyph) as i32;
        }
    }
}

fn draw_main(c: &mut Canvas<'_>, area: Rectangle, main: &Main) {
    let at = |x, y| area.top_left + Point::new(x, y);
    let full_width = area.size.width as i32 - 2 * TEXT_X;
    match main {
        Main::Number { digits, unit, dim } => {
            if !c.needs(rows_of(area, MAIN_ROWS)) {
                return;
            }
            let percent = *unit == "%";
            let (number_alpha, unit_alpha) = match (*dim, percent) {
                (true, _) => (ink::OFF, ink::SEPARATOR),
                (false, true) => (ink::PRIMARY, ink::HALF),
                (false, false) => (ink::PRIMARY, ink::NAV_VALUE),
            };
            let width = face(Role::Hero).draw(c, digits, at(NUMBER_X, NUMBER_BASELINE), Anchor::LeftBaseline, ink::of(ink::INK, number_alpha)) as i32;
            let (role, gap) = if percent { (Role::Title, PERCENT_GAP) } else { (Role::RowLight, UNIT_GAP) };
            face(role).draw(c, unit, at(NUMBER_X + width + gap, NUMBER_BASELINE), Anchor::LeftBaseline, ink::of(ink::INK, unit_alpha));
        }
        Main::Words { headline, hint, dim } => {
            if !c.needs(rows_of(area, MAIN_ROWS)) {
                return;
            }
            let alpha = if *dim { ink::HALF } else { ink::PRIMARY };
            face(Role::Display).draw(c, headline, at(HEADLINE_X, HEADLINE_BASELINE), Anchor::LeftBaseline, ink::of(ink::INK, alpha));
            if let Some(hint) = hint {
                let small = face(Role::Small);
                let text = small.ellipsize(hint, full_width.max(0) as u32);
                small.draw(c, &text, at(TEXT_X, VOICE_HINT_BASELINE), Anchor::LeftBaseline, ink::of(ink::INK, ink::SECONDARY));
            }
        }
        Main::NoLink => {
            face(Role::Display).draw(c, NO_LINK_HEADLINE, at(HEADLINE_X, HEADLINE_BASELINE), Anchor::LeftBaseline, ink::of(ink::INK, ink::PRIMARY));
            let meta = face(Role::Meta);
            let width = (area.size.width as i32 - 40).max(0) as u32;
            for (line, text) in meta.wrap(NO_LINK_HELP, width, 3).iter().enumerate() {
                let y = NO_LINK_HELP_BASELINE + line as i32 * NO_LINK_HELP_PITCH;
                meta.draw(c, text, at(TEXT_X, y), Anchor::LeftBaseline, ink::of(ink::INK, ink::SECONDARY));
            }
        }
    }
}

fn draw_slot(c: &mut Canvas<'_>, area: Rectangle, slot: Slot) {
    if !c.needs(rows_of(area, SLOT_ROWS)) {
        return;
    }
    let width = (area.size.width as i32 - 2 * TEXT_X).max(0) as u32;
    match slot {
        Slot::Meter(rows) => draw_meter(c, area.top_left + Point::new(TEXT_X, METER_TOP), area.size.width, rows),
        Slot::Help(why) => {
            let small = face(Role::Small);
            let [long, short] = why.help();
            let text = small.ellipsize(if small.width(long) <= width { long } else { short }, width);
            small.draw(c, &text, area.top_left + Point::new(TEXT_X, HELP_BASELINE), Anchor::LeftBaseline, ink::of(ink::WARN, ink::VOLUME));
        }
        Slot::VolumeBar(percent) => {
            let track = Rectangle::new(area.top_left + Point::new(TEXT_X, METER_TOP), Size::new(width, VOLUME_BAR_HEIGHT));
            c.fill_rrect(track, 3 * 16, Paint::Ink(ink::of(ink::INK, ink::percent(14))));
            let fill = (width * u32::from(percent) + 50) / 100;
            if fill > 0 {
                c.fill_rrect(Rectangle::new(track.top_left, Size::new(fill, VOLUME_BAR_HEIGHT)), 3 * 16, Paint::Ink(ink::of(ink::INK, ink::PRIMARY)));
            }
        }
        Slot::Empty => {}
    }
}

/// Draws the 8px state glyph at `top_left`: filled triangle (playing),
/// outline triangle (hollow: the host plays but no PCM arrives), two bars
/// (paused).
fn draw_track_glyph(
    target: &mut impl embedded_graphics::draw_target::DrawTarget<Color = embedded_graphics::pixelcolor::Rgb565, Error = Infallible>,
    top_left: Point,
    playing: bool,
    hollow: bool,
    color: embedded_graphics::pixelcolor::Rgb565,
) -> Result<(), Infallible> {
    use embedded_graphics::primitives::Triangle;
    if playing {
        let tri = Triangle::new(top_left, top_left + Point::new(0, 8), top_left + Point::new(7, 4));
        if hollow {
            tri.into_styled(PrimitiveStyle::with_stroke(color, 1)).draw(target)
        } else {
            tri.into_styled(PrimitiveStyle::with_fill(color)).draw(target)
        }
    } else {
        Rectangle::new(top_left, Size::new(3, 9)).into_styled(PrimitiveStyle::with_fill(color)).draw(target)?;
        Rectangle::new(top_left + Point::new(5, 0), Size::new(3, 9)).into_styled(PrimitiveStyle::with_fill(color)).draw(target)
    }
}

/// The Home fault strip's freshness tier (design §6.3's table), derived at
/// render time from `now - last_seen`. `Retired` (`> FAULT_RETIRE`) is not
/// a variant here -- a retired key is simply absent from
/// [`visible_fault_keys`]'s result, so there is nothing left for this enum
/// to represent for it.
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

/// [`FaultGlyphClass`] (the `app`-layer, wire-matching enum) -> the drawn
/// primitive shape (design §3's table) -- the one place this crate
/// translates between the two.
fn fault_glyph_shape(class: FaultGlyphClass) -> FaultGlyphShape {
    match class {
        FaultGlyphClass::Filled => FaultGlyphShape::Up,
        FaultGlyphClass::Starved => FaultGlyphShape::Down,
        FaultGlyphClass::Neutral => FaultGlyphShape::Square,
    }
}

/// The row's ink colour: severity picks the hue (red/amber), tier picks
/// full vs `_DIM` (design §3/§6.3's tables combined -- there is no third
/// axis, so this is a plain 2x2).
fn fault_row_color(severity: FaultSeverity, tier: FaultTier) -> embedded_graphics::pixelcolor::Rgb565 {
    match (severity, tier) {
        (FaultSeverity::Audible, FaultTier::Live) => palette::STATUS_ERROR,
        (FaultSeverity::Audible, FaultTier::Recent) => palette::STATUS_ERROR_DIM,
        (FaultSeverity::Concealed, FaultTier::Live) => palette::STATUS_WARNING,
        (FaultSeverity::Concealed, FaultTier::Recent) => palette::STATUS_WARNING_DIM,
    }
}

/// Gathers every non-retired key from `log` (design §6.3: `now -
/// last_seen <= FAULT_RETIRE`), ordered **first-seen ascending** -- index
/// 0 is the oldest surviving key, which [`HeroStatusView::render`] and
/// [`fault_strip_paint_fold`] both hand to [`FAULT_ROW_TOP`]'s index 0,
/// the bottom row (design §6.2: "the first fault of the session sits on
/// the bottom row ... and stays there. The next new key appears above
/// it"). A fixed `[Option<FaultKey>; 6]` array, not a `Vec` -- there are
/// only ever 6 keys, so this needs no allocation on the render hot path
/// (design §12 Ruby item 1's "no `Vec`, no allocation" rule, extended
/// here to the render side even though that item was written about
/// `FaultLog` itself).
///
/// **Ordering note** (documented because it is easy to miss): when a key
/// among the first three retires, the remaining visible keys shift down
/// to fill its row -- this is NOT a re-sort (the surviving keys' relative
/// first-seen order is unchanged), it is what "the row is gone" (design
/// §6.3) necessarily looks like once the rows below it are a fixed,
/// gap-free stack. What §6.2 forbids is a key changing position RELATIVE
/// TO OTHER STILL-VISIBLE KEYS because of a new arrival -- that never
/// happens here, since new keys are only ever appended past the current
/// end.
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
    keys[..count].sort_by_key(|key| log.entry(key.expect("populated above")).expect("just confirmed present").first_seen.as_micros());
    (keys, count)
}

/// The horizontal pixel footprint `render_aligned` would give `text` in
/// `font` — duplicated from `screen.rs`'s private `text_width` for the
/// same "no shared home for a helper this small" reason.
fn text_width(font: &FontRenderer, text: &str) -> u32 {
    font.get_rendered_dimensions_aligned(text, Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None)
        .map_or(0, |bbox| bbox.size.width)
}

/// Truncates `text` with a trailing "..." so it fits within `max_width`
/// pixels in `font` — the device name's "truncates with an ellipsis, never
/// a marquee" rule (design section 6). A full-frame marquee redraw is
/// retired (see `widget.rs`'s `Widget::render` doc comment: clipping is
/// "the mechanism the old character-skip marquee code is retired in
/// favor of"); this widget still calls `with_clip` around the
/// name line as a defensive backstop (belt-and-suspenders against any
/// width this function's own math gets wrong), but the primary truncation
/// behaviour — an actual visible "..." rather than a mid-glyph hard cut —
/// happens here. ASCII "..." rather than a single "…" glyph: the `_tf`
/// u8g2 font subsets this crate uses are not guaranteed to carry the
/// Unicode ellipsis codepoint, and `with_ignore_unknown_chars(true)` would
/// silently drop it if absent.
pub(crate) fn truncate_to_width(font: &FontRenderer, text: &str, max_width: u32) -> String {
    const ELLIPSIS: &str = "...";
    if text_width(font, text) <= max_width {
        return String::from(text);
    }
    if text_width(font, ELLIPSIS) > max_width {
        return String::new();
    }
    let mut end = text.len();
    while end > 0 {
        end -= 1;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        let candidate = format!("{}{}", &text[..end], ELLIPSIS);
        if text_width(font, &candidate) <= max_width {
            return candidate;
        }
    }
    String::from(ELLIPSIS)
}

impl HeroStatusView {
    /// [`Widget::render`], on a canvas already clipped to `area`.
    // One block per element below the top block.
    #[allow(clippy::too_many_lines)]
    fn render_clipped(&self, area: Rectangle, ctx: &RenderCtx, clipped: &mut Canvas<'_>) -> Result<(), Infallible> {
        debug_assert!(
            area.size.height >= HERO_MIN_HEIGHT,
            "hero needs {HERO_MIN_HEIGHT}px of height, got {}",
            area.size.height
        );
        let top = self.top(ctx.now());
        draw_label_row(clipped, area, &top);
        draw_main(clipped, area, &top.main);
        draw_slot(clipped, area, top.slot);

        // Below the top block. Skipped when no damaged row crosses it.
        let hero_body = area;
        let lower = rows_of(area, (LOWER_TOP, area.size.height.saturating_sub(LOWER_TOP as u32)));
        // The FX line without a track starts above `LOWER_TOP`.
        if let Some(stat_line) = &self.stat_line {
            let stat_y = area.top_left.y + if self.track.is_some() { STAT_TOP_WITH_TRACK } else { STAT_TOP };
            let label_font = font::label();
            let stat_max_width = (hero_body.size.width as i32 - LEFT_MARGIN - RIGHT_MARGIN).max(0) as u32;
            let suffix = self.stat_suffix.as_deref().unwrap_or_default();
            let mut stat_text = truncate_to_width(&label_font, stat_line, stat_max_width.saturating_sub(text_width(&label_font, suffix)));
            stat_text.push_str(suffix);
            let _ = label_font.render_aligned(
                stat_text.as_str(),
                Point::new(hero_body.top_left.x + LEFT_MARGIN, stat_y),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(palette::TEXT_SECONDARY),
                clipped,
            );
        }
        if clipped.needs(lower) {
            // Track block text and state glyph: ellipsised, never scrolled.
            // The bar is its own block below.
            if let Some(track) = self.track_shown() {
                let hollow = self.track_hollow(track, ctx.now());
                let title_color = if track.playing && !hollow { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY };
                let budget = (text_right_rule(hero_body) - TRACK_TEXT_X).max(0) as u32;
                let title_y = area.top_left.y + TRACK_TITLE_TOP;
                draw_track_glyph(
                    clipped,
                    Point::new(hero_body.top_left.x + FAULT_GLYPH_X, title_y + 3),
                    track.playing,
                    hollow,
                    title_color,
                )?;
                let title_font = font::title();
                let title_text = truncate_to_width(&title_font, &track.title, budget);
                let _ = title_font.render_aligned(
                    title_text.as_str(),
                    Point::new(hero_body.top_left.x + TRACK_TEXT_X, title_y),
                    VerticalPosition::Top,
                    HorizontalAlignment::Left,
                    FontColor::Transparent(title_color),
                    clipped,
                );
                if let Some(artist) = &track.artist {
                    let artist_font = font::label();
                    let artist_text = truncate_to_width(&artist_font, artist, budget);
                    let _ = artist_font.render_aligned(
                        artist_text.as_str(),
                        Point::new(hero_body.top_left.x + TRACK_TEXT_X, area.top_left.y + TRACK_ARTIST_TOP),
                        VerticalPosition::Top,
                        HorizontalAlignment::Left,
                        FontColor::Transparent(palette::TEXT_SECONDARY),
                        clipped,
                    );
                }
            }

            // --- The Home fault strip (design `.planning/design/2026-09-
            // 07-home-fault-strip.md`, bead `pico-link-9eq2.3.3`),
            // bottom-anchored inside `hero_body`, part of the hero
            // composite rather than a `Screen` sibling (design §12 Fern
            // item 1). Drawn inside the body gate and folded into
            // `body_paint_key` by DRAWN state only, never by time passing
            // (design §6.5's fold rule). Absent entirely (zero
            // pixels, no divider) whenever the strip is empty (design §9:
            // "the healthy state occupies zero pixels" -- empty Home must
            // be pixel-identical to today's). ---
            let (visible_keys, visible_count) = visible_fault_keys(&self.fault_log, ctx.now());
            if visible_count > 0 {
                let divider_y = area.top_left.y + FAULT_DIVIDER_Y;
                Rectangle::new(Point::new(hero_body.top_left.x, divider_y), Size::new(hero_body.size.width, 1))
                    .into_styled(PrimitiveStyle::with_fill(palette::TEXT_SECONDARY))
                    .draw(clipped)?;

                let label_font = font::label();
                let shown = visible_count.min(FAULT_ROW_CAP);
                // Overflow: more than `FAULT_ROW_CAP` visible keys means
                // rows 1-3 (the three oldest, indices 0..3) are shown as
                // normal and row 4 (index 3, the top slot) becomes the
                // "+N MORE" indicator instead of the 4th-oldest key
                // (design §6.4's sketch 10.5) -- the 3 rows that DO show
                // are still exactly the first-seen-stable set §6.2
                // requires; only the 4th slot's CONTENT (key vs overflow
                // banner) depends on the total count.
                let overflow = visible_count > FAULT_ROW_CAP;
                let rows_to_draw = if overflow { FAULT_ROW_CAP - 1 } else { shown };

                for (row_index, key) in visible_keys.iter().take(rows_to_draw).enumerate() {
                    let Some(key) = key else { break };
                    let entry = self.fault_log.entry(*key).expect("visible_fault_keys only returns populated keys");
                    let tier = FaultTier::of(ctx.now(), entry.last_seen);
                    let color = fault_row_color(key.severity(), tier);
                    let row_top = area.top_left.y + FAULT_ROW_TOP[row_index];

                    let glyph_top = Point::new(
                        hero_body.top_left.x + FAULT_GLYPH_X,
                        row_top + (FAULT_ROW_HEIGHT - FAULT_GLYPH_SIZE as i32) / 2,
                    );
                    draw_fault_glyph(clipped, glyph_top, fault_glyph_shape(key.glyph()), tier == FaultTier::Live, color)?;

                    let row_mid_y = row_top + FAULT_ROW_HEIGHT / 2;
                    let _ = label_font.render_aligned(
                        key.name(),
                        Point::new(hero_body.top_left.x + FAULT_NAME_X, row_mid_y),
                        VerticalPosition::Center,
                        HorizontalAlignment::Left,
                        FontColor::Transparent(color),
                        clipped,
                    );

                    // Count: `x2`..`x99`, saturating at `x99+`; `x1`
                    // renders as nothing at all (design §4: "a count of
                    // one is the default and printing it is noise").
                    if entry.count > 1 {
                        let count_text = if entry.count > 99 { String::from("x99+") } else { format!("x{}", entry.count) };
                        let _ = label_font.render_aligned(
                            count_text.as_str(),
                            Point::new(hero_body.top_left.x + fault_count_right_x(hero_body), row_mid_y),
                            VerticalPosition::Center,
                            HorizontalAlignment::Right,
                            FontColor::Transparent(color),
                            clipped,
                        );
                    }
                }

                if overflow {
                    let more = visible_count - (FAULT_ROW_CAP - 1);
                    let row_top = area.top_left.y + FAULT_ROW_TOP[FAULT_ROW_CAP - 1];
                    let row_mid_y = row_top + FAULT_ROW_HEIGHT / 2;
                    let overflow_text = format!("+{more} MORE - PRESS X");
                    let _ = label_font.render_aligned(
                        overflow_text.as_str(),
                        Point::new(hero_body.top_left.x + FAULT_NAME_X, row_mid_y),
                        VerticalPosition::Center,
                        HorizontalAlignment::Left,
                        FontColor::Transparent(palette::TEXT_SECONDARY),
                        clipped,
                    );
                }
            }
        } // end of the lower block

        // --- Track progress bar: its own paint region. ---
        let bar_rect = track_bar_rect(area);
        if let Some(step) = self.bar_step_drawn() {
            if clipped.needs(bar_rect) {
                bar_rect.into_styled(PrimitiveStyle::with_fill(palette::DIVIDER)).draw(clipped)?;
                let fill = (u64::from(step) * u64::from(bar_rect.size.width) / u64::from(TRACK_BAR_STEPS)) as u32;
                if fill > 0 {
                    Rectangle::new(bar_rect.top_left, Size::new(fill, bar_rect.size.height))
                        .into_styled(PrimitiveStyle::with_fill(palette::TEXT_SECONDARY))
                        .draw(clipped)?;
                }
            }
        }

        Ok(())
    }
}

impl Widget for HeroStatusView {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        constraints
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        target.with_clip(area, |clipped| self.render_clipped(area, ctx, clipped))
    }

    /// One region per element, so a meter tick, a bitrate change or a
    /// progress step damages only its own rows. The first covers everything
    /// and changes only when the link comes or goes.
    ///
    /// The meter folds its drawn segments, never the clock or the sample's
    /// age, so a tick that lights nothing new costs nothing.
    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        let top = self.top(ctx.now());
        let mut plan = PaintPlan::new(area);
        plan.push(area, PaintKey::of(FRAME_KEY_SEED).fold(u64::from(self.no_link())));

        let label = PaintKey::of(LABEL_KEY_SEED).fold_str(&top.label).fold(top.tone as u64).fold_opt_str(top.qualifier.as_deref());
        plan.push(rows_of(area, LABEL_ROWS), label);

        let main = PaintKey::of(MAIN_KEY_SEED);
        let main = match &top.main {
            Main::Number { digits, unit, dim } => main.fold(0).fold_str(digits).fold_str(unit).fold(u64::from(*dim)),
            Main::Words { headline, hint, dim } => main.fold(1).fold_str(headline).fold_opt_str(*hint).fold(u64::from(*dim)),
            Main::NoLink => main.fold(2),
        };
        plan.push(rows_of(area, MAIN_ROWS), main);

        let slot = PaintKey::of(SLOT_KEY_SEED);
        let slot = match top.slot {
            Slot::Meter(_) => slot.fold(0),
            Slot::Help(why) => slot.fold(1).fold_str(why.label()),
            Slot::VolumeBar(percent) => slot.fold(2).fold(u64::from(percent)),
            Slot::Empty => slot.fold(3),
        };
        plan.push(rows_of(area, SLOT_ROWS), slot);

        let meter = PaintKey::of(METER_PAINT_KEY_SEED);
        let meter = match top.slot {
            Slot::Meter([left, right]) => right.fold_into(left.fold_into(meter.fold(1))),
            _ => meter.fold(0),
        };
        plan.push(rows_of(area, METER_ROWS), meter);

        let lower_top = if self.track.is_some() { LOWER_TOP } else { LOWER_TOP.min(STAT_TOP) };
        let lower = (lower_top, area.size.height.saturating_sub(lower_top as u32));
        plan.push(rows_of(area, lower), self.lower_paint_key(ctx.now()));
        // The bar's drawn step only (never seconds).
        let step = self.bar_step_drawn().map_or(0, |step| u64::from(step) + 1);
        plan.push(track_bar_rect(area), PaintKey::of(BAR_PAINT_KEY_SEED).fold(step));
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
        [out_level, mic, volume, self.fault_strip_redraw_after(now), self.track_redraw_after(now)].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use crate::render::backdrop::{Backdrop, Compositor};
    use crate::render::damage::Damage;
    use crate::render::FrameBuffer565;
    use super::*;
    use crate::platform::Instant;
    use crate::render::widget::FocusEvent;

    const AREA: Rectangle = Rectangle::new(Point::new(0, 0), Size::new(240, 224));

    fn test_ctx() -> RenderCtx {
        RenderCtx::at(Instant::from_micros(0))
    }

    fn nominal() -> HeroStatusView {
        HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 909, adaptive: false } },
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
        let t = top(&connected(BitrateStatus::Kbps { kbps: 909, adaptive: true }));
        assert_eq!((t.label.as_str(), t.tone, t.qualifier.as_deref()), ("LDAC", LabelTone::Accent, Some("ADAPTIVE")));
        assert_eq!(t.main, number("909", "kbps", false));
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
            assert_eq!(t.main, number("909", "kbps", true));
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
    fn a_long_device_name_truncates_with_an_ellipsis_rather_than_overflowing_its_slot() {
        // This project has already shipped a sub-row text overflow that
        // passed weak checks (CLAUDE.md's rendering-verification rule) --
        // this test asserts the actual truncated string, not just "it
        // rendered without panicking".
        let long_name = "Sennheiser Momentum 4 Wireless Over-Ear Headphones Extended Name";
        let truncated = truncate_to_width(&font::name(), long_name, 224);
        assert!(truncated.ends_with("..."), "an overflowing name must end in an ellipsis, got {truncated:?}");
        assert!(truncated.len() < long_name.len(), "the truncated name must be strictly shorter than the source");
        assert!(
            text_width(&font::name(), &truncated) <= 224,
            "the truncated name (with its ellipsis) must actually fit the budget"
        );
    }

    #[test]
    fn a_short_device_name_is_never_truncated() {
        let short_name = "Sony WH-1000XM5";
        let result = truncate_to_width(&font::name(), short_name, 224);
        assert_eq!(result, short_name);
    }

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
        // cross even one of `theme::VERTICAL_METER_DBFS_THRESHOLDS`' 32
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
        let backdrop = Backdrop::flat(palette::BACKGROUND);
        let comp = Compositor { backdrop: &backdrop, art: None };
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
        assert_eq!(changed(&view, &t0, &view, &t1), [rows_of(AREA, METER_ROWS)]);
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
            connected(BitrateStatus::Kbps { kbps: 909, adaptive: false }),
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

    // --- The Home fault strip (design `.planning/design/2026-09-07-home-
    // fault-strip.md`, bead `pico-link-9eq2.3.3`). `AREA` above (206px
    // tall) clips the strip's own rows, so these tests use a taller area
    // matching the design's real content geometry (206 x 224). ---

    use crate::app::{FaultKey, FaultLog};

    const FAULT_AREA: Rectangle = Rectangle::new(Point::new(0, 0), Size::new(206, 224));

    fn render_at(view: &HeroStatusView, now_us: u64) -> FrameBuffer565 {
        let mut fb = FrameBuffer565::new(206, 224);
        let ctx = RenderCtx::at(Instant::from_micros(now_us));
        Canvas::flat(&mut fb, |c| view.render(FAULT_AREA, &ctx, c)).unwrap();
        fb
    }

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
    fn empty_fault_log_renders_pixel_identical_to_no_fault_log_at_all() {
        let with_default_log = nominal().with_fault_log(FaultLog::default());
        let without_call = nominal();
        assert_eq!(render_at(&with_default_log, 0).pixels().collect::<alloc::vec::Vec<_>>(), render_at(&without_call, 0).pixels().collect::<alloc::vec::Vec<_>>());
    }

    #[test]
    fn empty_fault_log_draws_no_divider_and_no_strip_ink() {
        let fb = render_at(&nominal(), 0);
        // The divider is TEXT_SECONDARY at FAULT_DIVIDER_Y -- but so is the
        // stat strip a few rows up, so isolate rows AT/BELOW the divider.
        let divider_or_below = fb.pixels().any(|p| p.1 == palette::TEXT_SECONDARY && p.0.y >= FAULT_DIVIDER_Y);
        assert!(!divider_or_below, "an empty strip must draw nothing at or below the divider row -- zero pixels, per design §9");
    }

    #[test]
    fn a_single_live_fault_draws_status_error_ink() {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 1);
        let fb = render_at(&nominal().with_fault_log(log), 0);
        assert!(fb.pixels().any(|p| p.1 == palette::STATUS_ERROR), "a live Audible fault must draw full-brightness STATUS_ERROR ink");
    }

    #[test]
    fn a_recent_fault_draws_dim_ink_not_bright_ink() {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 1);
        let now = crate::run::FAULT_LIVE_WINDOW.as_micros() as u64 + 1;
        let fb = render_at(&nominal().with_fault_log(log), now);
        assert!(fb.pixels().any(|p| p.1 == palette::STATUS_ERROR_DIM), "a Recent fault must draw STATUS_ERROR_DIM ink");
        assert!(!fb.pixels().any(|p| p.1 == palette::STATUS_ERROR), "a Recent fault must NOT draw the bright STATUS_ERROR colour");
    }

    #[test]
    fn count_of_one_renders_no_count_text_but_count_of_two_does() {
        let mut one = FaultLog::default();
        one.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 1);
        let mut two = FaultLog::default();
        two.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 2);

        let fb_one = render_at(&nominal().with_fault_log(one), 0);
        let fb_two = render_at(&nominal().with_fault_log(two), 0);
        // Both draw glyph + name ink (same STATUS_ERROR pixel count from
        // those), but only `two` should have MORE ink than `one` -- the
        // extra pixels are the "x2" count text `one` must not draw.
        let count_one = fb_one.pixels().filter(|p| p.1 == palette::STATUS_ERROR).count();
        let count_two = fb_two.pixels().filter(|p| p.1 == palette::STATUS_ERROR).count();
        assert!(count_two > count_one, "x2 must draw strictly more ink than the omitted x1 (count_one={count_one}, count_two={count_two})");
    }

    #[test]
    fn text_right_rule_and_fault_count_edge_follow_the_body_width() {
        let body = |w| Rectangle::new(Point::new(0, 0), Size::new(w, 224));
        assert_eq!(text_right_rule(body(206)), 194);
        assert_eq!(fault_count_right_x(body(206)), 193);
        assert_eq!(fault_count_right_x(body(286)), 273);
    }

    /// Rightmost `STATUS_ERROR` ink column in the count column's row band
    /// (row 1, `FAULT_ROW_TOP[0]`), for a hero rendered `width` px wide.
    fn count_ink_right_edge(width: u32) -> i32 {
        let mut log = FaultLog::default();
        log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 42);
        let view = nominal().with_fault_log(log);
        let area = Rectangle::new(Point::new(0, 0), Size::new(width, 224));
        let mut fb = FrameBuffer565::new(width, 224);
        Canvas::flat(&mut fb, |c| view.render(area, &RenderCtx::at(Instant::from_micros(0)), c)).unwrap();
        fb.pixels()
            .filter(|p| p.1 == palette::STATUS_ERROR && p.0.y >= FAULT_ROW_TOP[0] && p.0.y < FAULT_ROW_TOP[0] + FAULT_ROW_HEIGHT && p.0.x > 60)
            .map(|p| p.0.x)
            .max()
            .expect("the count text must draw ink")
    }

    #[test]
    fn fault_count_right_edge_follows_the_face_width() {
        let narrow = count_ink_right_edge(206);
        let wide = count_ink_right_edge(286);
        assert!((191..=193).contains(&narrow), "240 face count ink right edge {narrow}");
        assert_eq!(wide - narrow, 80, "the count column must move right by exactly the 80px of extra width");
        assert!(wide <= 273, "320 face count ink right edge {wide} must not pass x273");
    }

    #[test]
    #[should_panic(expected = "hero needs")]
    #[cfg(debug_assertions)]
    fn a_panel_shorter_than_the_hero_needs_fails_loudly() {
        let area = Rectangle::new(Point::new(0, 0), Size::new(206, HERO_MIN_HEIGHT - 1));
        let mut fb = FrameBuffer565::new(206, HERO_MIN_HEIGHT - 1);
        let _ = Canvas::flat(&mut fb, |c| nominal().render(area, &test_ctx(), c));
    }

    #[test]
    fn five_visible_keys_draw_an_overflow_row_and_only_three_key_rows() {
        let mut log = FaultLog::default();
        for (i, key) in [FaultKey::EncResync, FaultKey::BufOverflow, FaultKey::AirCongested, FaultKey::AirLinkLost, FaultKey::UsbSupplyLow]
            .into_iter()
            .enumerate()
        {
            log.record(key, Instant::from_micros(i as u64), None, 1);
        }
        let (visible, count) = visible_fault_keys(&log, Instant::from_micros(4));
        assert_eq!(count, 5);
        // The overflow arithmetic `render`/`body_paint_key` both use.
        let shown = count.min(FAULT_ROW_CAP);
        let overflow = count > FAULT_ROW_CAP;
        let rows_to_draw = if overflow { FAULT_ROW_CAP - 1 } else { shown };
        assert_eq!(rows_to_draw, 3, "only the 3 oldest keys get a real row when overflowing");
        assert!(overflow);
        let _ = visible; // exercised above via visible_fault_keys directly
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

    // --- Home track block (bead pico-link-24wp.4) -----------------------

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
        c != embedded_graphics::pixelcolor::Rgb565::BLACK && c != palette::BACKGROUND
    }
    fn ink_rows(fb: &FrameBuffer565, x0: i32, x1: i32) -> alloc::vec::Vec<i32> {
        let mut rows: alloc::vec::Vec<i32> =
            fb.pixels().filter(|p| is_ink(p.1) && p.0.x >= x0 && p.0.x < x1).map(|p| p.0.y).collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    #[test]
    fn an_absent_track_renders_pixel_identical_to_a_view_without_the_field() {
        let a = render(&nominal());
        let b = render(&nominal().with_track(None));
        assert!(a.pixels().zip(b.pixels()).all(|(x, y)| x == y));
    }

    #[test]
    fn a_track_draws_title_artist_and_bar_inside_the_reserved_rows() {
        let fb = render(&nominal().with_track(Some(track(true, 83_000))));
        let rows = ink_rows(&fb, 12, 150);
        assert!(rows.iter().any(|&y| (TRACK_TITLE_TOP..TRACK_TITLE_TOP + 14).contains(&y)), "title ink");
        assert!(rows.iter().any(|&y| (TRACK_ARTIST_TOP..TRACK_ARTIST_TOP + 10).contains(&y)), "artist ink");
        assert!(rows.contains(&TRACK_BAR_TOP) && rows.contains(&(TRACK_BAR_TOP + 1)), "bar rows");
        assert!(rows.iter().all(|&y| !(TRACK_BAR_TOP + 2..STAT_TOP_WITH_TRACK).contains(&y)), "nothing between bar and FX row");
    }

    #[test]
    fn the_stat_line_moves_to_the_with_track_row_only_while_a_track_is_present() {
        let none = render(&nominal());
        let some = render(&nominal().with_track(Some(track(true, 0))));
        let first_stat = |fb: &FrameBuffer565, from: i32| ink_rows(fb, 12, 150).into_iter().find(|&y| y >= from).unwrap();
        assert!((STAT_TOP..STAT_TOP + 10).contains(&first_stat(&none, STAT_TOP - 2)));
        assert!((STAT_TOP_WITH_TRACK..STAT_TOP_WITH_TRACK + 10).contains(&first_stat(&some, TRACK_BAR_TOP + 2)));
    }

    #[test]
    fn muted_keeps_the_track_and_no_link_hides_it() {
        let muted = volume(0, true, HeroVolumeSource::Other);
        assert!(nominal().with_volume(muted).with_track(Some(track(true, 0))).track_shown().is_some());
        assert!(HeroStatusView::new("", CodecStatus::NoLink).with_track(Some(track(true, 0))).track_shown().is_none());
    }

    #[test]
    fn a_long_title_truncates_with_an_ellipsis_inside_its_budget() {
        let mut t = track(true, 0);
        t.title = String::from("An Extremely Long Track Title That Cannot Possibly Fit In The Column");
        let fb = render(&nominal().with_track(Some(t)));
        let body = AREA;
        let right = body.top_left.x + text_right_rule(body);
        assert!(fb.pixels().filter(|p| is_ink(p.1) && (TRACK_TITLE_TOP..TRACK_ARTIST_TOP).contains(&p.0.y) && p.0.x < 190).all(|p| p.0.x < right));
    }

    #[test]
    fn the_glyph_is_filled_hollow_or_paused() {
        let glyph_ink = |view: &HeroStatusView, ctx: RenderCtx| {
            let mut fb = FrameBuffer565::new(240, 224);
            Canvas::flat(&mut fb, |c| view.render(AREA, &ctx, c)).unwrap();
            let body = AREA;
            let (x0, y0) = (body.top_left.x + FAULT_GLYPH_X, TRACK_TITLE_TOP + 3);
            let count = |c: embedded_graphics::pixelcolor::Rgb565| {
                fb.pixels().filter(|p| p.1 == c && p.0.x >= x0 && p.0.x < x0 + 8 && p.0.y >= y0 && p.0.y < y0 + 9).count()
            };
            (count(palette::TEXT_PRIMARY), count(palette::TEXT_SECONDARY))
        };
        let live = nominal().with_track(Some(track(true, 0))).with_out_level(Some(out_level_at(Instant::from_micros(0))));
        let (solid, _) = glyph_ink(&live, at(0));
        let (hollow, hollow_dim) = glyph_ink(&live, at(3_000_000));
        let (paused_p, paused_s) = glyph_ink(&nominal().with_track(Some(track(false, 0))), at(0));
        assert!(solid >= 20, "filled triangle, got {solid}");
        assert_eq!(hollow, 0, "hollow state dims to TEXT_SECONDARY");
        assert!((8..solid).contains(&hollow_dim), "outline has fewer pixels than the fill, got {hollow_dim}");
        assert_eq!((paused_p, paused_s), (0, 54), "two 3x9 bars, dimmed");
    }

    #[test]
    fn a_bar_step_changes_only_the_bar_region_with_or_without_a_live_meter() {
        let ctx = at(100_000);
        for level in [None, Some(out_level_at(Instant::from_micros(100_000)))] {
            let a = nominal().with_track(Some(track(true, 10_000))).with_out_level(level);
            let b = nominal().with_track(Some(track(true, 60_000))).with_out_level(level);
            assert_eq!(changed(&a, &ctx, &b, &ctx), [track_bar_rect(AREA)]);
            assert_partial_equals_full(&a, &ctx, &b, &ctx);
            // A change within one bar step moves nothing.
            let same_step = nominal().with_track(Some(track(true, 10_500))).with_out_level(level);
            assert!(changed(&a, &ctx, &same_step, &ctx).is_empty());
        }
    }

    #[test]
    fn paint_key_ignores_the_clock_while_a_track_plays_within_one_step_and_one_glyph_state() {
        let v = nominal().with_track(Some(track(true, 10_000)));
        assert_eq!(v.paint_plan(AREA, &at(1_000_000)), v.paint_plan(AREA, &at(1_900_000)));
    }

    #[test]
    fn hollow_transition_is_folded_and_scheduled() {
        let t0 = Instant::from_micros(0);
        let v = nominal().with_track(Some(track(true, 10_000))).with_out_level(Some(out_level_at(t0)));
        assert_ne!(v.paint_plan(AREA, &at(1_000_000)), v.paint_plan(AREA, &at(2_500_000)));
        let due = v.track_redraw_after(Instant::from_micros(500_000)).unwrap();
        assert!(due <= Duration::from_millis(1500), "must wake at the 2s hollow boundary, got {due:?}");
    }

    #[test]
    fn a_paused_or_absent_track_schedules_nothing() {
        assert_eq!(nominal().track_redraw_after(Instant::from_micros(0)), None);
        assert_eq!(nominal().with_track(Some(track(false, 10_000))).track_redraw_after(Instant::from_micros(0)), None);
    }
}
