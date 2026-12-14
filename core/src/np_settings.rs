//! The NOW PLAYING settings (bead `pico-link-24wp.23`, design
//! `.planning/design/2026-12-06-now-playing-ui.md` section 4): HOME BLOCK,
//! IDLE VIEW delay, VIEW STYLE, VIEW BRIGHT, ALBUM ART, LEVEL METER and STATUS BAR.
//!
//! Persisted as one packed byte (`to_wire`/`from_wire`) plus the view
//! brightness percent, the level meter flag and the status bar flag beside it
//! (the byte has no spare bits); C never parses any of them. Every field falls back to its own default for a value
//! it does not recognise, independently of the others.

use core::time::Duration;

/// How long the device waits for input before the idle now-playing view
/// replaces the normal screensaver (only while a track is Playing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdleViewDelay {
    Off,
    #[default]
    Sec30,
    Min1,
    Min2,
    Min5,
}

impl IdleViewDelay {
    pub const ALL: [Self; 5] = [Self::Off, Self::Sec30, Self::Min1, Self::Min2, Self::Min5];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Sec30 => "30 sec",
            Self::Min1 => "1 min",
            Self::Min2 => "2 min",
            Self::Min5 => "5 min",
        }
    }

    /// `None` for `Off`.
    #[must_use]
    pub const fn delay(self) -> Option<Duration> {
        match self {
            Self::Off => None,
            Self::Sec30 => Some(Duration::from_secs(30)),
            Self::Min1 => Some(Duration::from_secs(60)),
            Self::Min2 => Some(Duration::from_secs(120)),
            Self::Min5 => Some(Duration::from_secs(300)),
        }
    }

    const fn to_bits(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Sec30 => 1,
            Self::Min1 => 2,
            Self::Min2 => 3,
            Self::Min5 => 4,
        }
    }

    const fn from_bits(bits: u8) -> Self {
        match bits {
            0 => Self::Off,
            2 => Self::Min1,
            3 => Self::Min2,
            4 => Self::Min5,
            _ => Self::Sec30,
        }
    }
}

/// The idle view's own backlight level (bead `pico-link-9tr9`): 10% to 100%
/// in steps of 10, as a share of the global [`crate::power::ScreenBrightness`]
/// level: the backlight gets `ScreenBrightness::scale(ViewBright::permille())`,
/// so a lit view never drops below [`crate::power::MIN_LIT_PERMILLE`].
///
/// The packed settings byte only has room for the four original levels
/// (10/25/50/100), so it carries the nearest of those and the exact percent
/// travels beside it ([`NowPlayingSettings::with_view_percent`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewBright {
    percent: u8,
}

impl Default for ViewBright {
    fn default() -> Self {
        Self::P30
    }
}

impl ViewBright {
    pub const P10: Self = Self { percent: 10 };
    pub const P20: Self = Self { percent: 20 };
    pub const P30: Self = Self { percent: 30 };
    pub const P40: Self = Self { percent: 40 };
    pub const P50: Self = Self { percent: 50 };
    pub const P60: Self = Self { percent: 60 };
    pub const P70: Self = Self { percent: 70 };
    pub const P80: Self = Self { percent: 80 };
    pub const P90: Self = Self { percent: 90 };
    pub const P100: Self = Self { percent: 100 };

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

    /// `None` unless `percent` is a multiple of 10 in `10..=100`.
    #[must_use]
    pub const fn from_percent(percent: u8) -> Option<Self> {
        if percent >= 10 && percent <= 100 && percent % 10 == 0 {
            Some(Self { percent })
        } else {
            None
        }
    }

    #[must_use]
    pub const fn percent(self) -> u8 {
        self.percent
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self.percent {
            10 => "10%",
            20 => "20%",
            30 => "30%",
            40 => "40%",
            50 => "50%",
            60 => "60%",
            70 => "70%",
            80 => "80%",
            90 => "90%",
            _ => "100%",
        }
    }

    /// Backlight level out of 1000, before the global brightness.
    #[must_use]
    pub const fn permille(self) -> u16 {
        self.percent as u16 * 10
    }

