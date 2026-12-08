//! `--art-preview`: one frame with synthetic album art, presented the way the
//! panel would show it: the idle now-playing view, or a menu screen over the
//! art's field. The shared run loop neither enters the idle view nor holds art
//! (the firmware does both), so this is how the desktop sees art, with and
//! without the 18-bit capability, for comparison.

use pico_link_core::app::now_playing::{MSG_HELLO, MSG_STATE, MSG_TRACK, NP_PROTO};
use pico_link_core::render::art_layer::ArtPixels;
use pico_link_core::render::idle_view::IdleArt;
use pico_link_core::platform::FrameBuffer565;
use pico_link_core::{App, NavIntent, NowPlayingSettings, ViewStyle};

/// Rows composed per call, as the firmware's strips.
const STRIP_ROWS: u32 = 8;

/// The screen the art is shown on or behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewScreen {
    /// The idle now-playing view in this style.
    Idle(ViewStyle),
    Home,
    Menu,
    Devices,
    Settings,
}

impl PreviewScreen {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "cover" => Self::Idle(ViewStyle::Cover),
            "split" => Self::Idle(ViewStyle::Split),
            "home" => Self::Home,
            "menu" => Self::Menu,
            "devices" => Self::Devices,
            "settings" => Self::Settings,
            _ => return None,
        })
    }

    /// The input that reaches this screen from boot.
    fn path(self) -> Vec<NavIntent> {
        match self {
            Self::Idle(_) | Self::Home => Vec::new(),
            Self::Menu => vec![NavIntent::ShortcutY],
            Self::Devices => vec![NavIntent::Select],
            Self::Settings => vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select],
        }
    }
}

/// What to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtPreview {
    pub screen: PreviewScreen,
    /// The panel takes 18-bit art (`PL_PANEL_CAP_ART666` on the device).
    pub art666: bool,
}

/// The frame to present.
pub enum PreviewFrame {
    /// The framebuffer is complete by itself.
    Rgb565(FrameBuffer565),
    /// Composed rows: R, G, B per pixel, six significant bits in D7..D2.
    Rgb888 { width: u32, height: u32, pixels: Vec<u8> },
}

impl ArtPreview {
    /// `--art-preview cover|split|home|menu|devices|settings`, plus `--art666`. `None` without the first.
    ///
    /// # Errors
    ///
    /// Returns a message for a missing or unknown screen, or `--art666` alone.
    pub fn from_args(args: &[String]) -> Result<Option<Self>, String> {
        let art666 = args.iter().any(|a| a == "--art666");
        let Some(i) = args.iter().position(|a| a == "--art-preview") else {
            return if art666 { Err("--art666 needs --art-preview".to_string()) } else { Ok(None) };
        };
        let name = args.get(i + 1).map(String::as_str);
        let screen = name
            .and_then(PreviewScreen::from_name)
            .ok_or_else(|| format!("--art-preview takes cover, split, home, menu, devices or settings, got {name:?}"))?;
        Ok(Some(Self { screen, art666 }))
    }

    /// Renders the preview on a `width`x`height` panel.
    ///
    /// # Panics
    ///
    /// Panics if the built-in now-playing messages are rejected by core, or the
    /// panel is smaller than 240x240.
    #[must_use]
    pub fn render(self, width: u32, height: u32) -> PreviewFrame {
        let mut app = App::new(width, height);
        feed_track(&mut app);
        app.handle_input(self.screen.path());
        let style = if let PreviewScreen::Idle(style) = self.screen {
            app.set_idle_view(true);
            style
        } else {
            ViewStyle::Cover
        };
        app.set_now_playing_settings(NowPlayingSettings { style, ..NowPlayingSettings::default() });
        app.set_np_art_capable(true);
        app.set_panel_art666(self.art666);

        let wanted = app.idle_art_wanted().expect("panel at least 240x240");
        let (aw, ah) = (u32::from(wanted.w), u32::from(wanted.h));
        let pixels = synthetic_art(aw, ah);
        let art = IdleArt {
            pixels: ArtPixels::Rgb888(&pixels),
            w: u16::try_from(aw).expect("panel fits u16"),
            h: u16::try_from(ah).expect("panel fits u16"),
            generation: 1,
        };

        let mut framebuffer = FrameBuffer565::new(width, height);
        framebuffer.as_raw_u16_mut().copy_from_slice(app.render_with_art(Some(art)).as_raw_u16());
        if app.composed_rows().is_none() {
            return PreviewFrame::Rgb565(framebuffer);
        }
        let stride = width as usize * 3;
        let mut out = vec![0u8; stride * height as usize];
        for (i, strip) in out.chunks_mut(stride * STRIP_ROWS as usize).enumerate() {
            let rows = u32::try_from(strip.len() / stride).expect("strip rows");
            let y = u32::try_from(i).expect("strip index") * STRIP_ROWS;
            assert_eq!(app.compose_rows666(Some(art), y, rows, strip), strip.len());
        }
        PreviewFrame::Rgb888 { width, height, pixels: out }
    }
}

/// A smooth diagonal wash with a pale lower right: gradients show banding and
/// dither, the pale area tests the text band. Deterministic, never a real cover.
fn synthetic_art(w: u32, h: u32) -> Vec<u8> {
    let channel = |v: u32| u8::try_from(v.min(255)).expect("clamped");
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x * 255 / w, y * 255 / h)))
        .flat_map(|(fx, fy)| [channel(fx), channel(255 - fy), channel((fx + fy) / 2)])
        .collect()
}

fn feed_track(app: &mut App) {
    let put = |msg: u8, body: &[u8]| {
        let mut v = vec![NP_PROTO, msg];
        v.extend_from_slice(&u16::try_from(body.len()).expect("short body").to_le_bytes());
        v.extend_from_slice(body);
        v
    };
    let text = |s: &str| {
        let mut v = vec![u8::try_from(s.len()).expect("short string")];
        v.extend_from_slice(s.as_bytes());
        v
    };
    let mut hello = 7u32.to_le_bytes().to_vec();
    hello.extend(text("Mac"));
    let mut track = 1u32.to_le_bytes().to_vec();
    track.push(0);
    track.extend(text("Everything In Its Right Place"));
    track.extend(text("Radiohead"));
    let mut state = 1u32.to_le_bytes().to_vec();
    state.push(2); // playing
    state.extend(1000u16.to_le_bytes());
    state.extend(83_000u32.to_le_bytes());
    state.extend(255_000u32.to_le_bytes());
    app.with_now_playing(|np, now| {
        for message in [put(MSG_HELLO, &hello), put(MSG_TRACK, &track), put(MSG_STATE, &state)] {
            np.put(&message, now).expect("well-formed now-playing message");
        }
    });
}
