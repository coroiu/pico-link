//! Idle-screensaver + deep-sleep power policy.
//!
//! Two tiers, both measured from the same "time since last polled input"
//! clock `crate::run::IdlePolicy` already tracks:
//!
//! - **Tier 1 (screensaver)**: after the configured idle timeout, `run`
//!   dims or blanks the display via `crate::platform::DisplaySurface::
//!   set_power`, depending on [`ScreensaverMode`].
//! - **Tier 2 (deep sleep)**: after [`DEFAULT_DEEP_SLEEP_TIMEOUT`] (`Tb`,
//!   `Tb` > `Ta` so the screen is already dimmed/blanked by the time this
//!   tier can fire) idle, `run` additionally calls
//!   `crate::platform::PowerControl::enter_deep_sleep` — but only if
//!   [`DEEP_SLEEP_ARMED`] (see its doc comment for why it is currently
//!   always `false`).
//!
//! [`DisplaySettings`] is the single persisted setting covering both tiers:
//! `timeout == Never` disables the screensaver AND deep sleep together (by
//! construction — see its `idle_timeout`/`deep_sleep_timeout` methods), so
//! "disabling the screensaver disables deep sleep" holds by construction
//! rather than needing separate enforcement. `run` itself stays platform-
//! and setting-free: it only ever sees the `Option<Duration>` values these
//! methods compute, plus the [`ScreensaverMode`] itself.

use alloc::vec;
use alloc::vec::Vec;
use core::time::Duration;

use crate::platform::Storage;

/// How long the display stays fully on with no input before `run`'s
/// idle-screensaver tier acts (`Ta`), for the default timeout option. 60
/// seconds -- Andreas's 2026-09-01 ruling on bead pico-link-4vb.3 ("For now 1
/// minute hardcoded"), superseding the earlier design's "~2min" target. Only
/// takes effect while `App::is_at_home_root()` (see
/// `crate::run::Runner::step`); armed anywhere else (Devices, Settings, the
/// pairing wizard) would read as a crash.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// How long the device stays idle (from the same last-input clock as the
/// screensaver timeout, not from when the screen dimmed/blanked) before
/// `run`'s deep-sleep tier fires (`Tb`), once armed. 600 seconds (10
/// minutes): an arbitrary, conservative `PoC` value — comfortably longer
/// than the longest screensaver timeout option (5 min) so the screen is
/// always already dimmed/blanked first, but not tuned against any real
/// battery-life target. Easy to retune later; nothing about the mechanism
/// depends on the exact value.
pub const DEFAULT_DEEP_SLEEP_TIMEOUT: Duration = Duration::from_secs(600);

/// Whether the deep-sleep tier is armed at all, independent of the
/// screensaver timeout.
///
/// **Deliberately `false` today.** Deep sleep on this device is a cold
/// boot: any RAM-only application state is wiped on wake, forcing whatever
/// re-sync or re-init the concrete product needs before the device is
/// useful again. Arming this tier by default is a product-level sequencing
/// decision (land persistence first, or ship a documented "state is lost
/// across deep wake" limitation) that is still pending. Flipping this to
/// `true` (or wiring it to a build feature) is the one-line change that
/// arms it once that decision lands; nothing else in this module, `run`,
/// or either `Platform` impl needs to change.
///
/// Kept as a plain module constant (not a cargo feature) for now: it's
/// read in exactly one place ([`DisplaySettings::deep_sleep_timeout`]), and
/// a constant is enough to guarantee today's builds never arm it while
/// still being a one-line flip later.
pub const DEEP_SLEEP_ARMED: bool = false;

/// The backlight level (out of 1000, i.e. permille) used for
/// [`crate::platform::DisplayPower::Dim`]. Single source of truth: C never
/// hardcodes a level, it asks `pl_ui_backlight_permille`.
pub const DIM_BACKLIGHT_PERMILLE: u16 = 100;

/// The deep-sleep timeout for a given screensaver timeout: the fixed
/// [`DEFAULT_DEEP_SLEEP_TIMEOUT`] or 5 minutes past the screensaver timeout,
/// whichever is later, so the screen is always already dimmed or blanked first.
/// Replaces a compile-time assert that encoded one specific options list.
#[must_use]
pub const fn deep_sleep_after(timeout: ScreensaverTimeout) -> Duration {
    let fixed = DEFAULT_DEEP_SLEEP_TIMEOUT.as_secs();
    let after = timeout.as_secs() as u64 + 300;
    Duration::from_secs(if after > fixed { after } else { fixed })
}

/// The lowest backlight level a lit panel is ever driven at: scaling a dim
/// level by a low [`ScreenBrightness`] must never make it invisible.
pub const MIN_LIT_PERMILLE: u16 = 10;

/// The user's global screen brightness (bead `pico-link-3eic`): 10% to 100%
/// in steps of 10. Every backlight level `core` produces is scaled by it.
///
/// The percents are perceived brightness, not PWM duty: duty is linear in
/// luminance and the eye is not, so [`Self::permille`] steps evenly in CIE
/// lightness from L* 15 (10%) to L* 100. A board with a minimum lit duty maps
/// these into the range above it (`st7789_set_backlight_permille`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenBrightness {
    /// `0` is 10%, `9` is 100%.
    step: u8,
}

impl Default for ScreenBrightness {
    fn default() -> Self {
        Self::P100
    }
}

