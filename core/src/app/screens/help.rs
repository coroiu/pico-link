//! The words of every info page (bead `pico-link-sxgt`, design
//! `.planning/design/2026-12-15-info-button.md` section 6), as flash statics.
//! Written under the ux-copy rules; each fact is checked against the code in the
//! comment above its page. `help_tests.rs` pins every page to the height budget.
//!
//! One name per USB mode: Standard and Compatible. UAC2 and UAC1 appear only in
//! the USB audio page.

#![allow(clippy::cast_lossless)] // `u64::from` is not const.

use crate::audio::CushionPolicy;
use crate::render::{HelpBlock, HelpText};

/// The volume sentence for each USB mode. One definition, so the info page, the
/// picker footer and the confirm cannot drift apart.
macro_rules! volume_both_ways {
    () => {
        "Volume syncs both ways."
    };
}
macro_rules! volume_one_way {
    () => {
        "Volume syncs one way: source to headphones."
    };
}
pub(crate) const VOLUME_BOTH_WAYS: &str = volume_both_ways!();
pub(crate) const VOLUME_ONE_WAY: &str = volume_one_way!();
const STANDARD_MEANING: &str = concat!("For computers. ", volume_both_ways!());
const COMPATIBLE_MEANING: &str = concat!("For game consoles and older devices. ", volume_one_way!());
// 96 kHz audio (bead `pico-link-f1rf.16.4`, copy: `2026-12-17-hires-toggle-copy.md` with the copy-editor's
// COPY DECISIONS on `pico-link-f1rf.16`). A separate switch, not a class. Facts: with the ring at 96 kHz an
// LDAC sink that takes 96 kHz gets it, every other sink is decimated to 48 kHz (a2dp.c rate path).
/// The picker footer while the 96 kHz row is focused.
const TOGGLE_NOTE: &str = "Only helps with 96 kHz music. Headphones that can't play 96 kHz get 48 kHz.";
const TOGGLE_INFO: &str = "Offers 96 kHz to your computer in both modes. The computer picks 48 or 96 kHz. Only helps with 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz.";
/// The 96 kHz row's label and the info block's heading.
pub(crate) const TOGGLE_LABEL: &str = "96 kHz audio";
/// The confirm bodies and headlines (the headline is the short form: the full one is 175 px against 158).
pub(crate) const TOGGLE_CONFIRM_ON_BODY: &str = "Only helps with 96 kHz music. It turns off again if it fails.";
pub(crate) const TOGGLE_CONFIRM_OFF_BODY: &str = "Audio stops while the dongle restarts.";
pub(crate) const TOGGLE_CONFIRM_ON_HEADLINE: &str = "Turn on 96 kHz?";
pub(crate) const TOGGLE_CONFIRM_OFF_HEADLINE: &str = "Turn off 96 kHz?";
/// The revert notice's body when the 96 kHz setting was the change (GET_INFO `usb_hires` bit 4).
pub(crate) const TOGGLE_REVERT_BODY: &str = "96 kHz audio didn't work after two tries. It's off again.";

/// The USB audio picker option keys: the class number (1 = Compatible/UAC1,
/// 2 = Standard/UAC2).
const KEY_COMPATIBLE: u64 = 1;
const KEY_STANDARD: u64 = 2;
/// The 96 kHz row's picker key (not a class number).
pub(crate) const KEY_TOGGLE: u64 = 100;

/// What the USB audio picker shows under its rows for the focused mode.
pub(crate) const fn usb_mode_note(key: u64) -> Option<&'static str> {
    match key {
        KEY_COMPATIBLE => Some(COMPATIBLE_MEANING),
        KEY_STANDARD => Some(STANDARD_MEANING),
        KEY_TOGGLE => Some(TOGGLE_NOTE),
        _ => None,
    }
}

// Facts: mode meanings are Andreas's (bead comment 2026-12-15); Compatible is
// one-way by his 53wk.9 decision; both modes are 48 kHz 16-bit stereo today.
// Windows is untested for Standard's two-way sync (verified on a Mac only).
pub(crate) static USB_AUDIO: HelpText = HelpText {
    title: "USB audio",
    blocks: &[
        HelpBlock::options(&[KEY_STANDARD], "Standard (UAC2)", STANDARD_MEANING),
        HelpBlock::options(&[KEY_COMPATIBLE], "Compatible (UAC1)", COMPATIBLE_MEANING),
    ],
};

/// The USB audio page for an image that has the 96 kHz setting: three blocks, the
/// page scrolls.
pub(crate) static USB_AUDIO_96K: HelpText = HelpText {
    title: "USB audio",
    blocks: &[
        HelpBlock::options(&[KEY_STANDARD], "Standard (UAC2)", STANDARD_MEANING),
        HelpBlock::options(&[KEY_COMPATIBLE], "Compatible (UAC1)", COMPATIBLE_MEANING),
        HelpBlock::options(&[KEY_TOGGLE], TOGGLE_LABEL, TOGGLE_INFO),
    ],
};