    /// The nearest of the packed byte's four levels (10/25/50/100), which is
    /// what firmware older than `pico-link-9tr9` shows.
    const fn to_bits(self) -> u8 {
        match self.percent {
            10 => 0,
            20 | 30 => 1,
            40..=70 => 2,
            _ => 3,
        }
    }

    /// A packed byte alone: its old 25% reads as 30%, the others unchanged.
    const fn from_bits(bits: u8) -> Self {
        match bits & 3 {
            0 => Self::P10,
            2 => Self::P50,
            3 => Self::P100,
            _ => Self::P30,
        }
    }
}

/// Which fullscreen composition the view uses. Stored now; the Cover
/// rendering (art) lands in bead `pico-link-24wp.24` -- until then both
/// styles draw the text layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewStyle {
    Cover,
    #[default]
    Split,
}

impl ViewStyle {
    pub const ALL: [Self; 2] = [Self::Cover, Self::Split];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cover => "Cover",
            Self::Split => "Split",
        }
    }
}

/// The whole NOW PLAYING settings group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NowPlayingSettings {
    pub home_block: bool,
    pub idle_view: IdleViewDelay,
    pub style: ViewStyle,
    pub bright: ViewBright,
    pub album_art: bool,
    /// The Cover view's stereo level meter (bead `pico-link-3ij0`). Not in
    /// the packed byte: see [`Self::with_level_meter`].
    pub level_meter: bool,
    /// The idle views' 20-row status bar (bead `pico-link-24wp.26.6`). Not
    /// in the packed byte: see [`Self::with_status_bar`].
    pub status_bar: bool,
}

impl Default for NowPlayingSettings {
    fn default() -> Self {
        Self { home_block: true, idle_view: IdleViewDelay::default(), style: ViewStyle::default(), bright: ViewBright::default(), album_art: true, level_meter: true, status_bar: true }
    }
}

impl NowPlayingSettings {
    /// Packed layout: bit0 home block, bit1 album art, bit2 style (1 =
    /// Split), bits3-4 brightness (nearest of 10/25/50/100), bits5-7
    /// idle-view delay.
    #[must_use]
    pub const fn to_wire(self) -> u8 {
        (self.home_block as u8)
            | ((self.album_art as u8) << 1)
            | ((matches!(self.style, ViewStyle::Split) as u8) << 2)
            | (self.bright.to_bits() << 3)
            | (self.idle_view.to_bits() << 5)
    }

    /// Inverse of [`Self::to_wire`]; an out-of-range delay falls back to its
    /// default without disturbing the other fields.
    #[must_use]
    pub const fn from_wire(byte: u8) -> Self {
        Self {
            home_block: byte & 1 != 0,
            album_art: byte & 2 != 0,
            style: if byte & 4 != 0 { ViewStyle::Split } else { ViewStyle::Cover },
            bright: ViewBright::from_bits(byte >> 3),
            idle_view: IdleViewDelay::from_bits(byte >> 5),
            level_meter: true,
            status_bar: true,
        }
    }

    /// Applies the level meter flag stored beside the packed byte: `0` is a
    /// saved Off, `1` a saved On, and any other value (C sends `0xFF` when
    /// there is no record) keeps the current value, the default (On).
    #[must_use]
    pub const fn with_level_meter(mut self, flag: u8) -> Self {
        if flag <= 1 {
            self.level_meter = flag == 1;
        }
        self
    }

    /// The status bar flag stored beside the packed byte, read like
    /// [`Self::with_level_meter`].
    #[must_use]
    pub const fn with_status_bar(mut self, flag: u8) -> Self {
        if flag <= 1 {
            self.status_bar = flag == 1;
        }
        self
    }

