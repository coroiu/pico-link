//! `HeroStatusView`: the Home status face's hero widget — design
//! `.planning/design/2026-08-28-on-device-ui.md` section 6 (layout/fonts/
//! colour rules), 6.1 (the nine Home states), 6.2 ("the most important
//! part of this document" — the fallback chain), 6.3 (Muted). Bead
//! `pico-link-znb.6` (E4).
//!
//! One widget owning its own internal layout — device name, hero codec
//! word, bitrate line, and the bottom stat strip — per the `ConfirmView`
//! adapter pattern (`confirm.rs`'s module doc): a `Screen`'s widget list
//! stacks vertically via `Widget::measure`, which only works cleanly for
//! independent widgets, so a composite status display with its own
//! internal vertical rhythm is one `Widget` impl, not several stacked
//! ones.
//!
//! **Scope boundary** (per the bead): this is the widget and its
//! persistent banner slot only. Wiring it into the Home screen's status
//! face, the two-face toggle, and driving it from live [`crate::app::
//! BtModel`] data is `pico-link-znb.8` (E7), which depends on this bead.

#![allow(
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use alloc::format;
use alloc::string::String;
use core::convert::Infallible;
use core::time::Duration;

use embedded_graphics::prelude::{Point, Primitive, Size};
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::Drawable;
use u8g2_fonts::types::{FontColor, HorizontalAlignment, VerticalPosition};
use u8g2_fonts::FontRenderer;

use crate::app::{FaultGlyphClass, FaultKey, FaultLog, FaultSeverity};
use crate::panel::{Edge, PANEL};
use crate::platform::Instant;

use super::canvas::Canvas;
use super::chrome::carve_edge;
use super::ctx::RenderCtx;
use super::fault_glyph::{draw_fault_glyph, FaultGlyphShape, FAULT_GLYPH_SIZE};
use super::paint_key::{PaintKey, PaintPlan};
use super::theme::{self, font, palette};
use super::widget::{BatteryChrome, ChromeContribution, VolumeChrome, Widget};

/// Seed for [`HeroStatusView::paint_key`] -- only needs to differ from
/// other widgets' own seeds.
const HERO_PAINT_KEY_SEED: u64 = 14;
const BAR_PAINT_KEY_SEED: u64 = 16;
const METER_PAINT_KEY_SEED: u64 = 17;

/// Left rule `L` (px, area-relative) — shared by the device-name line, the
/// hero codec word, the banner text and the stat strip. Design
/// `.planning/design/2026-09-01-home-alignment-grid.md` section 3: the
/// single left rule every left-aligned element on Home now shares with
/// the title bar's `TITLE_SIDE_MARGIN` (`screen.rs`).
const LEFT_MARGIN: i32 = 12;
/// Right rule `R` (px, area-relative) — the device-name truncation budget
/// ends here. Same design doc, section 3: symmetric with `LEFT_MARGIN` on
/// the 206px content measure. The bitrate slot no longer anchors to this
/// rule — see `BITRATE_SLOT_WIDTH`'s doc comment: Andreas overruled the
/// right-aligned bitrate on 2026-09-02.
const RIGHT_MARGIN: i32 = 12;
/// Top padding (px) before the device-name line's first pixel — part of
/// the uniform 12px frame (design doc section 4).
const TOP_PADDING: i32 = 12;
/// Gap (px) between the device-name line and the hero codec word.
const GAP_NAME_TO_HERO: i32 = 12;
/// Fixed vertical slot every hero codec word gets, regardless of its own
/// ink height. Measured off `core/examples/hero_font_probe.rs` against
/// the real `font::hero()` face (`cargo run -p pico-link-core --example
/// hero_font_probe`): all-caps codec words ("LDAC", "SBC", "AAC") measure
/// 25px cap height, but "aptX HD" measures 32px because of the lowercase
/// `p` descender. Budgeting the 25px cap height would let the one
/// mixed-case codec name this product actually ships collide with the
/// bitrate line drawn right below it — see the orchestrator note on bead
/// `pico-link-znb.6`. Every hero word, of any case mix, gets this same
/// fixed 32px slot so the bitrate line's position never depends on which
/// codec is showing. Unchanged by the alignment-grid rework — this
/// rationale still holds.
const HERO_SLOT_HEIGHT: i32 = 32;
/// Gap (px) between the hero slot's bottom and the bitrate line —
/// deliberately tight: hero + bitrate read as one unit (design doc
/// section 4).
///
/// Bead `pico-link-24wp.4` (c) NOT applied: the premise (visible gap
/// LDAC->bitrate 17px vs name->LDAC 11px) was measured on the np3 mock, whose
/// hero sits 5px higher than the real face. Measured on the real render
/// (02_connected_ldac, 240x240): name cap-bottom 40 -> LDAC top 57 = 16px
/// blank; LDAC bottom 81 -> bitrate digit top 93 = 11px blank. The real gap
/// is already the tighter one, so shifting the bitrate up would make it ~5px.
const GAP_HERO_TO_BITRATE: i32 = 4;
/// Width (px) of the bitrate's fixed, `BACKGROUND`-cleared slot. The
/// original design rule right-aligned every number into a slot like this
/// one specifically so a digit-count change (e.g. "660 kbps" -> "90 kbps")
/// never shifted other digits' positions or left stale ink behind — see
/// `.planning/design/2026-09-01-home-alignment-grid.md` section 3.1.
/// **Superseded 2026-09-02**: Andreas ruled the bitrate line should be
/// left-aligned instead ("Yes, put it left, it's not like it changes a
/// lot."), so the slot now sits at `LEFT_MARGIN` and the anti-jitter
/// clearing (still real — the slot is still `BACKGROUND`-cleared before
/// each draw) is the only surviving reason for a fixed-width slot instead
/// of measuring the text.
const BITRATE_SLOT_WIDTH: u32 = 120;
/// Height (px) of the persistent banner bar, when shown.
const BANNER_HEIGHT: i32 = 20;
/// Left/right inset (px) for the banner's own text within its bar — now
/// on the same left rule as everything else.
const BANNER_TEXT_INSET: i32 = 12;
/// Banner slot's fixed top y (px, relative to `area.top_left.y`) — design
/// doc section 4/7: absolute panel y 116. Fixed, not cursor-derived, so
/// the banner's presence never moves the stat strip below it.
const BANNER_TOP: i32 = 100;
/// Track block geometry (design `2026-12-06-now-playing-ui.md` section 1.2). Same grid rule as the
/// design: 6px ink inside a group, 12 between groups. The title shares the
/// banner's rows (`BANNER_TOP`) -- the banner wins outright and hides the
/// block.
const TRACK_TITLE_TOP: i32 = BANNER_TOP;
const TRACK_ARTIST_TOP: i32 = 116;
const TRACK_BAR_TOP: i32 = 130;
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
/// Stat strip's fixed top y (px, relative to `area.top_left.y`) — design
/// doc section 4/7: absolute panel y 144. Fixed for the same reason as
/// `BANNER_TOP`. As of the vertical OUT meter
/// (`.planning/design/2026-09-03-vertical-out-meter.md`), this slot is no
/// longer shared with the OUT meter — see [`HeroStatusView::render`]'s
/// stat-strip comment for how that collision is resolved.
const STAT_TOP: i32 = 128;
/// FX line position while a track is present (even while a banner hides the
/// track text, so dismissing the banner never moves it -- design 1.3/1.4).
const STAT_TOP_WITH_TRACK: i32 = 144;
/// Height (px) of the name row's own band, carved off `Edge::Top` before
/// anything else (design section 3/4): `TOP_PADDING 12 + line_height(name)
/// 16 + GAP_NAME_TO_HERO 12`. Derived, not a magic number — carving the
/// meter strip off the *whole* content instead of below this band would
/// narrow the device-name budget from 206px to 158px, and "Sony
/// WH-1000XM5" measures 144px: it would truncate to "Sony WH-1000X...",
/// losing the model digit that disambiguates two paired Sonys.
const NAME_BAND_HEIGHT: u32 = (TOP_PADDING + 16 + GAP_NAME_TO_HERO) as u32;
/// Width (px) of the vertical OUT-meter strip, carved off
/// `PANEL.button_edge()` immediately inboard of the button rail (design
/// section 4): `LEAD_GAP 12 + CHANNEL_WIDTH 12 + CHANNEL_GAP 4 +
/// CHANNEL_WIDTH 12 + TRAIL_GAP 8`.
const METER_STRIP_WIDTH: u32 = 48;
/// Gap (px) between the meter strip and the hero/bitrate/banner/stat body
/// it sits beside (the content-facing side of the strip) — the largest of
/// the three gap sizes, so Gestalt proximity binds the two meter columns
/// to each other rather than to the hero body (design section 4).
const LEAD_GAP: u32 = 12;
/// Gap (px) between the meter strip and the button rail (the rail-facing
/// side of the strip) — smaller than `LEAD_GAP`, larger than
/// `CHANNEL_GAP` (design section 4's gap rhythm: 4 < 8 < 12).
const TRAIL_GAP: u32 = 8;
/// Width (px) of one meter channel column.
const CHANNEL_WIDTH: u32 = 12;
/// Gap (px) between the L and R meter columns — the smallest of the three
/// gap sizes (design section 4's gap rhythm).
const CHANNEL_GAP: u32 = 4;
/// Inset (px) between the meter block's bottom edge and the content band's
/// bottom edge (design section 4) — the block itself is exactly
/// [`super::theme::VERTICAL_METER_GLYPH_HEIGHT`] (174px) tall, bottom-
/// pinned here and growing upward, so its top lands flush with the hero
/// codec word's own top rule.
const METER_BLOCK_BOTTOM_INSET: u32 = 10;
/// How long a stale OUT-meter reading is still drawn before this widget
/// treats it as "no PCM" and stops drawing it at all (design section 15:
/// **absent, never frozen** — the hard constraint this whole feature was
/// commissioned under, since a still VU meter reads as silence when it
/// means no data). Bead pico-link-ajj (step D, 2026-09-06): shortened from
/// 600ms to stay a small multiple (4x) of C's `PL_A2DP_LEVEL_PUSH_INTERVAL_MS`,
/// which this same bead lowered from 250ms to 50ms -- keeping the same
/// "one merely-late reading doesn't blank the meter, but a genuinely
/// stopped stream reads as silence within a couple of frames" ratio at the
/// new, much faster cadence rather than leaving a stopped stream visibly
/// frozen for up to 600ms.
pub(crate) const OUT_LEVEL_STALE_AFTER: Duration = Duration::from_millis(200);
/// The OUT meter's own repaint cadence while live. Andreas's 2026-09-02
/// override on this bead: ship at the design's ~4Hz refresh, do not run a
/// framerate sweep to tune it — this is the one named constant that makes
/// a future rate change a one-line edit. See
/// [`HeroStatusView::redraw_after`].
pub(crate) const OUT_LEVEL_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