// Facts (design `2026-12-16-usb-audio-hide-when-disconnected.md`): the card goes
// `HIDE_AFTER` 30 s after the link leaves CONNECTED and returns on connect; the
// swap is a USB re-enumeration, so a playing app may move to the computer's
// speakers and Windows may play its device sounds (proof items of gate G).
pub(crate) static USB_HIDE: HelpText = HelpText {
    title: "Hide USB audio",
    blocks: &[
        HelpBlock::text("Removes Pico Link from the computer's sound devices 30 seconds after the last headphones disconnect. It comes back when headphones connect."),
        HelpBlock::text("Apps playing sound may switch to the computer's speakers. Windows may play a sound."),
    ],
};

// Bead `pico-link-l838.22.5` (UX spec sec 2): what the row switches and the one worry before
// switching it Off (do I lose my phones).
pub(crate) static PHONE_CONTROL: HelpText = HelpText {
    title: "Phone control",
    blocks: &[
        HelpBlock::text("Lets a phone control Pico Link over Bluetooth with the web companion."),
        HelpBlock::text("To add a phone, start pairing on it. Choose Allow here when asked."),
        HelpBlock::text("Paired phones stay paired while it is off."),
    ],
};

pub(crate) static BUFFER: HelpText = HelpText {
    title: "Buffer",
    blocks: &[
        HelpBlock::options(&[CushionPolicy::Low.to_wire() as u64], "Low latency", "Keeps the audio delay short. Best for calls."),
        HelpBlock::options(&[CushionPolicy::Stable.to_wire() as u64], "Stable", "Allows more delay, so a short stall is less likely to cause a skip."),
        HelpBlock::text("Applies to all headphones."),
    ],
};

pub(crate) static LDAC_MIN: HelpText = HelpText {
    title: "LDAC minimum",
    blocks: &[
        HelpBlock::text("Sets the lowest rate Adaptive quality can drop to. A fixed quality ignores it."),
        HelpBlock::text("The default is 330 kbps. 246 and 198 kbps are untested."),
    ],
};

// Fact: the notices are the eight fault keys; "Air congested" shows as
// "Busy airwaves" (`FaultKey::name`). They appear on Home only while this is on.
pub(crate) static SHOW_ALERTS: HelpText = HelpText {
    title: "Show alerts",
    blocks: &[HelpBlock::text("Shows a message on Home when audio has a problem, such as busy airwaves.")],
};

// Facts: the screensaver starts after the timeout with no input, only while
// Home is up (`IdlePolicy::tick`); the knob and buttons both count as input. The
// type for the current link state decides (`IdlePolicy::face`).
pub(crate) static SCREENSAVER: HelpText = HelpText {
    title: "Screensaver",
    blocks: &[HelpBlock::text("Changes the screen after Home sits untouched for a while. You can pick a different look for when headphones are connected.")],
};

pub(crate) static STARTS_AFTER: HelpText = HelpText {
    title: "Starts after",
    blocks: &[HelpBlock::text("How long Home sits untouched before the screensaver starts.")],
};

// Facts: `SaverBright::AUTO_DIM_PERCENT` 10 and `AUTO_AURORA_PERCENT` 30, both
// a share of the Settings Brightness level.
pub(crate) static SAVER_BRIGHTNESS: HelpText = HelpText {
    title: "Brightness",
    blocks: &[HelpBlock::text("The screensaver's brightness, as a share of Brightness. Auto is 10% for Dim and 30% for Aurora.")],
};

// Facts: Black is `ScreensaverMode::Off` (backlight off, render skipped); Dim is
// `DIM_BACKLIGHT_PERMILLE` 100 at Auto; Aurora is the animated ground.
pub(crate) static SAVER_DISCONNECTED: HelpText = HelpText {
    title: "Disconnected",
    blocks: &[
        HelpBlock::text("The screensaver while no headphones are connected."),
        HelpBlock::text("Black turns the screen off, but muted or at volume 0 it stays dim. Dim keeps it readable at low brightness. Aurora shows slow-moving colours on panels that support it."),
    ],
};

pub(crate) static SAVER_CONNECTED: HelpText = HelpText {
    title: "Connected",
    blocks: &[
        HelpBlock::text("The screensaver while headphones are connected."),
        HelpBlock::text("Black turns the screen off, but muted or at volume 0 it stays dim. Dim keeps it readable at low brightness. Aurora shows slow-moving colours on panels that support it."),
    ],
};

// Facts: the helper app is macOS only and reads any player through MediaRemote,
// falling back to Spotify and Music (`helper/src/macos/mod.rs`).
pub(crate) static NOW_PLAYING: HelpText = HelpText {
    title: "Now playing",
    blocks: &[HelpBlock::text("Shows the song playing on your Mac, with album art. Needs the Pico Link helper app running on that Mac.")],
};