/// Duty out of 1000 and label, indexed by step.
const BRIGHTNESS_STEPS: [(u16, &str); 10] = [
    (20, "10%"),
    (42, "20%"),
    (80, "30%"),
    (134, "40%"),
    (209, "50%"),
    (306, "60%"),
    (432, "70%"),
    (587, "80%"),
    (776, "90%"),
    (1000, "100%"),
];

impl ScreenBrightness {
    pub const P10: Self = Self { step: 0 };
    pub const P20: Self = Self { step: 1 };
    pub const P30: Self = Self { step: 2 };
    pub const P40: Self = Self { step: 3 };
    pub const P50: Self = Self { step: 4 };
    pub const P60: Self = Self { step: 5 };
    pub const P70: Self = Self { step: 6 };
    pub const P80: Self = Self { step: 7 };
    pub const P90: Self = Self { step: 8 };
    pub const P100: Self = Self { step: 9 };

    /// All options, in display order (brightest first).
    pub const ALL: [Self; 10] = [
        Self::P100,
        Self::P90,
        Self::P80,
        Self::P70,
        Self::P60,
        Self::P50,
        Self::P40,
        Self::P30,
        Self::P20,
        Self::P10,
    ];

    /// `Storage` key (emulator persistence).
    pub const STORAGE_KEY: &'static str = "scr_bright";

    /// The wire byte: the labelled percent. Used by flash, backup, FFI and
    /// the host protocol alike.
    #[must_use]
    pub const fn to_wire(self) -> u8 {
        (self.step + 1) * 10
    }

    /// `75` and `25`, saved by the unreleased four-level build, read as 80%
    /// and 30%. Any other unknown value (including `0`, "never set") is
    /// [`Self::P100`]. Callers that must reject instead of default compare
    /// [`Self::to_wire`] with the input.
    #[must_use]
    pub const fn from_wire(value: u8) -> Self {
        match value {
            25 => Self::P30,
            75 => Self::P80,
            10..=100 if value % 10 == 0 => Self { step: value / 10 - 1 },
            _ => Self::P100,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        BRIGHTNESS_STEPS[self.step as usize].1
    }

    /// PWM duty (out of 1000) of a fully lit screen at this setting.
    #[must_use]
    pub const fn permille(self) -> u16 {
        BRIGHTNESS_STEPS[self.step as usize].0
    }

    /// Scales a backlight level `core` produced for 100% brightness. `0`
    /// stays off; anything lit stays between [`MIN_LIT_PERMILLE`] and
    /// [`Self::permille`].
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // result is clamped to <= 1000
    pub fn scale(self, base: u16) -> u16 {
        if base == 0 {
            return 0;
        }
        let scaled = (u32::from(base.min(1000)) * u32::from(self.permille()) + 500) / 1000;
        (scaled as u16).max(MIN_LIT_PERMILLE)
    }

    /// Loads from `storage`; absent or unreadable is 100%.
    #[must_use]
    pub fn load<S: Storage>(storage: &S) -> Self {
        match storage.get(Self::STORAGE_KEY).as_deref() {
            Some(&[v]) => Self::from_wire(v),
            _ => Self::default(),
        }
    }

    /// Persists the wire byte under [`Self::STORAGE_KEY`].
    ///
    /// # Errors
    ///
    /// Returns `S::Error` if the underlying `Storage::set` write fails.
    pub fn save<S: Storage>(self, storage: &mut S) -> Result<(), S::Error> {
        storage.set(Self::STORAGE_KEY, vec![self.to_wire()])
    }
}

/// What the screensaver does once idle: dim the backlight, or blank it
/// entirely. Replaces the old `IdlePowerSetting.enabled` bool -- there is no
/// separate on/off toggle; "off" is simply `ScreensaverTimeout::Never`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreensaverMode {
    /// Blank the display: backlight off, render skipped. Labelled "Black".
    Off,
    /// Dim the backlight to [`DIM_BACKLIGHT_PERMILLE`], keeping content
    /// visible.
    Dim,
    /// The animated aurora ground.
    Aurora,
}

impl ScreensaverMode {
    /// Aurora as Dim, anything else unchanged (RGB565 panels, `sube.19`).
    #[must_use]
    pub const fn aurora_as_dim(self) -> Self {
        match self {
            Self::Aurora => Self::Dim,
            other => other,
        }
    }

    #[must_use]
    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Off => 1,
            Self::Dim => 2,
            Self::Aurora => 3,
        }
    }

    /// Any wire value other than the three valid ones falls back to
    /// [`Self::default`] (`Off`).
    #[must_use]
    pub const fn from_wire(value: u8) -> Self {
        match value {
            2 => Self::Dim,
            3 => Self::Aurora,
            _ => Self::Off,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Black",
            Self::Dim => "Dim",
            Self::Aurora => "Aurora",
        }
    }
}

impl Default for ScreensaverMode {
    fn default() -> Self {
        Self::Off
    }
}

/// How long the device waits for input before the screensaver acts.
/// `Never` disables the screensaver (and, by construction, deep sleep) --
/// this replaces the old `IdlePowerSetting.enabled == false` case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScreensaverTimeout {
    Sec30,
    #[default]
    Min1,
    Min2,
    Min5,
    Min10,
    Min15,
    Min20,
    Min30,
    Never,
}

impl ScreensaverTimeout {
    /// All options, in display order.
    pub const ALL: [Self; 9] = [
        Self::Sec30,
        Self::Min1,
        Self::Min2,
        Self::Min5,
        Self::Min10,
        Self::Min15,
        Self::Min20,
        Self::Min30,
        Self::Never,
    ];