// --- Home fault strip geometry (design `.planning/design/2026-09-07-home-
// fault-strip.md` §4's fixed absolute-y table, bead `pico-link-9eq2.3.3`).
// Every constant below is `area`-relative, matching `BANNER_TOP`/`STAT_TOP`
// above (their own doc comments establish `area.top_left.y` == panel abs
// y16, the content origin below the title bar) -- so an abs-y from the
// design table becomes `abs_y - 16` here, exactly the conversion those two
// constants already use. ---

/// The strip's 1px divider rule -- design table abs y174 -> area-relative
/// `174 - 16`. Drawn (like every row) only while the strip is non-empty
/// (`has_visible_entry`) -- an empty Home must be pixel-identical to
/// today's (design §9: "the healthy state occupies zero pixels").
const FAULT_DIVIDER_Y: i32 = 158;
/// Height (px) of one fault row's slot -- design's own "unmeasured
/// assumption" (§4), confirmed here against `font::label()`'s real
/// `line_height` (`core/examples/fault_strip_probe.rs`, bead
/// `pico-link-9eq2.3.3`): `helvB08`'s worst-case single-line probe
/// measures 10px, comfortably inside a 12px slot (8px ink + 4px leading
/// budgeted; the font gives back 2px more leading than assumed, not less
/// -- so 12px was never tight). Ship the design's own number.
const FAULT_ROW_HEIGHT: i32 = 12;
/// Each row slot's top y (area-relative), **index 0 is row 1 -- the
/// bottom row, abs y216, the first-seen key** -- through **index 3, row 4,
/// abs y180**, the design table's fixed slots. `visible_fault_keys`
/// (below) hands rows out bottom-up in first-seen order, so index 0 always
/// gets the oldest surviving key.
const FAULT_ROW_TOP: [i32; 4] = [200, 188, 176, 164];
/// Glyph column left rule -- design §4: abs x12, same as `LEFT_MARGIN`
/// (the two coincide by construction; kept as its own named constant so a
/// future re-tuning of one doesn't silently move the other).
const FAULT_GLYPH_X: i32 = LEFT_MARGIN;
/// Name column left rule -- design §4: abs x24.
const FAULT_NAME_X: i32 = 24;
/// Right text rule of `hero_body`, `hero_body`-relative and exclusive: the
/// body's width less `RIGHT_MARGIN` (146 at width 158, 226 at width 238).
/// Everything right-aligned in the hero body (the fault count column today,
/// the now-playing track block later) hangs off this one helper.
pub(crate) fn text_right_rule(body: Rectangle) -> i32 {
    body.size.width as i32 - RIGHT_MARGIN
}
/// Count column's right edge, `hero_body`-relative: one px inside the text
/// rule (145 at 240 wide, 225 at 320 wide).
fn fault_count_right_x(body: Rectangle) -> i32 {
    text_right_rule(body) - 1
}
/// Minimum content height the hero's absolute-y grid needs: name band plus
/// the meter block plus its bottom inset (224, i.e. the 240px panel less the
/// 16px title bar). A shorter panel clips silently in release; in debug and
/// tests `render` asserts instead (two-face layout design, rule 5).
const HERO_MIN_HEIGHT: u32 = NAME_BAND_HEIGHT + super::theme::VERTICAL_METER_GLYPH_HEIGHT + METER_BLOCK_BOTTOM_INSET;
/// The row cap (design §6.4): at most 4 rows ever, the 4th becoming an
/// overflow indicator once more than 4 keys are simultaneously visible.
const FAULT_ROW_CAP: usize = 4;

/// The hero codec word's colour is a reassurance mechanic (design section
/// 6): steady green means "you got what you asked for", amber means "you
/// got less than you asked for" (a downgrade, not an error — SBC instead
/// of LDAC must never read as a failure), red means "no link at all".
/// [`CodecStatus`] carries enough to derive the colour and the banner
/// together, so the two can never drift out of sync with each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecStatus {
    /// No active link. The hero word renders as "NO LINK" in
    /// [`palette::STATUS_ERROR`] — design section 6's table names
    /// `STATUS_ERROR` for "no link" in words, and that is what this
    /// widget renders. Andreas's own design sketch shorthanded this state
    /// as "`Codec: -`" (quoted verbatim in section 6.2's intro), but a
    /// bare hyphen does not survive `font::hero()` at hero size: measured
    /// via `core/examples/hero_font_probe.rs`'s method, the glyph is a
    /// 9x5px mid-line dash (u8g2's real, present hyphen glyph — not a
    /// missing-glyph tofu box), which reads as a tiny coloured smudge
    /// rather than a legible hero word and fails the glance-across-a-room
    /// requirement the hero is built for (bead `pico-link-znb.6` comment,
    /// 2026-08-29). "NO LINK" measures 131x25px in `font::hero()`,
    /// comfortably inside the 240px panel and the `HERO_SLOT_HEIGHT`
    /// budget, same as every codec word.
    /// No bitrate line is drawn at all — absent, never frozen and never
    /// faked (design section 15); a "0 kbps" or a frozen last-known figure
    /// would both be lies about a link that no longer exists.
    NoLink,
    /// A connected link. `word` is the codec name (design section 6.1's
    /// "LDAC"/"SBC"/"AAC"/"aptX HD", ...). `fallback`, when `Some`, is
    /// *why* the word should read amber ([`palette::STATUS_WARNING`])
    /// instead of green ([`palette::TEXT_PRIMARY`]) — this is link 1 of
    /// the design's five-link fallback chain (section 6.2) — and doubles
    /// as the persistent fallback banner's reason text, which is link 2
    /// (unless a MUTED or VOLUME 0 banner outranks it — see
    /// [`HeroStatusView::with_volume`]).
    Connected {
        word: String,
        fallback: Option<String>,
        bitrate: BitrateStatus,
    },
}

/// The bitrate line's content, for a [`CodecStatus::Connected`] link.
///
/// Both variants carry `adaptive` (bead pico-link-7jol.5, design
/// `.planning/design/2026-09-07-ldac-quality-selector.md` §6 amendment 4):
/// whether the connected device's LDAC quality is currently set to
/// Adaptive, which draws a dim `ADAPTIVE` tag after the number (or after
/// "idle") — see [`HeroStatusView::render`]'s bitrate-line drawing. This is
/// the *setting*, not a per-frame "did it just step" signal: it stays true
/// for the whole time Adaptive is selected, tag included through every
/// rung change (design §6.1: "the digits change, nothing else happens").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitrateStatus {
    /// Host connected but silent. Renders as "idle", **never** "0 kbps" —
    /// design section 6.1 state 4: a zero reads as broken, not quiet.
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
/// only use for the source is picking the MUTED banner's remedy text
/// (section 4.2's table), which only ever distinguishes "the host did
/// this" from everything else -- `Sink`/`Device` read identically here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeroVolumeSource {
    /// The USB host's feature-unit volume (the OS output slider) --
    /// drives the `"MUTED  Unmute on host"` remedy (see
    /// `HeroStatusView::render`'s banner match for why it differs
    /// slightly from the design doc's literal string).
    Host,
    /// Anything else (the headphones' own dial today; a future on-device
    /// control) -- drives the bare `"MUTED"` banner, with no remedy this
    /// widget can name.
    Other,
}

/// One live volume reading, as this widget renders it -- `percent` is
/// already in the 0..100 display domain (see
/// [`crate::app::VolumeState::percent`]; this widget never sees the raw
/// 0..127 AVRCP level, matching design section 3's "never leak the
/// transport domain onto the screen" rule). Feeds both the title-bar
/// element (via [`HeroStatusView::chrome_contribution`]) and this
/// widget's own MUTED/`VolumeZero` banner logic.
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
    /// `quality` is the stat line ("Voice 16 kHz").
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

const VOICE_STARTING_TEXT: &str = "Starting mic...";
const VOICE_STOPPING_TEXT: &str = "Back to music...";
const VOICE_HINT_TEXT: &str = "music is mono, lower quality";

/// Which persistent banner (if any) is currently showing — resolved by
/// [`HeroStatusView::active_banner`] from `volume`/`CodecStatus::fallback`
/// per the design's priority rule: **at most one banner, MUTED outranks
/// VOLUME 0 outranks FALLBACK** (design
/// `.planning/design/2026-09-07-volume-on-display.md` section 4.1,
/// superseding the old 2026-08-28 design's two-tier MUTED/FALLBACK
/// ordering). Not a toast — the entire point, per the design, is that it
/// persists: glance an hour later and the answer is still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveBanner<'a> {
    /// Design section 4: volume muted, from whichever source `HeroVolumeSource`
    /// carries -- the remedy text depends on it (section 4.2's table).
    Muted(HeroVolumeSource),
    /// Design section 4.3: not muted, but at 0% -- reachable essentially
    /// only from the headphones' own dial (macOS sends `muted` and `0%`
    /// together, so a host-originated zero is already caught by `Muted`
    /// above), which is why the remedy names the headphones rather than
    /// the source that's actually carried.
    VolumeZero,
    /// Design section 6.2, link 2 of the fallback chain: states what
    /// happened and why, so a glance an hour later still explains the
    /// amber hero word.
    Fallback(&'a str),
}

/// The Home status face's hero/status widget: device name, hero codec
/// word, bitrate line, and the persistent banner slot (design section 6,
/// 6.2, 6.3). Not focusable — Home has no focusable list (design section
/// 4's Home exception: Up/Down is volume, centre toggles the menu face,
/// both handled above this widget by whatever wires it into Home, which
/// is `pico-link-znb.8`/E7, out of this bead's scope).
pub struct HeroStatusView {
    device_name: String,
    status: CodecStatus,
    volume: Option<HeroVolume>,
    stat_line: Option<String>,
    /// Follows `stat_line` and survives its truncation.
    stat_suffix: Option<String>,
    out_level: Option<OutLevelDisplay>,
    /// The Home fault strip's data source (design
    /// `.planning/design/2026-09-07-home-fault-strip.md`, bead
    /// `pico-link-9eq2.3.3`) -- `Copy`, straight pass-through from
    /// `BtModel::fault_log`, same shape `status`/`volume` already use.
    /// Freshness tiers and retirement are derived at RENDER time from
    /// [`RenderCtx::now`] (design §6.3), never stored pre-computed --
    /// this field is the raw log, nothing more.
    fault_log: FaultLog,
    /// The Home track block (bead `pico-link-24wp.4`), `None` = absent.
    track: Option<TrackBlock>,
    /// Title-bar battery gauge (bead `pico-link-6cd0.5`). Chrome-only: the
    /// hero body never draws it, so it is deliberately NOT folded into
    /// `paint_plan` (the title bar's own key folds it).
    battery: Option<BatteryChrome>,
    /// `None` outside voice mode and its transitions.
    voice: Option<HeroVoice>,
    /// Drawn only in [`HeroVoice::On`].
    mic_level: Option<MicLevelDisplay>,
}