pub(crate) static VIEW_STYLE: HelpText = HelpText {
    title: "View style",
    blocks: &[
        HelpBlock::text_head("Cover", "Album art fills the screen, with the song details over it."),
        HelpBlock::text_head("Split", "Album art in a framed tile, with the song details beside or below it."),
    ],
};

pub(crate) static HOME_ROW: HelpText = HelpText { title: "Home row", blocks: &[HelpBlock::text("Shows the playing song on Home.")] };

pub(crate) static IDLE_VIEW: HelpText = HelpText {
    title: "Idle view",
    blocks: &[HelpBlock::text("Switches to the now-playing view after Home sits untouched for this long.")],
};

pub(crate) static VIEW_BRIGHTNESS: HelpText = HelpText {
    title: "View brightness",
    blocks: &[HelpBlock::text("The brightness of the now-playing view, as a share of Brightness.")],
};

// Fact: the meter is drawn by the Cover and Split layouts, from the output
// level taken before the headphone volume.
pub(crate) static LEVEL_METER: HelpText = HelpText {
    title: "Level meter",
    blocks: &[HelpBlock::text("Shows left and right audio levels on the album art views. Levels are measured before the headphone volume.")],
};

// Fact: `IdleBar` holds the live codec, volume, battery and link.
pub(crate) static STATUS_BAR: HelpText = HelpText {
    title: "Status bar",
    blocks: &[HelpBlock::text("Shows the codec, volume and link status along the top of the now-playing view.")],
};

pub(crate) static HELPER: HelpText = HelpText {
    title: "Helper",
    blocks: &[HelpBlock::text("Helper is the Mac running the Pico Link helper app. Last seen is when it last checked in.")],
};

pub(crate) static BUFFERED_FRAME: HelpText = HelpText {
    title: "Buffered frame",
    blocks: &[HelpBlock::text("For testing. Draws each frame in memory, then sends it to the screen at once. Goes back to Off after a restart.")],
};

// Fact: Automatic walks `CODEC_PREFERENCE` (LDAC, aptX HD, aptX, SBC) and takes
// the first one the headphones offer.
pub(crate) static CODEC: HelpText = HelpText {
    title: "Codec",
    blocks: &[HelpBlock::text("The audio format sent to these headphones. Automatic tries LDAC, aptX HD, aptX, then SBC, and uses the first one they support.")],
};

/// LDAC quality picker keys: 101 to 103 are the fixed rates, 104 is Adaptive.
pub(crate) static QUALITY: HelpText = HelpText {
    title: "Quality",
    blocks: &[
        HelpBlock::options(&[104], "Adaptive", "Plays the best rate the connection allows. It steps down instead of skipping."),
        HelpBlock::options(&[101, 102, 103], "Fixed rates", "990 kbps sounds best but may skip in busy places. 330 kbps skips the least."),
    ],
};

pub(crate) static EFFECT: HelpText = HelpText {
    title: "Effect",
    blocks: &[HelpBlock::text("The effect used with these headphones. You edit effects in the Effects menu.")],
};

pub(crate) static USB_IN: HelpText = HelpText { title: "USB in", blocks: &[HelpBlock::text("The format of the audio coming in over USB.")] };

// Facts: the headphones' LDAC capability byte (a2dp.c) says whether they take 96 kHz; the stream only runs at
// 96 kHz when the 96 kHz audio setting is on (f1rf.16), everything else gets 48 kHz through the decimator.
pub(crate) static MAX_SAMPLE_RATE: HelpText = HelpText {
    title: "Max sample rate",
    blocks: &[HelpBlock::text("The highest sample rate these headphones accept. They get 96 kHz only when 96 kHz audio is on.")],
};

pub(crate) static A2DP: HelpText = HelpText {
    title: "A2DP",
    blocks: &[HelpBlock::text("The Bluetooth audio connection. Streaming means audio is going to the headphones.")],
};

/// Every page that fits one screen, for the fit test. `USB_AUDIO_96K` is
/// longer on purpose (it scrolls) and has its own pinned test.
#[cfg(test)]
pub(crate) static ALL: &[&HelpText] = &[
    &USB_AUDIO,
    &MAX_SAMPLE_RATE,
    &USB_HIDE,
    &PHONE_CONTROL,
    &BUFFER,
    &LDAC_MIN,
    &SHOW_ALERTS,
    &SCREENSAVER,
    &STARTS_AFTER,
    &SAVER_BRIGHTNESS,
    &SAVER_DISCONNECTED,
    &SAVER_CONNECTED,
    &NOW_PLAYING,
    &VIEW_STYLE,
    &HOME_ROW,
    &IDLE_VIEW,
    &VIEW_BRIGHTNESS,
    &LEVEL_METER,
    &STATUS_BAR,
    &HELPER,
    &BUFFERED_FRAME,
    &CODEC,
    &QUALITY,
    &EFFECT,
    &USB_IN,
    &A2DP,
];