    #[must_use]
    pub const fn as_secs(self) -> u32 {
        match self {
            Self::Sec30 => 30,
            Self::Min1 => 60,
            Self::Min2 => 120,
            Self::Min5 => 300,
            Self::Min10 => 600,
            Self::Min15 => 900,
            Self::Min20 => 1200,
            Self::Min30 => 1800,
            Self::Never => 0,
        }
    }

    /// Any wire value other than `{0, 30, 60, 120, 300, 600, 900, 1200, 1800}` falls back to
    /// [`Self::default`] (`Min1`, 60s).
    #[must_use]
    pub const fn from_secs(secs: u16) -> Self {
        match secs {
            0 => Self::Never,
            30 => Self::Sec30,
            60 => Self::Min1,
            120 => Self::Min2,
            300 => Self::Min5,
            600 => Self::Min10,
            900 => Self::Min15,
            1200 => Self::Min20,
            1800 => Self::Min30,
            _ => Self::Min1,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sec30 => "30 sec",
            Self::Min1 => "1 min",
            Self::Min2 => "2 min",
            Self::Min5 => "5 min",
            Self::Min10 => "10 min",
            Self::Min15 => "15 min",
            Self::Min20 => "20 min",
            Self::Min30 => "30 min",
            Self::Never => "Never",
        }
    }

    /// The `idle_timeout` to hand `crate::run`: `None` for `Never`,
    /// otherwise `Some(as_secs())`.
    #[must_use]
    pub fn idle_timeout(self) -> Option<Duration> {
        if matches!(self, Self::Never) {
            None
        } else {
            Some(Duration::from_secs(u64::from(self.as_secs())))
        }
    }
}

/// The screensaver's own backlight level: `Auto` (resolved per type: Dim 10%,
/// Aurora 30%) or 10% to 100% in steps of 10, as a share of the global
/// [`ScreenBrightness`]. Wire: `0` = Auto, `10..=100` = percent; anything else
/// is Auto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SaverBright {
    /// `0` = Auto, else a multiple of 10 in `10..=100`.
    percent: u8,
}

impl SaverBright {
    pub const AUTO: Self = Self { percent: 0 };

    /// Auto's level for Dim: today's [`DIM_BACKLIGHT_PERMILLE`].
    pub const AUTO_DIM_PERCENT: u8 = 10;
    /// Auto's level for Aurora.
    pub const AUTO_AURORA_PERCENT: u8 = 30;

    /// Options in display order: Auto, then brightest first.
    pub const ALL: [Self; 11] = [
        Self::AUTO,
        Self { percent: 100 },
        Self { percent: 90 },
        Self { percent: 80 },
        Self { percent: 70 },
        Self { percent: 60 },
        Self { percent: 50 },
        Self { percent: 40 },
        Self { percent: 30 },
        Self { percent: 20 },
        Self { percent: 10 },
    ];

    #[must_use]
    pub const fn to_wire(self) -> u8 {
        self.percent
    }

    /// Unknown values (not `0` and not a multiple of 10 in `10..=100`) -> Auto.
    #[must_use]
    pub const fn from_wire(value: u8) -> Self {
        if value >= 10 && value <= 100 && value % 10 == 0 {
            Self { percent: value }
        } else {
            Self::AUTO
        }
    }

    #[must_use]
    pub const fn is_auto(self) -> bool {
        self.percent == 0
    }

    /// The percent to use for `mode`: the explicit value, or Auto's per-type one.
    #[must_use]
    pub const fn resolve_percent(self, mode: ScreensaverMode) -> u8 {
        if self.percent != 0 {
            self.percent
        } else if matches!(mode, ScreensaverMode::Aurora) {
            Self::AUTO_AURORA_PERCENT
        } else {
            Self::AUTO_DIM_PERCENT
        }
    }
}

/// How fast the aurora moves: a multiplier on the field clock plus a band
/// cadence that follows it ([`Self::step_ms`]: 100/100/50/33 ms, so the clock
/// advance per step stays constant and Fast/Faster do not step visibly; the
/// cost is blit duty). `Slow` is the
/// original tuning. Wire: `0` = Normal so an absent / zeroed field reads as
/// the default; see [`Self::to_wire`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaverSpeed {
    Slow,
    #[default]
    Normal,
    Fast,
    Faster,
}

impl SaverSpeed {
    /// Options in display order, slowest first.
    pub const ALL: [Self; 4] = [Self::Slow, Self::Normal, Self::Fast, Self::Faster];
    /// The largest [`Self::multiplier`].
    pub const MAX_MULTIPLIER: u32 = 6;