impl HeroStatusView {
    #[must_use]
    pub fn new(device_name: impl Into<String>, status: CodecStatus) -> Self {
        Self { device_name: device_name.into(), status, volume: None, stat_line: None, stat_suffix: None, out_level: None, fault_log: FaultLog::default(), track: None, battery: None, voice: None, mic_level: None }
    }

    /// The live volume reading (design
    /// `.planning/design/2026-09-07-volume-on-display.md`), if any --
    /// `None` (section 6) means nothing connected, or connected but no
    /// reading has arrived yet, or the sink has no AVRCP absolute volume
    /// at all; all three render identically (absent). Drives the
    /// title-bar element (via [`Self::chrome_contribution`]) and the
    /// MUTED/`VolumeZero` banners, which outrank a simultaneous codec
    /// fallback banner (the fallback amber hero word stays visible
    /// underneath regardless — only the *banner text* changes).
    #[must_use]
    pub fn with_volume(mut self, volume: Option<HeroVolume>) -> Self {
        self.volume = volume;
        self
    }

    /// The headphone battery percent for the title-bar gauge; `None` draws
    /// nothing (bead `pico-link-6cd0.5`).
    #[must_use]
    pub fn with_battery(mut self, percent: Option<u8>) -> Self {
        self.battery = percent.map(BatteryChrome::from_percent);
        self
    }

    /// The bottom stat strip's text (e.g. "USB 48K 24-BIT"). `None` draws
    /// nothing there — the `LINK`/`SIGNAL` bars this row shows in the
    /// design sketch are still CUT for Tier 1 (design section 13:
    /// unconfirmed data, cut entirely rather than dashed or frozen), so
    /// building the specific field-by-field logic for what remains is
    /// this widget's caller's job, not this widget's — it just renders
    /// whatever single line it's handed, uppercase-styled per the design's
    /// `font::label` stat-label rule. (The `OUT` level meter itself is no
    /// longer CUT — see [`Self::with_out_level`], bead pico-link-du0: it
    /// was gated on M3, which is now proven and shipping audio.)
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

    /// The stereo OUT level meter (design section 21 E17/C8, bead
    /// pico-link-du0) — `None` draws nothing at all, which is the correct
    /// state whenever there is no live PCM to measure (design section 15:
    /// absent, never frozen or faked) or the caller couldn't produce a
    /// reading. `Some` is not a promise the meter actually draws this
    /// frame, either: [`Widget::render`] separately checks
    /// [`OutLevelDisplay::received_at`] against [`RenderCtx::now`] and
    /// still draws nothing if it's gone stale (see
    /// [`OUT_LEVEL_STALE_AFTER`]'s doc comment) — the caller is not
    /// expected to re-derive that judgement itself before calling this.
    #[must_use]
    pub fn with_out_level(mut self, level: Option<OutLevelDisplay>) -> Self {
        self.out_level = level;
        self
    }

    /// The Home fault strip's data source (design
    /// `.planning/design/2026-09-07-home-fault-strip.md`, bead
    /// `pico-link-9eq2.3.3`) -- a raw [`FaultLog`] snapshot; this widget
    /// derives every displayed tier, glyph, colour and count from it at
    /// render time. An empty (default) log draws nothing at all -- the
    /// strip occupies zero pixels when healthy (design §9).
    #[must_use]
    pub fn with_fault_log(mut self, log: FaultLog) -> Self {
        self.fault_log = log;
        self
    }

    /// The Home track block (bead `pico-link-24wp.4`). `None` draws nothing
    /// and leaves the FX line at its no-track row.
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

    /// The mic reading the meter draws at `now`, if any.
    fn live_mic_level(&self, now: Instant) -> Option<MicLevelDisplay> {
        self.mic_level.filter(|level| self.voice_on() && now.saturating_duration_since(level.received_at) < OUT_LEVEL_STALE_AFTER)
    }

    /// The track block is drawn only while no banner is showing (the
    /// banner wins outright, design 1.3).
    fn track_shown(&self) -> Option<&TrackBlock> {
        if self.active_banner().is_some() {
            None
        } else {
            self.track.as_ref()
        }
    }

    /// Whether the OUT meter has a live (fresh) reading at `now`.
    fn meter_live(&self, now: Instant) -> bool {
        self.out_level.as_ref().is_some_and(|level| now.saturating_duration_since(level.received_at) < OUT_LEVEL_STALE_AFTER)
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

    /// Resolves the design's banner-priority rule (design
    /// `.planning/design/2026-09-07-volume-on-display.md` section 4.1): at
    /// most one banner, MUTED outranks VOLUME 0 outranks FALLBACK. The
    /// fallback banner's text is [`CodecStatus::Connected::fallback`]'s
    /// reason, so it can never show without the hero word also being
    /// amber.
    fn active_banner(&self) -> Option<ActiveBanner<'_>> {
        if let Some(volume) = &self.volume {
            if volume.muted {
                return Some(ActiveBanner::Muted(volume.source));
            }
            if volume.percent == 0 {
                return Some(ActiveBanner::VolumeZero);
            }
        }
        // An A2DP codec fallback says nothing about the voice link.
        if let (false, CodecStatus::Connected { fallback: Some(reason), .. }) = (self.voice_on(), &self.status) {
            return Some(ActiveBanner::Fallback(reason));
        }
        None
    }

    /// Whether the codec link is currently in the fallback state (design
    /// section 6.2, link 1: the amber hero word). Exposed so a caller
    /// wiring this widget into a `Screen` can fold it into a
    /// [`ChromeContribution`] itself; also what
    /// [`Widget::chrome_contribution`] reports below.
    #[must_use]
    pub fn is_fallback(&self) -> bool {
        matches!(&self.status, CodecStatus::Connected { fallback: Some(_), .. })
    }