    /// Applies the exact view brightness stored beside the packed byte (`0`
    /// = none). It is ignored unless the byte's coarse level is the one this
    /// percent packs to: otherwise the byte was rewritten later by firmware
    /// that does not know the percent, and the byte is the user's choice.
    #[must_use]
    pub const fn with_view_percent(mut self, percent: u8) -> Self {
        if let Some(exact) = ViewBright::from_percent(percent) {
            if exact.to_bits() == self.bright.to_bits() {
                self.bright = exact;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_design() {
        let d = NowPlayingSettings::default();
        assert!(d.home_block && d.album_art && d.level_meter && d.status_bar);
        assert_eq!(d.idle_view, IdleViewDelay::Sec30);
        assert_eq!(d.style, ViewStyle::Split);
        assert_eq!(d.bright.permille(), 300);
    }

    #[test]
    fn every_combination_round_trips() {
        for &idle_view in &IdleViewDelay::ALL {
            for &bright in &ViewBright::ALL {
                for &style in &ViewStyle::ALL {
                    for home_block in [false, true] {
                        for album_art in [false, true] {
                            for level_meter in [false, true] {
                                // The two flags beside the byte are independent.
                                let status_bar = !level_meter ^ home_block;
                                let s = NowPlayingSettings { home_block, idle_view, style, bright, album_art, level_meter, status_bar };
                                let loaded = NowPlayingSettings::from_wire(s.to_wire()).with_view_percent(s.bright.percent());
                                assert_eq!(loaded.with_level_meter(u8::from(level_meter)).with_status_bar(u8::from(status_bar)), s);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_default_packs_to_a_known_byte_and_a_bad_delay_falls_back_alone() {
        assert_eq!(NowPlayingSettings::default().to_wire(), 0b001_01_1_11);
        let bad = NowPlayingSettings::from_wire(0b111_10_1_01);
        assert_eq!(bad.idle_view, IdleViewDelay::Sec30);
        assert_eq!(bad.bright, ViewBright::P50);
        assert_eq!(bad.style, ViewStyle::Split);
        assert!(bad.home_block && !bad.album_art);
    }

    #[test]
    fn only_an_absent_flag_takes_the_default() {
        // A packed byte saved on its own, the two flags never written.
        let saved = NowPlayingSettings::from_wire(0b001_01_0_11);
        let absent = saved.with_level_meter(0xFF).with_status_bar(0xFF);
        assert_eq!(absent.style, ViewStyle::Cover, "the saved byte wins");
        assert!(absent.level_meter && absent.status_bar);
        let off = saved.with_level_meter(0).with_status_bar(0);
        assert!(!off.level_meter && !off.status_bar);
    }

    #[test]
    fn the_four_old_levels_keep_their_meaning_and_25_reads_as_30() {
        for (bits, percent) in [(0u8, 10u8), (1, 30), (2, 50), (3, 100)] {
            let s = NowPlayingSettings::from_wire(bits << 3);
            assert_eq!(s.bright.percent(), percent);
            assert_eq!(s.to_wire() >> 3 & 3, bits, "an old byte survives a re-save");
        }
    }

    #[test]
    fn older_firmware_sees_the_nearest_old_level() {
        let old = ViewBright::ALL.map(|b| [10, 25, 50, 100][usize::from(b.to_bits())]);
        assert_eq!(old, [100, 100, 100, 50, 50, 50, 50, 25, 25, 10]);
    }

    #[test]
    fn a_percent_that_disagrees_with_the_byte_or_is_junk_is_ignored() {
        let byte = NowPlayingSettings { bright: ViewBright::P100, ..NowPlayingSettings::default() }.to_wire();
        for percent in [0, 5, 25, 75, 110, 255, 40] {
            assert_eq!(NowPlayingSettings::from_wire(byte).with_view_percent(percent).bright, ViewBright::P100, "{percent}");
        }
        assert_eq!(NowPlayingSettings::from_wire(byte).with_view_percent(80).bright, ViewBright::P80);
    }

    #[test]
    fn every_level_stays_lit_at_every_screen_brightness() {
        use crate::power::{ScreenBrightness, MIN_LIT_PERMILLE};
        for global in ScreenBrightness::ALL {
            let levels = ViewBright::ALL.map(|v| global.scale(v.permille()));
            assert!(levels.iter().all(|&l| l >= MIN_LIT_PERMILLE && l <= global.permille()));
            assert!(levels.windows(2).all(|w| w[0] >= w[1]));
        }
    }
}