    /// Normal is `0` (the default reads from an absent or zeroed field);
    /// Slow `1`, Fast `2`, Faster `3`.
    #[must_use]
    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Slow => 1,
            Self::Fast => 2,
            Self::Faster => 3,
        }
    }

    /// Unknown values -> [`Self::Normal`].
    #[must_use]
    pub const fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::Slow,
            2 => Self::Fast,
            3 => Self::Faster,
            _ => Self::Normal,
        }
    }

    /// Field-clock multiplier: Slow 1x, Normal 2x, Fast 4x, Faster 6x. Wall
    /// speed is the multiplier alone; the step rate (see [`Self::step_ms`])
    /// only sets how finely it is sampled. 8x would now fit the seam bound
    /// (sweep field advance 2048 ms at a 16 ms step, under the old 3200) but
    /// stays unshipped until its montage is judged clean.
    #[must_use]
    pub const fn multiplier(self) -> u32 {
        match self {
            Self::Slow => 1,
            Self::Normal => 2,
            Self::Fast => 4,
            Self::Faster => 6,
        }
    }

    /// Band refresh interval in ms: the highest rate the ~16.7 ms loop tick
    /// can serve (sube.21): Slow 100 (the golden pin), Normal 50 (3 ticks),
    /// Fast 33 (2 ticks), Faster 16 (every tick). The field advance per step
    /// (`step_ms * multiplier`: 100/100/132/96 ms) and per sweep (1600/1600/
    /// 2112/1536 ms) are all below the old Normal's 200/3200, so seams only
    /// shrink; a step is requested 4 ms early (`STEP_SLACK_US`).
    #[must_use]
    pub const fn step_ms(self) -> u32 {
        match self {
            Self::Slow => 100,
            Self::Normal => 50,
            Self::Fast => 33,
            Self::Faster => 16,
        }
    }

    /// Wall time of one sweep (16 band steps) at this speed.
    #[must_use]
    pub const fn sweep_ms(self) -> u32 {
        16 * self.step_ms()
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Slow => "Slow",
            Self::Normal => "Normal",
            Self::Fast => "Fast",
            Self::Faster => "Faster",
        }
    }
}

/// The persisted display-power setting: [`ScreensaverMode`] (what happens)
/// crossed with [`ScreensaverTimeout`] (when). Replaces `IdlePowerSetting`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplaySettings {
    /// The saver type while the headphones are NOT connected ("Disconnected"
    /// in Settings). This is the byte `PL:S:0` stores, so a reader that
    /// predates per-link-state types still sees a valid single type.
    pub mode: ScreensaverMode,
    /// The saver type while the headphones ARE connected ("Connected").
    pub connected_mode: ScreensaverMode,
    pub timeout: ScreensaverTimeout,
    pub saver_bright: SaverBright,
    pub saver_speed: SaverSpeed,
}

impl DisplaySettings {
    /// `Storage` key this setting persists under. Well under NVS's 15-byte
    /// key-length limit.
    pub const STORAGE_KEY: &'static str = "disp_set";

    /// The key the old, now-superseded `IdlePowerSetting` persisted under.
    /// Never written by this type; read only as a one-time migration
    /// fallback when [`Self::STORAGE_KEY`] is absent, so a device that only
    /// ever saved the old setting keeps its old effective behavior.
    pub const LEGACY_STORAGE_KEY: &'static str = "idle_pwr";

    /// The saver type for the given A2DP link state.
    #[must_use]
    pub const fn mode_for(self, headphones_connected: bool) -> ScreensaverMode {
        if headphones_connected {
            self.connected_mode
        } else {
            self.mode
        }
    }

    /// Both types with Aurora read as Dim: what an RGB565 panel shows and runs
    /// (bead `pico-link-sube.19`). A view, never stored.
    #[must_use]
    pub fn without_aurora(mut self) -> Self {
        if self.mode == ScreensaverMode::Aurora {
            self.mode = ScreensaverMode::Dim;
        }
        if self.connected_mode == ScreensaverMode::Aurora {
            self.connected_mode = ScreensaverMode::Dim;
        }
        self
    }

    /// Both link states set to `mode` (what every setting did before the two
    /// rows existed).
    #[must_use]
    pub const fn with_mode(mut self, mode: ScreensaverMode) -> Self {
        self.mode = mode;
        self.connected_mode = mode;
        self
    }

    /// `(disconnected type wire, timeout_s)`: the `PL:S:0` pair.
    #[must_use]
    pub const fn to_wire(self) -> (u8, u16) {
        (self.mode.to_wire(), self.timeout.as_secs() as u16)
    }

    /// The `[saver_bright, connected type, saver_speed]` wire triple (the
    /// connected type is [`ScreensaverMode::to_wire`], `1..=3`).
    #[must_use]
    pub const fn extras_to_wire(self) -> [u8; 3] {
        [self.saver_bright.to_wire(), self.connected_mode.to_wire(), self.saver_speed.to_wire()]
    }

    /// Replaces the three extras from their wire bytes (each falls back alone;
    /// an unknown connected type reads as Black).
    #[must_use]
    pub const fn with_extras(mut self, bright: u8, connected: u8, speed: u8) -> Self {
        self.saver_bright = SaverBright::from_wire(bright);
        self.connected_mode = ScreensaverMode::from_wire(connected);
        self.saver_speed = SaverSpeed::from_wire(speed);
        self
    }

    /// Migrates a pre-per-link-state `(type, scope)` pair, returning
    /// `(disconnected, connected)`. `scope` is the old `Show aurora` wire: 0
    /// Always, 1 Disconnected only, 2 Connected only (unknown reads as Always).
    /// The scope only ever applied to Aurora, so other types keep both link
    /// states; an Aurora outside its scope becomes Dim (it used to be Black,
    /// which was the bug this replaces).
    #[must_use]
    pub const fn migrate_scope(mode: ScreensaverMode, scope: u8) -> (ScreensaverMode, ScreensaverMode) {
        if !matches!(mode, ScreensaverMode::Aurora) {
            return (mode, mode);
        }
        let disconnected = if scope == 2 { ScreensaverMode::Dim } else { ScreensaverMode::Aurora };
        let connected = if scope == 1 { ScreensaverMode::Dim } else { ScreensaverMode::Aurora };
        (disconnected, connected)
    }

