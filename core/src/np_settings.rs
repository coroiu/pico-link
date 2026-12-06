//! The NOW PLAYING settings (bead `pico-link-24wp.23`, design
//! `.planning/design/2026-12-06-now-playing-ui.md` section 4): HOME BLOCK,
//! IDLE VIEW delay, VIEW STYLE, VIEW BRIGHT and ALBUM ART.
//!
//! Persisted as ONE packed byte (`to_wire`/`from_wire`), the same
//! one-record-per-setting shape the cushion policy and the LDAC floor use;
//! C never parses it. Every field falls back to its own default for a value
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

/// The idle view's own backlight level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewBright {
    P10,
    #[default]
    P25,
    P50,
    P100,
}

impl ViewBright {
    pub const ALL: [Self; 4] = [Self::P10, Self::P25, Self::P50, Self::P100];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::P10 => "10%",
            Self::P25 => "25%",
            Self::P50 => "50%",
            Self::P100 => "100%",
        }
    }

    /// Backlight level out of 1000.
    #[must_use]
    pub const fn permille(self) -> u16 {
        match self {
            Self::P10 => 100,
            Self::P25 => 250,
            Self::P50 => 500,
            Self::P100 => 1000,
        }
    }

    const fn to_bits(self) -> u8 {
        match self {
            Self::P10 => 0,
            Self::P25 => 1,
            Self::P50 => 2,
            Self::P100 => 3,
        }
    }

    const fn from_bits(bits: u8) -> Self {
        match bits & 3 {
            0 => Self::P10,
            2 => Self::P50,
            3 => Self::P100,
            _ => Self::P25,
        }
    }
}

/// Which fullscreen composition the view uses. Stored now; the Cover
/// rendering (art) lands in bead `pico-link-24wp.24` -- until then both
/// styles draw the text layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewStyle {
    #[default]
    Cover,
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
}

impl Default for NowPlayingSettings {
    fn default() -> Self {
        Self { home_block: true, idle_view: IdleViewDelay::default(), style: ViewStyle::default(), bright: ViewBright::default(), album_art: true }
    }
}

impl NowPlayingSettings {
    /// Packed layout: bit0 home block, bit1 album art, bit2 style (1 =
    /// Split), bits3-4 brightness, bits5-7 idle-view delay.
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_design() {
        let d = NowPlayingSettings::default();
        assert!(d.home_block && d.album_art);
        assert_eq!(d.idle_view, IdleViewDelay::Sec30);
        assert_eq!(d.style, ViewStyle::Cover);
        assert_eq!(d.bright.permille(), 250);
    }

    #[test]
    fn every_combination_round_trips() {
        for &idle_view in &IdleViewDelay::ALL {
            for &bright in &ViewBright::ALL {
                for &style in &ViewStyle::ALL {
                    for home_block in [false, true] {
                        for album_art in [false, true] {
                            let s = NowPlayingSettings { home_block, idle_view, style, bright, album_art };
                            assert_eq!(NowPlayingSettings::from_wire(s.to_wire()), s);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_default_packs_to_a_known_byte_and_a_bad_delay_falls_back_alone() {
        assert_eq!(NowPlayingSettings::default().to_wire(), 0b001_01_0_11);
        let bad = NowPlayingSettings::from_wire(0b111_10_1_01);
        assert_eq!(bad.idle_view, IdleViewDelay::Sec30);
        assert_eq!(bad.bright, ViewBright::P50);
        assert_eq!(bad.style, ViewStyle::Split);
        assert!(bad.home_block && !bad.album_art);
    }
}