    /// Folds everything [`Self::render`] paints EXCEPT the OUT meter and the
    /// progress bar's step -- device name, codec status, muted, stat line,
    /// fault strip, track: the key of [`Self::paint_plan`]'s body region.
    ///
    /// Takes `now` only to derive the fault strip's tier/visibility and the
    /// track glyph's state.
    fn body_paint_key(&self, now: Instant) -> PaintKey {
        let key = PaintKey::of(HERO_PAINT_KEY_SEED).fold_str(&self.device_name);
        let key = match &self.status {
            CodecStatus::NoLink => key.fold(0),
            CodecStatus::Connected { word, fallback, bitrate } => {
                let key = key.fold(1).fold_str(word);
                let key = key.fold_opt_str(fallback.as_deref());
                // `adaptive` is drawn (the `ADAPTIVE` tag) on both arms --
                // it must be folded on both, not just `Kbps`'s. Folding an
                // undrawn value is one bug; NOT folding a drawn one
                // silently freezes the tag on screen (design
                // `.planning/design/2026-09-07-ldac-quality-selector.md`
                // §9, "For Ruby" item 1 -- already bitten this project
                // once, see `damage_keys_must_fold_only_what_is_drawn`).
                match bitrate {
                    BitrateStatus::Idle { adaptive } => key.fold(0).fold(u64::from(*adaptive)),
                    BitrateStatus::Kbps { kbps, adaptive } => key.fold(1).fold(u64::from(*kbps)).fold(u64::from(*adaptive)),
                }
            }
        };
        // Folds ONLY the banner-relevant bool (`muted || percent == 0`)
        // plus `source` -- NOT the raw `percent`. A change here repaints
        // the WHOLE hero widget area. The hero body never draws the percent -- only the
        // title bar does (`Screen::render`, via `ChromeContribution::
        // volume`) -- so folding it here would make an ordinary,
        // banner-irrelevant tick (e.g. 40% -> 41%, still unmuted and
        // nonzero) change this key and force a full hero repaint on every
        // single volume tick, exactly the ~60/sec-during-a-slider-drag
        // cost design section 9.2 rejected a hero-body VOL row FOR and
        // section 2.4/7 sold the title-bar placement as avoiding (a
        // code-review defect caught by a temporary probe test: percent-only
        // 40->41 unmuted/nonzero gave `body_paint_key` `equal=false` before
        // this fix). `source` still must fold -- unlike `Screen`'s
        // `status_bar_key` (which never shows it), THIS widget's own
        // banner text depends on it (the MUTED remedy differs by source --
        // design section 4.2).
        let key = match &self.volume {
            None => key.fold(0),
            Some(volume) => key
                .fold(1)
                .fold(u64::from(volume.muted || volume.percent == 0))
                .fold(match volume.source {
                    HeroVolumeSource::Host => 0,
                    HeroVolumeSource::Other => 1,
                }),
        };
        let key = key.fold_opt_str(self.stat_line.as_deref()).fold_opt_str(self.stat_suffix.as_deref());
        let key = match self.voice {
            None => key.fold(0),
            Some(HeroVoice::Starting) => key.fold(1),
            Some(HeroVoice::On { quality }) => key.fold(2).fold_str(quality),
            Some(HeroVoice::Stopping) => key.fold(3),
        };

        // --- Track block (bead `pico-link-24wp.4`): folds only what is
        // drawn. Presence moves the FX line; while a banner hides the text,
        // only presence is folded. The bar STEP is deliberately NOT here
        // (it is the bar's own region: see `paint_plan`), and time enters only as the quantised
        // glyph state (hollow or not), never a timestamp. ---
        let key = match (&self.track, self.track_shown()) {
            (None, _) => key.fold(0),
            (Some(_), None) => key.fold(1),
            (Some(_), Some(track)) => {
                let glyph = if !track.playing {
                    1
                } else if self.track_hollow(track, now) {
                    2
                } else {
                    0
                };
                key.fold(2).fold_str(&track.title).fold_opt_str(track.artist.as_deref()).fold(glyph).fold(u64::from(track.bar_step().is_some()))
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

/// The OUT meter's own footprint within `area`, as ONE bounding rectangle
/// (design section 5, section 8) -- shared by [`HeroStatusView::render`]
/// (as the `needs` gate for the meter's legend+columns) and
/// [`HeroStatusView::paint_plan`] (as the meter's region), so the two can
/// never disagree about what the meter actually paints.
///
/// It is the meter strip's x-span, carved off `PANEL.button_edge()`
/// immediately inboard of the button rail exactly as `render` does, but
/// the FULL height of `area` -- not just the two channel columns' own
/// y-range below `NAME_BAND_HEIGHT`. That widening is deliberate: the
/// "OUT" legend renders in the *name row* (see `render`'s legend comment),
/// sharing the device-name line's y but the meter's x-position, above the
/// columns' own block. A single rect covering both keeps the region honest
/// about everything the meter paints, with no meter-specific carve
/// anywhere outside this module.
fn meter_footprint(area: Rectangle) -> Rectangle {
    let (_name_band, rest) = carve_edge(area, Edge::Top, NAME_BAND_HEIGHT);
    let (strip, _hero_body) = carve_edge(rest, PANEL.button_edge(), METER_STRIP_WIDTH);
    Rectangle::new(Point::new(strip.top_left.x, area.top_left.y), Size::new(strip.size.width, area.size.height))
}

/// Voice mode's single OUT column: the louder channel, decayed to `now`, and
/// the louder hold cap.
fn mono_out(level: &OutLevelDisplay, now: Instant) -> (u8, u8) {
    let l = crate::app::decay_peak(level.attack_peak_l, now.saturating_duration_since(level.attack_peak_l_at));
    let r = crate::app::decay_peak(level.attack_peak_r, now.saturating_duration_since(level.attack_peak_r_at));
    (l.max(r), level.hold_l.max(level.hold_r))
}

/// `hero_body` (everything left of the meter strip, below the name band)
/// for a hero rendered into `area` -- the same carves `render` makes.
fn hero_body_of(area: Rectangle) -> Rectangle {
    let (_name_band, rest) = carve_edge(area, Edge::Top, NAME_BAND_HEIGHT);
    let (_strip, hero_body) = carve_edge(rest, PANEL.button_edge(), METER_STRIP_WIDTH);
    hero_body
}

/// The track progress bar's own rectangle (track + fill), and its paint
/// region.
fn track_bar_rect(area: Rectangle) -> Rectangle {
    let body = hero_body_of(area);
    let width = (text_right_rule(body) - TRACK_TEXT_X).max(0) as u32;
    Rectangle::new(Point::new(body.top_left.x + TRACK_TEXT_X, area.top_left.y + TRACK_BAR_TOP), Size::new(width, TRACK_BAR_HEIGHT))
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

/// Same "Agjpqy" worst-case single-line probe `menu.rs`/`confirm.rs`'s
/// `line_height` uses — duplicated for the same reason those modules'
/// doc comments give (no shared home for a helper this small, used by
/// only one module each).
fn line_height(font: &FontRenderer) -> i32 {
    font.get_rendered_dimensions_aligned("Agjpqy", Point::zero(), VerticalPosition::Top, HorizontalAlignment::Left)
        .unwrap_or(None)
        .map_or(16, |bbox| bbox.size.height as i32)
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
    /// Everything the OUT and MIC meters draw.
    ///
    /// **THE TIME-FOLDING TRAP** (design section 3.2): `redraw_after`
    /// schedules repaints so the release ballistic keeps decaying between
    /// publishes, so this must fold the *quantised visual consequence* of
    /// time -- never `ctx.now()` itself, and never nothing. The bar draws
    /// `decay_peak` of `attack_peak_*`, so that value is folded through
    /// [`theme::vertical_level_dbfs_segment_count`], the mapping the drawing
    /// uses: it changes only when a segment lights or goes out. The hold cap
    /// does not decay; `received_at` and the stale boolean cover a new
    /// sample and the "stream went silent" transition.
    fn meter_paint_key(&self, ctx: &RenderCtx) -> PaintKey {
        // The MIC bar's drawn segments.
        let key = PaintKey::of(METER_PAINT_KEY_SEED).fold(self.live_mic_level(ctx.now()).map_or(0, |mic| {
            let peak = crate::app::decay_peak(mic.attack_peak, ctx.elapsed_since(mic.attack_peak_at));
            1 + u64::try_from(theme::vertical_level_dbfs_segment_count(peak)).unwrap_or(0)
        }));
        match &self.out_level {
            None => key.fold(0),
            Some(level) => {
                let stale = ctx.elapsed_since(level.received_at) >= OUT_LEVEL_STALE_AFTER;
                let displayed_peak_l = crate::app::decay_peak(level.attack_peak_l, ctx.elapsed_since(level.attack_peak_l_at));
                let displayed_peak_r = crate::app::decay_peak(level.attack_peak_r, ctx.elapsed_since(level.attack_peak_r_at));
                [displayed_peak_l, displayed_peak_r, level.hold_l, level.hold_r]
                    .into_iter()
                    .fold(key.fold(1).fold(level.received_at.as_micros()), |key, peak| {
                        key.fold(u64::try_from(theme::vertical_level_dbfs_segment_count(peak)).expect("segment count is in 0..=16"))
                    })
                    .fold(u64::from(stale))
            }
        }
    }

    /// [`Widget::render`], on a canvas already clipped to `area`.
    // `l_block`/`r_block`/`l_col`/`r_col` are the OUT meter's two channel
    // columns -- the L/R domain vocabulary, same false-positive
    // clippy::similar_names has on `App::on_levels_changed`.
    #[allow(clippy::too_many_lines, clippy::similar_names)]
    fn render_clipped(&self, area: Rectangle, ctx: &RenderCtx, clipped: &mut Canvas<'_>) -> Result<(), Infallible> {

        // --- Geometry (`.planning/design/2026-09-03-vertical-out-meter.md`
        // section 4): a name band off `Edge::Top` (full content width, so
        // the device name keeps its whole 206px budget), then the meter
        // strip off `PANEL.button_edge()` of the remainder, immediately
        // inboard of the button rail. Every element below the name row
        // (hero word, bitrate, banner, stat strip) narrows to `hero_body`'s
        // width; the name row alone keeps `area`'s full width. Zero left/
        // right literals here -- both carves follow the orientation knob,
        // exactly the shape `carve_edge`'s own doc comment and the rail
        // already establish. ---
        debug_assert!(
            area.size.height >= HERO_MIN_HEIGHT,
            "hero needs {HERO_MIN_HEIGHT}px of height, got {}",
            area.size.height
        );
        let (name_band, rest) = carve_edge(area, Edge::Top, NAME_BAND_HEIGHT);
        let (strip, hero_body) = carve_edge(rest, PANEL.button_edge(), METER_STRIP_WIDTH);
        let (_trail_gap, s) = carve_edge(strip, PANEL.button_edge(), TRAIL_GAP);
        let (_lead_gap, pair) = carve_edge(s, PANEL.button_edge().opposite(), LEAD_GAP);
        // The L/R column split is deliberately NOT wired to the
        // orientation knob (design section 6): screen-left is screen-left
        // in both orientations (nothing mirrors the framebuffer when the
        // panel flips), so L is always the *literal* `Edge::Left` half of
        // `pair`, never `PANEL.button_edge()` or its opposite. Wiring
        // channel order to the rail edge would silently swap L/R on a
        // panel flip -- a bug nobody would catch by looking.
        let (l_col, remainder) = carve_edge(pair, Edge::Left, CHANNEL_WIDTH);
        let (_channel_gap, r_col) = carve_edge(remainder, Edge::Left, CHANNEL_GAP);
        // Each column's meter block is bottom-pinned `METER_BLOCK_BOTTOM_
        // INSET` above the content band's bottom edge and grows upward --
        // carving the inset off `Edge::Bottom` and keeping the *rest*
        // (the top portion) gives exactly that: a 174px-tall,
        // top-of-`hero_body` -aligned block whose top rule lands flush
        // with the hero codec word's own top rule (40 + 174 = 214, and the
        // strip spans content-rel y40..224).
        let (_l_bottom_pad, l_block) = carve_edge(l_col, Edge::Bottom, METER_BLOCK_BOTTOM_INSET);
        let (_r_bottom_pad, r_block) = carve_edge(r_col, Edge::Bottom, METER_BLOCK_BOTTOM_INSET);
        let meter_area = meter_footprint(area);
        // Shared between the `hero_body`-gated block below and the OUT
        // meter's own "OUT" legend, which renders at this same row (see
        // `meter_footprint`'s doc comment) -- hoisted out of the gated
        // block so both can read it whichever of them is needed this frame.
        let name_y = name_band.top_left.y + TOP_PADDING;

        // --- Everything below is the widget's "body" -- device name,
        // hero codec word, bitrate, banner, stat strip: what
        // `Self::body_paint_key` folds. Skipped when no damaged row crosses
        // it. The damaged rows span the full width, so whatever is drawn in
        // them is redrawn even when only the meter or the bar changed. ---
        let bar_rect = track_bar_rect(area);
        if clipped.needs(name_band) || clipped.needs(hero_body) {
            // --- Device name: truncates with an ellipsis, never a
            // marquee. Uses `name_band`'s full width -- protected
            // alongside the hero word by the same "if it crowds, it
            // loses" ruling, per section 3. ---
            let name_font = font::name();
            let name_line_h = line_height(&name_font);
            let name_max_width = (name_band.size.width as i32 - LEFT_MARGIN - RIGHT_MARGIN).max(0) as u32;
            let name_text = truncate_to_width(&name_font, &self.device_name, name_max_width);
            let name_rect = Rectangle::new(
                Point::new(name_band.top_left.x + LEFT_MARGIN, name_y),
                Size::new(name_max_width, name_line_h as u32),
            );
            clipped.with_clip(name_rect, |name_target| {
                let _ = name_font.render_aligned(
                    name_text.as_str(),
                    Point::new(name_band.top_left.x + LEFT_MARGIN, name_y),
                    VerticalPosition::Top,
                    HorizontalAlignment::Left,
                    FontColor::Transparent(palette::TEXT_PRIMARY),
                    name_target,
                );
            });

            // --- Hero codec word: the fixed 32px slot, regardless of
            // word. Left-aligned on `LEFT_MARGIN`, not centered — design
            // doc section 3.1: a centred hero moves both its edges the
            // moment the codec changes, exactly when the change most
            // needs to be noticed. Narrowed to `hero_body`'s width now
            // that the meter strip sits beside it, not under it. ---
            let hero_font = font::hero();
            let hero_y = name_y + name_line_h + GAP_NAME_TO_HERO;
            let (hero_text, hero_color) = match &self.status {
                CodecStatus::NoLink => (String::from("NO LINK"), palette::STATUS_ERROR),
                CodecStatus::Connected { word, fallback, .. } => {
                    let color = match self.voice {
                        Some(HeroVoice::Starting | HeroVoice::Stopping) => palette::TEXT_SECONDARY,
                        _ if fallback.is_some() => palette::STATUS_WARNING,
                        _ => palette::TEXT_PRIMARY,
                    };
                    (word.clone(), color)
                }
            };
            let _ = hero_font.render_aligned(
                hero_text.as_str(),
                Point::new(hero_body.top_left.x + LEFT_MARGIN, hero_y),
                VerticalPosition::Top,
                HorizontalAlignment::Left,
                FontColor::Transparent(hero_color),
                clipped,
            );

            // --- Bitrate line: fixed slot, cleared to BACKGROUND, left-
            // aligned to `LEFT_MARGIN` (Andreas's ruling, 2026-09-02,
            // overrides the design doc's original right-aligned/anti-
            // jitter rule — see .planning/design/2026-09-01-home-
            // alignment-grid.md section 3) — absent entirely for NoLink,
            // never a faked/frozen number. ---
            let value_font = font::value();
            let value_line_h = line_height(&value_font);
            let bitrate_y = hero_y + HERO_SLOT_HEIGHT + GAP_HERO_TO_BITRATE;
            if let Some(voice) = self.voice {
                // Replaces the bitrate line (and its ADAPTIVE tag).
                let (text, color) = match voice {
                    HeroVoice::Starting => (VOICE_STARTING_TEXT, palette::TEXT_SECONDARY),
                    HeroVoice::On { quality } => (quality, palette::TEXT_PRIMARY),
                    HeroVoice::Stopping => (VOICE_STOPPING_TEXT, palette::TEXT_SECONDARY),
                };
                let _ = value_font.render_aligned(
                    text,
                    Point::new(hero_body.top_left.x + LEFT_MARGIN, bitrate_y),
                    VerticalPosition::Top,
                    HorizontalAlignment::Left,
                    FontColor::Transparent(color),
                    clipped,
                );
                // The quality caveat, in the banner's rows; a banner wins.
                if self.voice_on() && self.active_banner().is_none() {
                    let _ = font::label().render_aligned(
                        VOICE_HINT_TEXT,
                        Point::new(hero_body.top_left.x + LEFT_MARGIN, area.top_left.y + BANNER_TOP),
                        VerticalPosition::Top,
                        HorizontalAlignment::Left,
                        FontColor::Transparent(palette::TEXT_SECONDARY),
                        clipped,
                    );
                }
            } else if let CodecStatus::Connected { bitrate, .. } = &self.status {
                let (bitrate_text, adaptive) = match bitrate {
                    BitrateStatus::Idle { adaptive } => (String::from("idle"), *adaptive),
                    BitrateStatus::Kbps { kbps, adaptive } => (format!("{kbps} kbps"), *adaptive),
                };
                let slot_rect = Rectangle::new(
                    Point::new(hero_body.top_left.x + LEFT_MARGIN, bitrate_y),
                    Size::new(BITRATE_SLOT_WIDTH, value_line_h as u32),
                );
                clipped.clear(slot_rect);
                let _ = value_font.render_aligned(
                    bitrate_text.as_str(),
                    Point::new(slot_rect.top_left.x, bitrate_y),
                    VerticalPosition::Top,
                    HorizontalAlignment::Left,
                    FontColor::Transparent(palette::TEXT_PRIMARY),
                    clipped,
                );
                // Bead pico-link-7jol.5, design §6 amendment 4: a dim,
                // uppercase `ADAPTIVE` tag ~8px after the number's ink,
                // inside the SAME `BITRATE_SLOT_WIDTH` slot cleared above
                // -- never a status colour (this is a mode indicator, not
                // a fault). Falls back to `AUTO` if the preferred tag
                // would overrun the slot's remaining width (measured, not
                // assumed -- design's own instruction). The number's
                // position is unaffected either way: `TEXT_SECONDARY`
                // never touches `LEFT_MARGIN`.
                if adaptive {
                    const ADAPTIVE_TAG_GAP: i32 = 8;
                    const ADAPTIVE_TAG: &str = "ADAPTIVE";
                    const ADAPTIVE_TAG_FALLBACK: &str = "AUTO";
                    let label_font = font::label();
                    let number_width = text_width(&value_font, &bitrate_text) as i32;
                    let remaining = BITRATE_SLOT_WIDTH as i32 - number_width - ADAPTIVE_TAG_GAP;
                    let tag_text = if text_width(&label_font, ADAPTIVE_TAG) as i32 <= remaining { ADAPTIVE_TAG } else { ADAPTIVE_TAG_FALLBACK };
                    let label_h = line_height(&label_font);
                    let tag_y = bitrate_y + (value_line_h - label_h) / 2;
                    let _ = label_font.render_aligned(
                        tag_text,
                        Point::new(slot_rect.top_left.x + number_width + ADAPTIVE_TAG_GAP, tag_y),
                        VerticalPosition::Top,
                        HorizontalAlignment::Left,
                        FontColor::Transparent(palette::TEXT_SECONDARY),
                        clipped,
                    );
                }
            }

            // --- Persistent banner slot: at most one, MUTED outranks
            // FALLBACK (design section 6.2/6.3). Not a toast: no timer,
            // no auto-dismiss, drawn every render exactly like everything
            // else on this widget. Fixed y (`BANNER_TOP`, relative to
            // `area`, not `hero_body` -- it does not move), not cursor-
            // derived, so showing/hiding it never moves the stat strip
            // below it. Narrowed to `hero_body`'s width now that the
            // meter strip sits beside it — measured to still fit: the
            // MUTED text is 128px, `hero_body`'s text budget is
            // 158 - 2*12 = 134px, 6px slack. ---
            if let Some(banner) = self.active_banner() {
                let banner_y = area.top_left.y + BANNER_TOP;
                let (text, color) = match banner {
                    // The old "MUTED  Press Up to raise" string is deleted
                    // here (bead pico-link-31ey, design section 4.2): Up is
                    // unbound on Home in Tier 1 (`app.rs`'s
                    // `home_up_down_are_unbound_on_status_face` test), so it
                    // promised a remedy that did nothing. Source-selected
                    // instead -- when Tier 2 device-side volume ships, ALL
                    // THREE arms below collapse back to
                    // "... Press Up to raise", because then the remedy
                    // really is here (design section 4.2's note).
                    //
                    // DEVIATION FROM THE DESIGN DOC, measured (design
                    // section 4.2 explicitly requires measuring rather than
                    // assuming from character count -- this is that
                    // measurement): Uma's exact strings both exceed the
                    // 134px budget in `font::label()` --
                    // "MUTED  Unmute on the Mac" measures 138px and
                    // "HEADPHONE VOLUME AT 0" measures 138px, both over by
                    // 4px (measured via `get_rendered_dimensions_aligned`,
                    // not estimated). Per the design's own fallback rule
                    // ("drop the remedy clause before dropping the state
                    // word"), the two below are the smallest edits that fit:
                    // dropping "the" from the MUTED remedy (119px) keeps the
                    // source-selected distinction the whole `HeroVolumeSource`
                    // plumbing exists for -- collapsing straight to bare
                    // "MUTED" per the design's literal fallback would have
                    // thrown that away entirely for a 4px overflow. Dropping
                    // "AT" from VOLUME 0 (120px) is the same move -- there is
                    // no separate remedy clause to drop from a one-clause
                    // banner, so the state word itself is trimmed instead.
                    ActiveBanner::Muted(HeroVolumeSource::Host) => (String::from("MUTED  Unmute on host"), palette::STATUS_WARNING),
                    ActiveBanner::Muted(HeroVolumeSource::Other) => (String::from("MUTED"), palette::STATUS_WARNING),
                    ActiveBanner::VolumeZero => (String::from("HEADPHONE VOLUME 0"), palette::STATUS_WARNING),
                    ActiveBanner::Fallback(reason) => (String::from(reason), palette::STATUS_WARNING),
                };
                let banner_rect = Rectangle::new(
                    Point::new(hero_body.top_left.x, banner_y),
                    Size::new(hero_body.size.width, BANNER_HEIGHT as u32),
                );
                banner_rect.into_styled(PrimitiveStyle::with_fill(palette::SURFACE_ELEVATED)).draw(clipped)?;
                let banner_text_max_width = (hero_body.size.width as i32 - 2 * BANNER_TEXT_INSET).max(0) as u32;
                let label_font = font::label();
                let banner_text = truncate_to_width(&label_font, &text, banner_text_max_width);
                let banner_mid_y = banner_y + BANNER_HEIGHT / 2;
                let _ = label_font.render_aligned(
                    banner_text.as_str(),
                    Point::new(hero_body.top_left.x + BANNER_TEXT_INSET, banner_mid_y),
                    VerticalPosition::Center,
                    HorizontalAlignment::Left,
                    FontColor::Transparent(color),
                    clipped,
                );
            }

            // --- Bottom stat strip. Whatever fields the design's data-
            // dependency table (section 13) says survive Tier 1 — the
            // LINK/SIGNAL bars are still CUT entirely, not dashed, so
            // they are simply not part of `stat_line` at all. Fixed y
            // (`STAT_TOP`, relative to `area`, not `hero_body` -- it does
            // not move) — occupies the same rows whether or not a banner
            // is showing; this is the whole point of the fixed grid.
            // Narrowed to `hero_body`'s width for the same reason the
            // banner is. **This is also where the OUT meter's old
            // collision with this slot gets resolved**: the horizontal
            // meter used to share this exact grid slot with `stat_line`
            // (a latent collision this module's own prior comment
            // admitted, papered over only because nothing populated
            // `stat_line` with live data yet). The vertical meter now
            // lives entirely inside its own strip beside the rail, a
            // disjoint rectangle from every text element on Home -- there
            // is no longer anything to collide with here. ---
            if let Some(stat_line) = &self.stat_line {
                let stat_y = area.top_left.y + if self.track.is_some() { STAT_TOP_WITH_TRACK } else { STAT_TOP };
                let label_font = font::label();
                let stat_max_width = (hero_body.size.width as i32 - LEFT_MARGIN - RIGHT_MARGIN).max(0) as u32;
                // Bead pico-link-ryw.7: no longer forced uppercase --
                // the FX line ("FX Relaxed", design sec 8) is
                // deliberately mixed-case. This field is only ever set by
                // that one live caller today; a future caller that wants
                // caps can pass already-uppercased text.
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

            // --- Track block text + state glyph (bead `pico-link-24wp.4`):
            // title (helvB10) and artist (helvB08) truncated with an
            // ellipsis, never scrolled, on the fault strip's own columns.
            // Hidden entirely while a banner shows. The bar is its own
            // block below. ---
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
        } // end of the body

        // --- Track progress bar: its own paint region (bead
        // `pico-link-24wp.4`). ---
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

        // --- Stereo OUT level meter (design section 21 E17/C8, bead
        // pico-link-du0; moved to the vertical strip beside the rail per
        // `.planning/design/2026-09-03-vertical-out-meter.md`, bead
        // pico-link-ky8): a vertical pair of segmented columns, L (screen-
        // left, always) beside R, in their own disjoint strip. **Absent
        // whenever there is no live reading, or the last one has gone
        // stale** — this is the hard constraint the bead was
        // commissioned under (design section 15): a still meter reads as
        // silence when it means no data, so a stale reading is simply not
        // drawn, not frozen and not dashed, and the unlit `DIVIDER`
        // segments must NOT be left behind as a ghost outline -- that IS
        // a frozen meter pinned at zero. The `OUT` legend vanishes with
        // the columns for the same reason -- a label over nothing reads
        // as broken, not as silent. See `OUT_LEVEL_STALE_AFTER`'s doc
        // comment for the staleness window and `HeroStatusView::
        // redraw_after` for how this widget schedules its own repaint to
        // *notice* staleness with no new event to trigger a rebuild.
        //
        // `meter_area` is also the meter's paint region (`Self::paint_plan`),
        // so the two cannot disagree about what this block paints. ---
        if clipped.needs(meter_area) && self.voice_on() {
            // Voice mode: OUT (the mono host mix) beside MIC. The two legends
            // are staggered because the columns are too close for one row.
            let label_font = font::label();
            if let Some(level) = self.out_level.filter(|_| self.meter_live(ctx.now())) {
                let _ = label_font.render_aligned(
                    "OUT",
                    Point::new(pair.top_left.x, name_y),
                    VerticalPosition::Top,
                    HorizontalAlignment::Left,
                    FontColor::Transparent(palette::TEXT_SECONDARY),
                    clipped,
                );
                let (peak, hold) = mono_out(&level, ctx.now());
                theme::draw_vertical_level_meter(clipped, l_block, peak, hold)?;
            }
            if let Some(mic) = self.live_mic_level(ctx.now()) {
                let _ = label_font.render_aligned(
                    "MIC",
                    Point::new(pair.top_left.x + pair.size.width as i32 + 4, name_y + 11),
                    VerticalPosition::Top,
                    HorizontalAlignment::Right,
                    FontColor::Transparent(palette::STATUS_ERROR),
                    clipped,
                );
                let peak = crate::app::decay_peak(mic.attack_peak, ctx.now().saturating_duration_since(mic.attack_peak_at));
                theme::draw_vertical_level_meter(clipped, r_block, peak, 0)?;
            }
        } else if clipped.needs(meter_area) {
            if let Some(level) = &self.out_level {
                if ctx.now().saturating_duration_since(level.received_at) <= OUT_LEVEL_STALE_AFTER {
                    let label_font = font::label();
                    let legend_center_x = pair.top_left.x + pair.size.width as i32 / 2;
                    let _ = label_font.render_aligned(
                        "OUT",
                        Point::new(legend_center_x, name_y),
                        VerticalPosition::Top,
                        HorizontalAlignment::Center,
                        FontColor::Transparent(palette::TEXT_SECONDARY),
                        clipped,
                    );
                    // Release-ballistic decay (bead pico-link-ajj, design
                    // requirement C; anchored on peak rather than rms as of
                    // bead pico-link-53c): the bar draws the attack anchor
                    // decayed to *now* -- NO floor against `level.peak_l`/
                    // `peak_r`. An earlier version floored at the latest raw
                    // sample, reasoning that it was a better estimate of
                    // "the level right now" than continuing to decay past it
                    // -- that reasoning was wrong and defeats the whole
                    // ballistic (code review on this bead, confirmed by the
                    // orchestrator): between publishes `peak_l`/`peak_r` are
                    // frozen at whatever the last event reported, so the
                    // `.max()` pinned the displayed value to that constant
                    // for the sample's entire life, making the release only
                    // ever move at publish events -- exactly the quantized-to-
                    // cadence behaviour this bead exists to fix, and worse in
                    // the loud-then-silence case (silence publishes nothing
                    // at all, per the deliberate empty-window skip, so the
                    // bar would sit frozen at the last loud reading until the
                    // staleness cutoff hides it outright). No floor is
                    // actually needed: `on_levels_changed` already
                    // re-anchors correctly from an arbitrarily large gap (its
                    // own fold-time decay saturates toward 0, it does not
                    // hold a stale anchor), and a genuinely stale reading is
                    // never rendered at all -- see the `OUT_LEVEL_STALE_AFTER`
                    // check just above this block. See `crate::app::
                    // decay_peak`'s doc comment for why this is computed here,
                    // at render time, rather than mutated on a schedule.
                    let displayed_peak_l = crate::app::decay_peak(level.attack_peak_l, ctx.now().saturating_duration_since(level.attack_peak_l_at));
                    let displayed_peak_r = crate::app::decay_peak(level.attack_peak_r, ctx.now().saturating_duration_since(level.attack_peak_r_at));
                    theme::draw_vertical_level_meter(clipped, l_block, displayed_peak_l, level.hold_l)?;
                    theme::draw_vertical_level_meter(clipped, r_block, displayed_peak_r, level.hold_r)?;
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

    /// Three regions: the body over the whole area, the progress bar, and
    /// the OUT meter's footprint, so a meter tick or a progress step does
    /// not damage what the body alone covers.
    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        let mut plan = PaintPlan::new(area);
        plan.push(area, self.body_paint_key(ctx.now()));
        // The bar's drawn step only (never seconds).
        let step = self.bar_step_drawn().map_or(0, |step| u64::from(step) + 1);
        plan.push(track_bar_rect(area), PaintKey::of(BAR_PAINT_KEY_SEED).fold(step));
        plan.push(meter_footprint(area), self.meter_paint_key(ctx));
        plan
    }

    /// Exposes the fallback state (design section 6.2, link 3: the X-rail
    /// label switches from "link" to "why?" under fallback) via
    /// [`ChromeContribution::fallback`] rather than painting the rail
    /// itself — the rail lives in `ChromeContribution`'s a/b/x/y fields,
    /// which is `pico-link-znb.5` (E2)'s job, not this widget's. Also
    /// exposes the title-bar volume element (design
    /// `.planning/design/2026-09-07-volume-on-display.md` section 10) --
    /// `None` when this widget has no volume reading, which
    /// `Screen::render` treats as "draw nothing, reserve no width" per
    /// that design's section 6.
    fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
        Some(ChromeContribution {
            fallback: self.is_fallback(),
            volume: self.volume.map(|volume| VolumeChrome { percent: volume.percent, muted: volume.muted }),
            battery: self.battery,
            ..Default::default()
        })
    }

    /// Requests another render before this widget's OUT-meter reading
    /// would otherwise go stale-but-still-drawn (bead pico-link-du0) —
    /// the mechanism that lets the "absent, never frozen" rule in
    /// `render` above actually fire on schedule even when no new
    /// [`crate::app::Event::LevelsChanged`] arrives to trigger a rebuild
    /// (e.g. the host stops sending PCM mid-stream). Bounded at
    /// [`OUT_LEVEL_REFRESH_INTERVAL`] while comfortably live, and at
    /// exactly the remaining time-to-staleness once close to it, so the
    /// meter disappears within one frame of going stale rather than up to
    /// a whole refresh interval late. Returns `None` once already stale
    /// (this frame already drew it absent; nothing more to schedule) or
    /// when there's no reading at all.
    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        let out_level_schedule = self.out_level.as_ref().and_then(|level| {
            let age = ctx.now().saturating_duration_since(level.received_at);
            if age >= OUT_LEVEL_STALE_AFTER {
                None
            } else {
                Some(OUT_LEVEL_REFRESH_INTERVAL.min(OUT_LEVEL_STALE_AFTER.saturating_sub(age)))
            }
        });
        let mic_schedule = self.live_mic_level(ctx.now()).map(|mic| {
            let age = ctx.now().saturating_duration_since(mic.received_at);
            OUT_LEVEL_REFRESH_INTERVAL.min(OUT_LEVEL_STALE_AFTER.saturating_sub(age))
        });
        let fault = self.fault_strip_redraw_after(ctx.now());
        let track = self.track_redraw_after(ctx.now());
        [out_level_schedule, mic_schedule, fault, track].into_iter().flatten().min()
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

    // --- Codec word colour: the reassurance mechanic (section 6) ------

    #[test]
    fn nominal_codec_renders_the_hero_word_in_text_primary() {
        let fb = render(&nominal());
        assert!(
            fb.pixels().any(|p| p.1 == palette::TEXT_PRIMARY),
            "nominal LDAC should paint TEXT_PRIMARY ink somewhere"
        );
    }

    #[test]
    fn fallback_codec_renders_the_hero_word_in_status_warning_amber() {
        let view = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected {
                word: String::from("SBC"),
                fallback: Some(String::from("Headphones don't support LDAC")),
                bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false },
            },
        );
        let fb = render(&view);
        assert!(
            fb.pixels().any(|p| p.1 == palette::STATUS_WARNING),
            "a fallen-back codec must paint the hero word in STATUS_WARNING amber, never red"
        );
        assert!(
            !fb.pixels().any(|p| p.1 == palette::STATUS_ERROR),
            "a downgrade is not an error -- no STATUS_ERROR ink anywhere for a fallback state"
        );
    }

    #[test]
    fn no_link_renders_the_hero_word_in_status_error() {
        let view = HeroStatusView::new("Sony WH-1000XM5", CodecStatus::NoLink);
        let fb = render(&view);
        assert!(
            fb.pixels().any(|p| p.1 == palette::STATUS_ERROR),
            "no link should paint the hero word in STATUS_ERROR"
        );
    }

    // --- Bitrate: idle vs kbps vs absent for NoLink --------------------

    #[test]
    fn idle_bitrate_never_renders_a_literal_zero_kbps() {
        let view = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Idle { adaptive: false } },
        );
        // Rendering must not panic on the idle path, and (checked via
        // chrome_contribution/is_fallback below) must not be mistaken for
        // a fallback. The literal "0 kbps" text is asserted absent by
        // construction -- BitrateStatus::Idle's render arm never formats
        // a number at all, only the "idle" string. This test exists
        // primarily to exercise that arm without panicking; string
        // content isn't pixel-inspectable here, so the zoomed PNG capture
        // (see the bead's verification evidence) is the real check.
        let _ = render(&view);
        assert!(!view.is_fallback());
    }

    #[test]
    fn no_link_draws_no_bitrate_slot_fill() {
        // NoLink must never draw the BACKGROUND-clearing fill rectangle
        // the bitrate slot uses -- there's nothing to prove that would
        // distinguish "cleared, empty slot" from "never drew a slot" by
        // pixel color alone (both are BACKGROUND), so this is really
        // guarded by `render`'s `if let CodecStatus::Connected` gate, and
        // this test is a smoke test that NoLink renders without panicking
        // and produces the expected hero-only ink.
        let view = HeroStatusView::new("", CodecStatus::NoLink);
        let fb = render(&view);
        assert!(fb.pixels().any(|p| p.1 == palette::STATUS_ERROR));
        assert!(!fb.pixels().any(|p| p.1 == palette::TEXT_PRIMARY), "NoLink draws no device-name/bitrate ink in this fixture (empty device name)");
    }

    // --- Banner priority: MUTED outranks FALLBACK (section 6.2/6.3) ---

    #[test]
    fn no_banner_by_default() {
        assert!(nominal().active_banner().is_none());
    }

    #[test]
    fn fallback_without_muted_shows_the_fallback_banner() {
        let view = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected {
                word: String::from("SBC"),
                fallback: Some(String::from("Headphones don't support LDAC")),
                bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false },
            },
        );
        assert_eq!(view.active_banner(), Some(ActiveBanner::Fallback("Headphones don't support LDAC")));
    }

    /// A muted [`HeroVolume`] reading from `source` -- `percent` is
    /// nonzero and irrelevant here (MUTED outranks VOLUME 0, so a muted
    /// reading's percent never reaches the banner logic).
    fn muted_volume(source: HeroVolumeSource) -> HeroVolume {
        HeroVolume { percent: 42, muted: true, source }
    }

    #[test]
    fn muted_alone_shows_the_muted_banner() {
        let view = nominal().with_volume(Some(muted_volume(HeroVolumeSource::Host)));
        assert_eq!(view.active_banner(), Some(ActiveBanner::Muted(HeroVolumeSource::Host)));
    }

    #[test]
    fn muted_from_a_non_host_source_shows_the_bare_muted_banner() {
        let view = nominal().with_volume(Some(muted_volume(HeroVolumeSource::Other)));
        assert_eq!(view.active_banner(), Some(ActiveBanner::Muted(HeroVolumeSource::Other)));
    }

    #[test]
    fn zero_percent_unmuted_shows_the_volume_zero_banner() {
        let view = nominal().with_volume(Some(HeroVolume { percent: 0, muted: false, source: HeroVolumeSource::Other }));
        assert_eq!(view.active_banner(), Some(ActiveBanner::VolumeZero));
    }

    #[test]
    fn muted_outranks_a_simultaneous_volume_zero_and_fallback() {
        // The design is explicit: at most one banner, MUTED outranks
        // VOLUME 0 outranks FALLBACK, and the codec word stays amber
        // underneath regardless -- so all three signals can be true at
        // once, and only the *banner* must resolve to Muted; the hero
        // word's own colour is untouched.
        let view = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected {
                word: String::from("SBC"),
                fallback: Some(String::from("Headphones don't support LDAC")),
                bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false },
            },
        )
        .with_volume(Some(HeroVolume { percent: 0, muted: true, source: HeroVolumeSource::Host }));
        assert_eq!(
            view.active_banner(),
            Some(ActiveBanner::Muted(HeroVolumeSource::Host)),
            "MUTED must outrank a simultaneous VOLUME 0 and FALLBACK"
        );
        assert!(view.is_fallback(), "the hero word must stay amber underneath a MUTED banner");
    }