    /// Replaces both types from an old `(type, scope)` pair, taking the
    /// current `mode` as the old type; see [`Self::migrate_scope`].
    #[must_use]
    pub const fn with_migrated_scope(mut self, scope: u8) -> Self {
        let (d, c) = Self::migrate_scope(self.mode, scope);
        self.mode = d;
        self.connected_mode = c;
        self
    }

    /// Builds a `DisplaySettings` from wire values, each field falling back
    /// to its own default independently of the other. Both link states take
    /// `mode`; the extras take their defaults (Auto / Normal); see
    /// [`Self::with_extras`].
    #[must_use]
    pub const fn from_wire(mode: u8, timeout_s: u16) -> Self {
        let m = ScreensaverMode::from_wire(mode);
        Self {
            mode: m,
            connected_mode: m,
            timeout: ScreensaverTimeout::from_secs(timeout_s),
            saver_bright: SaverBright::AUTO,
            saver_speed: SaverSpeed::Normal,
        }
    }

    #[must_use]
    pub fn idle_timeout(&self) -> Option<Duration> {
        self.timeout.idle_timeout()
    }

    /// The `deep_sleep_timeout` to hand `crate::run::run`: `Some(Tb)` only
    /// if the screensaver timeout isn't `Never` **and** the deep-sleep tier
    /// is armed (see [`DEEP_SLEEP_ARMED`]) -- `None` otherwise, including
    /// "timeout set but not yet armed," which is exactly today's shipped
    /// default (see that constant's doc comment for why).
    #[must_use]
    pub fn deep_sleep_timeout(&self) -> Option<Duration> {
        deep_sleep_timeout_for(self.timeout, DEEP_SLEEP_ARMED)
    }

    /// Loads the setting from `storage`. Tries the current key first; if
    /// absent, falls back to the legacy `IdlePowerSetting` key (`[0]` ->
    /// `Off`/`Never`, `[1]` or anything else -> [`Self::default`]); if
    /// neither key is present, uses [`Self::default`]. The legacy key is
    /// never written or deleted by this path.
    #[must_use]
    pub fn load<S: Storage>(storage: &S) -> Self {
        if let Some(bytes) = storage.get(Self::STORAGE_KEY) {
            // 3 bytes (old), 5 (bright, scope), 6 (+ speed: scope forms, migrated) or
            // 7 (`[.., bright, connected, speed, 3]`, current); anything else is ignored.
            match bytes[..] {
                [mode, lo, hi] => return Self::from_wire(mode, u16::from_le_bytes([lo, hi])),
                [mode, lo, hi, bright, scope] => {
                    return Self::from_wire(mode, u16::from_le_bytes([lo, hi])).with_extras(bright, 0, 0).with_migrated_scope(scope);
                }
                [mode, lo, hi, bright, scope, speed] => {
                    return Self::from_wire(mode, u16::from_le_bytes([lo, hi])).with_extras(bright, 0, speed).with_migrated_scope(scope);
                }
                [mode, lo, hi, bright, connected, speed, 3] => {
                    return Self::from_wire(mode, u16::from_le_bytes([lo, hi])).with_extras(bright, connected, speed);
                }
                _ => {}
            }
        }
        match storage.get(Self::LEGACY_STORAGE_KEY).as_deref() {
            Some([0]) => Self { mode: ScreensaverMode::Off, timeout: ScreensaverTimeout::Never, ..Self::default() },
            Some(_) => Self::default(),
            None => Self::default(),
        }
    }

    /// Persists the setting as 7 bytes (`[mode, secs_lo, secs_hi, bright, connected, speed, 3]`; the
    /// trailing 3 is the format version, which tells it from the older scope forms) under
    /// [`Self::STORAGE_KEY`]. Never touches the legacy key.
    ///
    /// # Errors
    ///
    /// Returns `S::Error` if the underlying `Storage::set` write fails.
    pub fn save<S: Storage>(&self, storage: &mut S) -> Result<(), S::Error> {
        let (mode, secs) = self.to_wire();
        let [bright, connected, speed] = self.extras_to_wire();
        let bytes: Vec<u8> = vec![mode, (secs & 0xFF) as u8, (secs >> 8) as u8, bright, connected, speed, 3];
        storage.set(Self::STORAGE_KEY, bytes)
    }
}