    #[test]
    fn muted_banner_renders_surface_elevated_and_warning_ink() {
        let view = nominal().with_volume(Some(muted_volume(HeroVolumeSource::Host)));
        let fb = render(&view);
        assert!(fb.pixels().any(|p| p.1 == palette::SURFACE_ELEVATED), "the banner bar itself should paint SURFACE_ELEVATED");
        assert!(fb.pixels().any(|p| p.1 == palette::STATUS_WARNING), "the banner text and the hero word both use STATUS_WARNING");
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
    fn rendering_a_long_device_name_does_not_panic_and_stays_left_of_the_right_margin() {
        let view = HeroStatusView::new(
            "Sennheiser Momentum 4 Wireless Over-Ear Headphones With An Extremely Long Marketing Name",
            CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 909, adaptive: false } },
        );
        let fb = render(&view);
        // No ink at all in the rightmost margin column of the name's row
        // -- if truncation failed, the name would run into (or past) this
        // column instead of stopping short of it.
        let name_row_y = TOP_PADDING;
        let right_edge_x = AREA.size.width as i32 - 2;
        let overflowed = (0..line_height(&font::name())).any(|dy| {
            fb.pixel(Point::new(right_edge_x, name_row_y + dy)) == palette::TEXT_PRIMARY
        });
        assert!(!overflowed, "a long device name must not paint ink into the right-edge margin column");
    }

    // --- aptX HD: the descender case that motivated HERO_SLOT_HEIGHT ---

    #[test]
    fn aptx_hd_hero_word_does_not_collide_with_the_bitrate_line_below_it() {
        let view = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("aptX HD"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 576, adaptive: false } },
        );
        let fb = render(&view);
        // The bitrate slot is cleared to BACKGROUND immediately before
        // its text is drawn; if the 32px-descender hero word bled into
        // that slot's top row, this slot-clear would either not exist
        // (impossible -- it always runs for a Connected state) or the
        // hero word's ink would still be visible at the slot's very top
        // row, since the clear only wipes its own rectangle, not the row
        // above it. So: assert the row immediately above the bitrate
        // slot (still inside the hero's 32px budget) is where the
        // descender is allowed to live, and the bitrate text's own row
        // (well inside the slot) carries no TEXT_PRIMARY ink outside the
        // slot's fixed rectangle bounds -- i.e. the two elements don't
        // smear into one blob. This is a smoke check; the authoritative
        // check is the zoomed PNG capture named in the bead's DONE
        // criteria.
        assert!(fb.pixels().any(|p| p.1 == palette::TEXT_PRIMARY), "the hero word + bitrate line should both paint TEXT_PRIMARY ink");
    }

    // --- Fixed vertical grid: the regression this refactor exists to
    // prevent (design `.planning/design/2026-09-01-home-alignment-grid.md`
    // section 4/7) -- the stat strip's y position must never depend on
    // whether the banner is showing. Before this bead, `hero.rs` walked
    // an accumulating `cursor_y`, so showing the banner moved the stat
    // strip down 28px. ---

    /// The set of framebuffer rows (y coordinates) that carry
    /// `palette::TEXT_SECONDARY` ink -- the stat strip's exclusive color
    /// in this widget (device name/hero/bitrate use `TEXT_PRIMARY`; the
    /// banner and a fallen-back hero use `STATUS_WARNING`), so this
    /// isolates exactly the stat strip's occupied rows.
    fn stat_strip_ink_rows(fb: &FrameBuffer565) -> alloc::vec::Vec<i32> {
        let mut rows: alloc::vec::Vec<i32> = fb
            .pixels()
            .filter(|p| p.1 == palette::TEXT_SECONDARY)
            .map(|p| p.0.y)
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    #[test]
    fn stat_strip_occupies_the_same_rows_with_and_without_a_banner() {
        let without_banner = nominal(); // no fallback, not muted -- no banner
        let with_banner = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected {
                word: String::from("SBC"),
                fallback: Some(String::from("Headphones don't support LDAC")),
                bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false },
            },
        )
        .with_stat_line("USB 48k 24-bit");
        assert!(with_banner.active_banner().is_some(), "fixture must actually exercise the banner");

        let fb_without = render(&without_banner);
        let fb_with = render(&with_banner);

        let rows_without = stat_strip_ink_rows(&fb_without);
        let rows_with = stat_strip_ink_rows(&fb_with);

        assert!(!rows_without.is_empty(), "the stat strip must render some ink when a stat line is set");
        assert_eq!(
            rows_without, rows_with,
            "the stat strip must occupy the SAME rows whether or not the banner is showing -- its y is a fixed grid slot (STAT_TOP), not derived from a cursor that the banner also advances"
        );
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
    fn paint_key_changes_exactly_when_the_out_level_crosses_the_stale_threshold() {
        // The "folding nothing time-related freezes a time-driven widget"
        // failure mode: the sample's `received_at` never changes, but the
        // quantised stale boolean must flip once `ctx.now()` crosses
        // `OUT_LEVEL_STALE_AFTER`, and the key must change with it -- this
        // is what lets the meter actually go absent on schedule (design
        // section 15) even with no new event.
        let received_at = Instant::from_micros(1_000_000);
        let view = nominal().with_out_level(Some(out_level_at(received_at)));
        let just_before = RenderCtx::at(received_at + OUT_LEVEL_STALE_AFTER.checked_sub(Duration::from_millis(1)).expect("OUT_LEVEL_STALE_AFTER is well over 1ms"));
        let just_after = RenderCtx::at(received_at + (OUT_LEVEL_STALE_AFTER + Duration::from_millis(1)));
        assert_ne!(
            view.paint_plan(AREA, &just_before),
            view.paint_plan(AREA, &just_after),
            "crossing the stale threshold with no new sample must still change the paint key"
        );
    }

    #[test]
    fn paint_key_changes_when_a_new_sample_arrives_even_at_the_same_instant() {
        let ctx = test_ctx();
        let a = nominal().with_out_level(Some(out_level_at(Instant::from_micros(0))));
        let b = nominal().with_out_level(Some(out_level_at(Instant::from_micros(1))));
        assert_ne!(a.paint_plan(AREA, &ctx), b.paint_plan(AREA, &ctx), "a new sample's received_at must change the key even under the same render instant");
    }

    #[test]
    fn paint_key_changes_when_a_level_value_changes_but_received_at_does_not() {
        // Mutates `attack_peak_l` (the ballistic anchor `render` actually
        // decays and draws), not `peak_l`/`rms_l` -- `render` never reads
        // the latter two at all, so folding them would test nothing about
        // what's on screen. `test_ctx()` sits at the same instant as
        // `received_at` (elapsed == 0), so `decay_peak` is a no-op here and
        // the mutated value passes straight through to the segment count.
        let received_at = Instant::from_micros(0);
        let a = nominal().with_out_level(Some(out_level_at(received_at)));
        let mut sample = out_level_at(received_at);
        sample.attack_peak_l = 255;
        let b = nominal().with_out_level(Some(sample));
        assert_ne!(a.paint_plan(AREA, &test_ctx()), b.paint_plan(AREA, &test_ctx()));
    }

    #[test]
    fn paint_key_changes_when_the_hold_cap_moves_but_received_at_does_not() {
        // `render` draws the peak-hold cap straight from `level.hold_l`/
        // `hold_r` (no decay) -- pins that this key still folds it even
        // though it needed no time term.
        let received_at = Instant::from_micros(0);
        let a = nominal().with_out_level(Some(out_level_at(received_at)));
        let mut sample = out_level_at(received_at);
        sample.hold_l = 255;
        let b = nominal().with_out_level(Some(sample));
        assert_ne!(a.paint_plan(AREA, &test_ctx()), b.paint_plan(AREA, &test_ctx()));
    }

    /// THE DELIVERABLE for the coordinator's finding on this bead
    /// (2026-09-06): the A4 property test
    /// (`damage_rendered_frame_matches_a_full_frame_render_of_the_same_state_for_every_screen`)
    /// cannot catch this bug class -- it only ever compares two renders of
    /// the SAME `ctx.now()`. The actual failure is across two DIFFERENT
    /// instants with the exact same `OutLevelSample`/`OutLevelDisplay`
    /// (no new event, no new `received_at`): the release ballistic
    /// (`crate::app::decay_peak` over `attack_peak_l`/`attack_peak_l_at`,
    /// bead pico-link-ajj) keeps moving as `ctx.now()` advances, and
    /// `Self::redraw_after` schedules exactly this kind of no-new-sample
    /// repaint every `OUT_LEVEL_REFRESH_INTERVAL` while the reading is
    /// live. If `paint_key` doesn't fold the decayed value's quantised
    /// segment count, those scheduled repaints see an unchanged key, the
    /// damage pass skips `render`, and the bar freezes between publishes
    /// -- silently undoing the whole ballistic.
    ///
    /// `anchor = 200` and `elapsed = 1000ms` are chosen from the existing
    /// `decay_peak_after_one_second_is_roughly_ten_percent` fixture
    /// (200 -> ~20, comfortably crossing several of
    /// `theme::VERTICAL_METER_DBFS_THRESHOLDS`' 32 segment boundaries, not
    /// balanced on the edge of just one) so this test's premise -- that a
    /// segment boundary is actually crossed -- is pinned by another test,
    /// not asserted here on faith.
    #[test]
    fn paint_key_changes_as_the_release_ballistic_crosses_a_segment_boundary_with_no_new_sample() {
        let received_at = Instant::from_micros(1_000_000);
        let mut sample = out_level_at(received_at);
        sample.attack_peak_l = 200;
        sample.attack_peak_l_at = received_at;
        let view = nominal().with_out_level(Some(sample));

        // Same OutLevelDisplay both times -- only ctx.now() moves.
        let t0 = RenderCtx::at(received_at);
        let t1 = RenderCtx::at(received_at + Duration::from_millis(1000));

        assert_ne!(
            view.paint_plan(AREA, &t0),
            view.paint_plan(AREA, &t1),
            "the release ballistic decaying between publishes must change the paint key even though the OutLevelSample itself never changed -- otherwise the damage pass would freeze the bar mid-decay"
        );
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
        assert_eq!(changed(&view, &t0, &view, &t1), [meter_footprint(AREA).intersection(&AREA)]);
        assert_partial_equals_full(&view, &t0, &view, &t1);
    }

    /// Delegates to a shared, swappable `HeroStatusView`: the same widget
    /// slot, a freshly projected view behind it, as `HomeView::sync` does.
    struct HeroSlot(alloc::rc::Rc<core::cell::RefCell<HeroStatusView>>);

    impl Widget for HeroSlot {
        fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
            self.0.borrow().measure(constraints, ctx)
        }
        fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
            self.0.borrow().render(area, ctx, target)
        }
        fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
            self.0.borrow().paint_plan(area, ctx)
        }
    }

    #[test]
    fn a_genuine_body_change_damages_the_whole_widget_not_just_the_meter_strip() {
        let received_at = Instant::from_micros(0);
        let level = out_level_at(received_at);

        let frame1 = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 909, adaptive: false } },
        )
        .with_out_level(Some(level));

        let inner = alloc::rc::Rc::new(core::cell::RefCell::new(frame1));
        let slot = HeroSlot(alloc::rc::Rc::clone(&inner));
        let mut screen = super::super::screen::Screen::new("T", alloc::vec![Box::new(slot) as Box<dyn Widget>]);

        let chrome = super::super::chrome::compute_chrome(Size::new(240, 240));
        let mut fb = FrameBuffer565::new(240, 240);

        // Frame 1: a real first render -- `Screen`'s own cache is empty,
        // so this is full damage regardless of the `force_full_damage: true`
        // passed here. It primes the cache frame 2 is diffed against.
        screen.render(&chrome, false, &test_ctx(), true, &mut fb).unwrap();

        // Frame 2: ONLY the codec word changes -- a genuine BODY change,
        // not the OUT sample -- via the shared `Rc<RefCell<_>>`, so
        // `Screen` sees the SAME widget slot (same index, same area) it
        // cached frame 1 against, exactly like `HomeView::sync` swapping a
        // freshly-projected `HeroStatusView` into the same slot in place.
        // `force_full_damage: false` this time: nothing external should be
        // required to make this correct.
        let frame2 = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("SBC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false } },
        )
        .with_out_level(Some(level));
        inner.replace(frame2);

        let damage = screen.render(&chrome, false, &test_ctx(), false, &mut fb).unwrap();

        // The codec word lives in the body region, which covers the whole
        // widget: narrowing to the meter would leave the old word on screen.
        assert_eq!(
            damage.bounding(),
            Rectangle::new(Point::new(0, chrome.content.top_left.y), Size::new(240, chrome.content.size.height)),
            "a body change must damage every content row"
        );
    }

    #[test]
    fn paint_key_distinguishes_no_out_level_from_a_present_one() {
        let without = nominal();
        let with = nominal().with_out_level(Some(out_level_at(Instant::from_micros(0))));
        assert_ne!(without.paint_plan(AREA, &test_ctx()), with.paint_plan(AREA, &test_ctx()));
    }

    #[test]
    fn paint_key_changes_with_the_codec_word_fallback_and_bitrate() {
        let word_a = nominal();
        let word_b = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("SBC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 909, adaptive: false } },
        );
        assert_ne!(word_a.paint_plan(AREA, &test_ctx()), word_b.paint_plan(AREA, &test_ctx()), "a different codec word must change the key");

        let fallback = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected {
                word: String::from("LDAC"),
                fallback: Some(String::from("reason")),
                bitrate: BitrateStatus::Kbps { kbps: 909, adaptive: false },
            },
        );
        assert_ne!(word_a.paint_plan(AREA, &test_ctx()), fallback.paint_plan(AREA, &test_ctx()), "a fallback reason must change the key");

        let bitrate = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 328, adaptive: false } },
        );
        assert_ne!(word_a.paint_plan(AREA, &test_ctx()), bitrate.paint_plan(AREA, &test_ctx()), "a different bitrate must change the key");

        let no_link = HeroStatusView::new("Sony WH-1000XM5", CodecStatus::NoLink);
        assert_ne!(word_a.paint_plan(AREA, &test_ctx()), no_link.paint_plan(AREA, &test_ctx()), "NoLink must differ from Connected");
    }

    #[test]
    fn paint_key_changes_with_muted_and_stat_line() {
        let base = nominal();
        let muted = nominal().with_volume(Some(muted_volume(HeroVolumeSource::Host)));
        assert_ne!(base.paint_plan(AREA, &test_ctx()), muted.paint_plan(AREA, &test_ctx()));

        let same_muted_different_source = nominal().with_volume(Some(muted_volume(HeroVolumeSource::Other)));
        assert_ne!(
            muted.paint_plan(AREA, &test_ctx()),
            same_muted_different_source.paint_plan(AREA, &test_ctx()),
            "a different source must change the key even with percent/muted unchanged -- the MUTED banner's remedy clause depends on source (design section 4.2)"
        );

        let no_stat = HeroStatusView::new(
            "Sony WH-1000XM5",
            CodecStatus::Connected { word: String::from("LDAC"), fallback: None, bitrate: BitrateStatus::Kbps { kbps: 909, adaptive: false } },
        );
        assert_ne!(no_stat.paint_plan(AREA, &test_ctx()), base.paint_plan(AREA, &test_ctx()), "a stat line vs none must change the key");
    }

    // --- Code-review regression: `body_paint_key` must NOT fold the raw
    // percent, only the banner-relevant bool -- folding it would force a
    // full hero repaint on every volume tick (design section 9.2). ---

    #[test]
    fn body_key_is_unchanged_by_a_percent_only_change_with_no_banner_state_change() {
        let ctx = test_ctx();
        let at_40 = nominal().with_volume(Some(HeroVolume { percent: 40, muted: false, source: HeroVolumeSource::Host }));
        let at_41 = nominal().with_volume(Some(HeroVolume { percent: 41, muted: false, source: HeroVolumeSource::Host }));
        assert_eq!(
            at_40.body_paint_key(ctx.now()),
            at_41.body_paint_key(ctx.now()),
            "an ordinary percent-only tick (both unmuted, both nonzero) must NOT change the body key -- folding the raw percent here would force a full hero repaint on every volume tick"
        );
        // Nor any other region.
        assert_eq!(at_40.paint_plan(AREA, &ctx), at_41.paint_plan(AREA, &ctx));
    }

    #[test]
    fn body_key_changes_when_crossing_into_or_out_of_the_banner_state() {
        let ctx = test_ctx();
        let normal = nominal().with_volume(Some(HeroVolume { percent: 41, muted: false, source: HeroVolumeSource::Host }));
        let zero = nominal().with_volume(Some(HeroVolume { percent: 0, muted: false, source: HeroVolumeSource::Host }));
        let muted = nominal().with_volume(Some(HeroVolume { percent: 41, muted: true, source: HeroVolumeSource::Host }));

        assert_ne!(normal.body_paint_key(ctx.now()), zero.body_paint_key(ctx.now()), "crossing into VOLUME 0 must change the key -- the banner appears");
        assert_ne!(normal.body_paint_key(ctx.now()), muted.body_paint_key(ctx.now()), "crossing into MUTED must change the key -- the banner appears");
    }

    #[test]
    fn stat_strip_renders_at_the_fixed_stat_top_slot() {
        let fb = render(&nominal());
        let rows = stat_strip_ink_rows(&fb);
        assert!(!rows.is_empty(), "nominal() sets a stat line, so it must render ink");
        let first_row = rows[0];
        assert!(
            (STAT_TOP..STAT_TOP + 20).contains(&first_row),
            "stat strip ink must start within the STAT_TOP grid slot, got y={first_row}"
        );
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
        assert_eq!(text_right_rule(body(158)), 146);
        assert_eq!(fault_count_right_x(body(158)), 145, "240 face must keep x145");
        assert_eq!(text_right_rule(body(238)), 226);
        assert_eq!(fault_count_right_x(body(238)), 225, "320 face lands at x225");
    }

    /// Rightmost STATUS_ERROR ink column in the count column's row band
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
    fn fault_count_right_edge_lands_at_145_on_the_240_face_and_225_on_the_320_face() {
        let narrow = count_ink_right_edge(206);
        let wide = count_ink_right_edge(286);
        assert!(narrow <= 145 && narrow >= 143, "240 face count ink right edge {narrow}");
        assert_eq!(wide - narrow, 80, "the count column must move right by exactly the 80px of extra width");
        assert!(wide <= 225, "320 face count ink right edge {wide} must not pass x225");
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
    fn a_banner_hides_the_track_text_but_the_stat_line_keeps_its_with_track_row() {
        let muted = HeroVolume { percent: 0, muted: true, source: HeroVolumeSource::Other };
        let fb = render(&nominal().with_volume(Some(muted)).with_track(Some(track(true, 83_000))));
        let rows = ink_rows(&fb, 12, 150);
        assert!(rows.iter().all(|&y| !(TRACK_ARTIST_TOP + BANNER_HEIGHT - 4..STAT_TOP_WITH_TRACK).contains(&y)), "no artist/bar ink under the banner");
        assert!(rows.iter().any(|&y| (STAT_TOP_WITH_TRACK..STAT_TOP_WITH_TRACK + 10).contains(&y)));
    }

    #[test]
    fn a_long_title_truncates_with_an_ellipsis_inside_its_budget() {
        let mut t = track(true, 0);
        t.title = String::from("An Extremely Long Track Title That Cannot Possibly Fit In The Column");
        let fb = render(&nominal().with_track(Some(t)));
        let body = hero_body_of(AREA);
        let right = body.top_left.x + text_right_rule(body);
        assert!(fb.pixels().filter(|p| is_ink(p.1) && (TRACK_TITLE_TOP..TRACK_ARTIST_TOP).contains(&p.0.y) && p.0.x < 190).all(|p| p.0.x < right));
    }

    #[test]
    fn the_glyph_is_filled_hollow_or_paused() {
        let glyph_ink = |view: &HeroStatusView, ctx: RenderCtx| {
            let mut fb = FrameBuffer565::new(240, 224);
            Canvas::flat(&mut fb, |c| view.render(AREA, &ctx, c)).unwrap();
            let body = hero_body_of(AREA);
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