/// The pure decision [`DisplaySettings::deep_sleep_timeout`] delegates to,
/// factored out so it's testable independent of the current
/// [`DEEP_SLEEP_ARMED`] value (which is `false` today and, by design,
/// changes only via a source edit -- see that constant's doc comment).
fn deep_sleep_timeout_for(timeout: ScreensaverTimeout, armed: bool) -> Option<Duration> {
    if !matches!(timeout, ScreensaverTimeout::Never) && armed {
        Some(deep_sleep_after(timeout))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::convert::Infallible;

    #[derive(Default)]
    struct StubStorage {
        values: alloc::collections::BTreeMap<alloc::string::String, Vec<u8>>,
    }
    impl Storage for StubStorage {
        type Error = Infallible;
        fn get(&self, key: &str) -> Option<Vec<u8>> {
            assert!(
                key == DisplaySettings::STORAGE_KEY || key == DisplaySettings::LEGACY_STORAGE_KEY,
                "must read/write under a documented key"
            );
            self.values.get(key).cloned()
        }
        fn set(&mut self, key: &str, value: Vec<u8>) -> Result<(), Self::Error> {
            assert_eq!(key, DisplaySettings::STORAGE_KEY, "must only ever write the current key");
            self.values.insert(key.into(), value);
            Ok(())
        }
    }

    #[test]
    fn brightness_wire_round_trips_and_unknown_reads_as_100() {
        for (b, percent) in ScreenBrightness::ALL.into_iter().zip((1..=10u8).rev().map(|n| n * 10)) {
            assert_eq!(b.to_wire(), percent);
            assert_eq!(b.label(), alloc::format!("{percent}%"));
            assert_eq!(ScreenBrightness::from_wire(percent), b);
        }
        for v in [0, 1, 5, 99, 101, 110, 255] {
            assert_eq!(ScreenBrightness::from_wire(v), ScreenBrightness::P100);
        }
        assert_eq!(ScreenBrightness::default(), ScreenBrightness::P100);
    }

    #[test]
    fn brightness_saved_by_the_four_level_build_reads_as_the_nearest_step() {
        for (old, new) in [(100, 100), (75, 80), (50, 50), (25, 30)] {
            assert_eq!(ScreenBrightness::from_wire(old).to_wire(), new);
        }
    }

    /// Mirrors `st7789_set_backlight_permille`'s mapping for both boards'
    /// minimum lit duty (0 and 60).
    #[test]
    fn brightness_duty_is_strictly_increasing_on_both_boards() {
        for min in [0u32, 60] {
            let duties: Vec<u32> = ScreenBrightness::ALL.iter().rev().map(|b| min + u32::from(b.permille()) * (1000 - min) / 1000).collect();
            assert!(duties.windows(2).all(|w| w[0] < w[1]), "min {min}: {duties:?}");
            assert!(duties[0] > min, "the lowest level must sit above the board minimum");
            assert_eq!(duties[9], 1000);
        }
    }

    #[test]
    fn brightness_scaling_never_exceeds_the_user_level_nor_goes_invisible() {
        for b in ScreenBrightness::ALL {
            assert_eq!(b.scale(1000), b.permille());
            assert_eq!(b.scale(0), 0);
            for base in 1..=1000 {
                let out = b.scale(base);
                assert!(out >= MIN_LIT_PERMILLE && out <= b.permille(), "{b:?} {base} -> {out}");
            }
        }
        assert_eq!(ScreenBrightness::P100.scale(DIM_BACKLIGHT_PERMILLE), DIM_BACKLIGHT_PERMILLE);
        assert!(ScreenBrightness::P10.scale(DIM_BACKLIGHT_PERMILLE) < ScreenBrightness::P10.permille());
        assert_eq!(ScreenBrightness::P50.scale(250), 52);
    }

    #[test]
    fn default_is_off_min1_matching_pre_existing_always_on_behavior() {
        assert_eq!(
            DisplaySettings::default(),
            DisplaySettings { mode: ScreensaverMode::Off, timeout: ScreensaverTimeout::Min1, ..DisplaySettings::default() }
        );
    }

    #[test]
    fn load_with_no_stored_value_defaults() {
        let storage = StubStorage::default();
        assert_eq!(DisplaySettings::load(&storage), DisplaySettings::default());
    }

    #[test]
    fn load_prefers_new_key_over_legacy() {
        let mut storage = StubStorage::default();
        storage.values.insert(DisplaySettings::LEGACY_STORAGE_KEY.into(), vec![0]);
        let settings = DisplaySettings { timeout: ScreensaverTimeout::Sec30, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Dim);
        settings.save(&mut storage).unwrap();
        assert_eq!(DisplaySettings::load(&storage), settings);
    }

    #[test]
    fn load_legacy_disabled_maps_to_off_never() {
        let mut storage = StubStorage::default();
        storage.values.insert(DisplaySettings::LEGACY_STORAGE_KEY.into(), vec![0]);
        assert_eq!(
            DisplaySettings::load(&storage),
            DisplaySettings { mode: ScreensaverMode::Off, timeout: ScreensaverTimeout::Never, ..DisplaySettings::default() }
        );
    }

    #[test]
    fn load_legacy_enabled_maps_to_default() {
        let mut storage = StubStorage::default();
        storage.values.insert(DisplaySettings::LEGACY_STORAGE_KEY.into(), vec![1]);
        assert_eq!(DisplaySettings::load(&storage), DisplaySettings::default());
    }

    #[test]
    fn load_with_a_corrupt_or_foreign_value_falls_back_to_the_default_rather_than_erroring() {
        let mut storage = StubStorage::default();
        storage.values.insert(DisplaySettings::STORAGE_KEY.into(), vec![9, 9, 9, 9]);
        assert_eq!(DisplaySettings::load(&storage), DisplaySettings::default());
    }

    #[test]
    fn invalid_mode_byte_keeps_a_valid_timeout() {
        let settings = DisplaySettings::from_wire(200, 120);
        assert_eq!(settings.mode, ScreensaverMode::Off);
        assert_eq!(settings.timeout, ScreensaverTimeout::Min2);
    }

    #[test]
    fn invalid_timeout_falls_back_to_default_timeout() {
        let settings = DisplaySettings::from_wire(2, 999);
        assert_eq!(settings.mode, ScreensaverMode::Dim);
        assert_eq!(settings.timeout, ScreensaverTimeout::Min1);
    }

    #[test]
    fn wire_round_trip_of_every_timeout_option() {
        for t in ScreensaverTimeout::ALL {
            for m in [ScreensaverMode::Off, ScreensaverMode::Dim, ScreensaverMode::Aurora] {
                let settings = DisplaySettings { timeout: t, ..DisplaySettings::default() }.with_mode(m);
                let (mode, secs) = settings.to_wire();
                assert_eq!(DisplaySettings::from_wire(mode, secs), settings);
            }
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let mut storage = StubStorage::default();
        let settings = DisplaySettings { timeout: ScreensaverTimeout::Min5, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Dim);
        settings.save(&mut storage).unwrap();
        assert_eq!(DisplaySettings::load(&storage), settings);
    }

    #[test]
    fn never_maps_to_no_idle_timeout_at_all() {
        assert_eq!(
            DisplaySettings { mode: ScreensaverMode::Off, timeout: ScreensaverTimeout::Never, ..DisplaySettings::default() }.idle_timeout(),
            None
        );
    }

    #[test]
    fn min1_maps_to_the_screensaver_idle_timeout() {
        assert_eq!(
            DisplaySettings { mode: ScreensaverMode::Off, timeout: ScreensaverTimeout::Min1, ..DisplaySettings::default() }.idle_timeout(),
            Some(DEFAULT_IDLE_TIMEOUT)
        );
    }

    #[test]
    #[allow(clippy::assertions_on_constants)] // deliberate: see the comment below
    fn deep_sleep_timeout_is_none_today_even_when_screensaver_enabled_because_the_tier_is_not_yet_armed() {
        // The load-bearing safety assertion for this power policy:
        // as long as `DEEP_SLEEP_ARMED` is `false`, a non-Never timeout
        // must never itself arm deep sleep -- only the screensaver. This is
        // deliberately an assertion on a constant (clippy's default lint
        // against that is for the usual "dead code" case, not this one):
        // the whole point is to fail loudly and specifically here, not
        // silently pass by construction, if `DEEP_SLEEP_ARMED` is ever
        // flipped without deliberately updating this test.
        assert!(!DEEP_SLEEP_ARMED, "this test documents today's intended default; update it deliberately if this ever flips");
        assert_eq!(
            DisplaySettings { mode: ScreensaverMode::Off, timeout: ScreensaverTimeout::Min1, ..DisplaySettings::default() }.deep_sleep_timeout(),
            None
        );
    }

    #[test]
    fn never_never_arms_deep_sleep_regardless_of_the_armed_flag() {
        assert_eq!(deep_sleep_timeout_for(ScreensaverTimeout::Never, true), None, "disabling the screensaver must disable deep sleep too");
    }

    #[test]
    fn enabled_and_armed_together_yield_the_deep_sleep_timeout() {
        // Proves the mapping itself is correct, independent of
        // `DEEP_SLEEP_ARMED`'s current value -- the one-line flip
        // documented on that constant will "just work" once flipped.
        assert_eq!(deep_sleep_timeout_for(ScreensaverTimeout::Min1, true), Some(DEFAULT_DEEP_SLEEP_TIMEOUT));
    }

    #[test]
    fn enabled_but_not_armed_yields_no_deep_sleep_timeout() {
        assert_eq!(deep_sleep_timeout_for(ScreensaverTimeout::Min1, false), None);
    }

    #[test]
    fn not_enabled_and_not_armed_yields_no_deep_sleep_timeout() {
        assert_eq!(deep_sleep_timeout_for(ScreensaverTimeout::Never, false), None);
    }

    #[test]
    fn aurora_and_black_wire_values() {
        assert_eq!(ScreensaverMode::Off.to_wire(), 1, "Black is the relabelled Off, wire unchanged");
        assert_eq!(ScreensaverMode::Off.label(), "Black");
        assert_eq!(ScreensaverMode::Aurora.to_wire(), 3);
        assert_eq!(ScreensaverMode::from_wire(3), ScreensaverMode::Aurora);
        assert_eq!(ScreensaverMode::from_wire(4), ScreensaverMode::Off);
        assert_eq!(ScreensaverMode::default(), ScreensaverMode::Off, "default type stays Black");
    }

    #[test]
    fn the_long_timeouts_round_trip_and_unknown_seconds_fall_back() {
        for (secs, t) in [(600, ScreensaverTimeout::Min10), (900, ScreensaverTimeout::Min15), (1200, ScreensaverTimeout::Min20), (1800, ScreensaverTimeout::Min30)] {
            assert_eq!(ScreensaverTimeout::from_secs(secs), t);
            assert_eq!(u16::try_from(t.as_secs()).unwrap(), secs);
        }
        assert_eq!(ScreensaverTimeout::from_secs(700), ScreensaverTimeout::Min1);
        assert_eq!(ScreensaverTimeout::ALL.len(), 9);
        assert_eq!(ScreensaverTimeout::ALL[8], ScreensaverTimeout::Never);
    }

    #[test]
    fn deep_sleep_is_after_every_screensaver_timeout() {
        for t in ScreensaverTimeout::ALL {
            let d = deep_sleep_after(t).as_secs();
            assert!(d >= DEFAULT_DEEP_SLEEP_TIMEOUT.as_secs());
            assert!(d >= u64::from(t.as_secs()) + 300 || t == ScreensaverTimeout::Never, "{t:?}");
            assert!(d > u64::from(t.as_secs()), "{t:?}");
        }
        assert_eq!(deep_sleep_after(ScreensaverTimeout::Min5).as_secs(), 600, "old options keep 600 s");
        assert_eq!(deep_sleep_after(ScreensaverTimeout::Min30).as_secs(), 2100);
    }

    #[test]
    fn saver_bright_wire() {
        assert_eq!(SaverBright::from_wire(0), SaverBright::AUTO);
        for b in SaverBright::ALL {
            assert_eq!(SaverBright::from_wire(b.to_wire()), b);
        }
        for bad in [5, 15, 101, 255] {
            assert!(SaverBright::from_wire(bad).is_auto(), "{bad}");
        }
        assert_eq!(SaverBright::AUTO.resolve_percent(ScreensaverMode::Dim), 10);
        assert_eq!(SaverBright::AUTO.resolve_percent(ScreensaverMode::Aurora), 30);
        assert_eq!(SaverBright::from_wire(70).resolve_percent(ScreensaverMode::Dim), 70);
    }

    #[test]
    fn storage_is_seven_bytes_and_the_older_forms_still_load_migrated() {
        let full = DisplaySettings {
            mode: ScreensaverMode::Aurora,
            connected_mode: ScreensaverMode::Dim,
            timeout: ScreensaverTimeout::Min30,
            saver_bright: SaverBright::from_wire(60),
            saver_speed: SaverSpeed::Fast,
        };
        let mut storage = StubStorage::default();
        full.save(&mut storage).unwrap();
        assert_eq!(storage.values[DisplaySettings::STORAGE_KEY], vec![3, 0x08, 0x07, 60, 2, 2, 3]);
        assert_eq!(DisplaySettings::load(&storage), full);

        storage.values.insert(DisplaySettings::STORAGE_KEY.into(), vec![2, 120, 0]);
        assert_eq!(
            DisplaySettings::load(&storage),
            DisplaySettings { timeout: ScreensaverTimeout::Min2, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Dim)
        );
        // Unknown extras fall back per field (an unknown connected type reads as Black).
        storage.values.insert(DisplaySettings::STORAGE_KEY.into(), vec![3, 60, 0, 77, 9, 9, 3]);
        let d = DisplaySettings::load(&storage);
        assert_eq!((d.mode, d.connected_mode, d.timeout, d.saver_bright), (ScreensaverMode::Aurora, ScreensaverMode::Off, ScreensaverTimeout::Min1, SaverBright::AUTO));
        assert_eq!(d.saver_speed, SaverSpeed::Normal);
        // The 5- and 6-byte scope forms migrate: Aurora + Disconnected-only scope -> Aurora / Dim.
        storage.values.insert(DisplaySettings::STORAGE_KEY.into(), vec![3, 0x08, 0x07, 60, 1]);
        let d = DisplaySettings::load(&storage);
        assert_eq!((d.mode, d.connected_mode, d.saver_bright, d.saver_speed), (ScreensaverMode::Aurora, ScreensaverMode::Dim, SaverBright::from_wire(60), SaverSpeed::Normal));
        storage.values.insert(DisplaySettings::STORAGE_KEY.into(), vec![3, 0x08, 0x07, 60, 2, 3]);
        let d = DisplaySettings::load(&storage);
        assert_eq!((d.mode, d.connected_mode, d.saver_speed), (ScreensaverMode::Dim, ScreensaverMode::Aurora, SaverSpeed::Faster));
    }

    #[test]
    fn scope_migration_table() {
        use ScreensaverMode::{Aurora, Dim, Off};
        let m = DisplaySettings::migrate_scope;
        assert_eq!(m(Aurora, 0), (Aurora, Aurora));
        assert_eq!(m(Aurora, 1), (Aurora, Dim), "Disconnected only: Connected falls back to Dim, not Black");
        assert_eq!(m(Aurora, 2), (Dim, Aurora));
        assert_eq!(m(Aurora, 9), (Aurora, Aurora), "unknown scope reads as Always");
        for scope in 0..=2 {
            assert_eq!(m(Off, scope), (Off, Off), "scope was inert for Black");
            assert_eq!(m(Dim, scope), (Dim, Dim), "scope was inert for Dim");
        }
        assert_eq!(DisplaySettings::default().mode_for(true), Off);
        let d = DisplaySettings { mode: Aurora, connected_mode: Dim, ..DisplaySettings::default() };
        assert_eq!((d.mode_for(false), d.mode_for(true)), (Aurora, Dim));
    }

    #[test]
    fn saver_speed_wire_and_default() {
        assert_eq!(SaverSpeed::default(), SaverSpeed::Normal);
        assert_eq!(SaverSpeed::from_wire(0), SaverSpeed::Normal, "absent / zeroed reads as the default");
        for sp in SaverSpeed::ALL {
            assert_eq!(SaverSpeed::from_wire(sp.to_wire()), sp);
        }
        assert_eq!(SaverSpeed::from_wire(77), SaverSpeed::Normal);
        let m: Vec<u32> = SaverSpeed::ALL.iter().map(|s| s.multiplier()).collect();
        assert_eq!(m, [1, 2, 4, 6]);
        let st: Vec<u32> = SaverSpeed::ALL.iter().map(|s| s.step_ms()).collect();
        assert_eq!(st, [100, 50, 33, 16]);
        for sp in SaverSpeed::ALL {
            let adv = sp.step_ms() * sp.multiplier();
            assert!(adv <= 200, "{sp:?} advances {adv} ms of field per step");
            assert!(adv * 16 <= 3200, "{sp:?} sweep");
        }
        assert_eq!(DisplaySettings::default().saver_speed, SaverSpeed::Normal);
    }

    #[test]
    fn to_wire_keeps_its_meaning() {
        let d = DisplaySettings { mode: ScreensaverMode::Aurora, timeout: ScreensaverTimeout::Min20, ..DisplaySettings::default() };
        assert_eq!(d.to_wire(), (3, 1200));
    }
}
