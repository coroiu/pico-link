//! `--xfade push|scale [PERIOD_MS] [--xfade-steps N]`: plays the Cover art
//! transition (bead `pico-link-u4vc.5`, P1b) between two synthetic covers
//! straight from `art_xfade::transition_step` + `compose_rows666`, with no App
//! state machine. Step `k` of `N` is shown for `PERIOD_MS` (default 45), the
//! rate the device is predicted to manage (39 / 45 / 55 ms). Only the art clip
//! is drawn: no title, bar or meter, those are the App's.

use pico_link_core::render::art_layer::{ArtPixels, ArtPlacement};
use pico_link_core::render::art_xfade::{compose_rows666, transition_step, DstRect, Variant, XfadeFrame, XfadeLayer};
use pico_link_core::render::idle_view::{IdleArt, IdleLayout, IdleViewContent, LevelMeter};

/// The flat ground behind both layers, as the Cover field's dark floor.
const GROUND: [u8; 3] = [6, 6, 8];

/// What to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XfadePreview {
    pub variant: Variant,
    /// Milliseconds each step is on screen.
    pub period_ms: u32,
    pub steps: u32,
}

impl XfadePreview {
    /// `None` without `--xfade`.
    ///
    /// # Errors
    ///
    /// Returns a message for an unknown variant, a bad period or bad steps.
    pub fn from_args(args: &[String]) -> Result<Option<Self>, String> {
        let Some(i) = args.iter().position(|a| a == "--xfade") else { return Ok(None) };
        let variant = match args.get(i + 1).map(String::as_str) {
            Some("push") => Variant::Push,
            Some("scale") => Variant::Scale,
            other => return Err(format!("--xfade takes push or scale, got {other:?}")),
        };
        let period_ms = match args.get(i + 2).filter(|a| !a.starts_with("--")) {
            None => 45,
            Some(s) => s.parse::<u32>().ok().filter(|p| (1..=2000).contains(p)).ok_or_else(|| format!("--xfade PERIOD_MS takes 1..=2000, got {s:?}"))?,
        };
        let steps = match args.iter().position(|a| a == "--xfade-steps") {
            None => 8,
            Some(j) => args.get(j + 1).and_then(|s| s.parse::<u32>().ok()).filter(|n| (1..=64).contains(n)).ok_or("--xfade-steps takes 1..=64")?,
        };
        Ok(Some(Self { variant, period_ms, steps }))
    }

    /// The Cover placement on a `width`x`height` panel.
    fn placement(width: u32, height: u32) -> ArtPlacement {
        let view = IdleViewContent {
            layout: IdleLayout::Cover,
            track_id: 0,
            title: String::new(),
            artist: None,
            playing: true,
            muted: false,
            progress: None,
            art666: true,
            meter: LevelMeter::Off,
            bar: None,
            codec: None,
            toast: None,
            mic_live: false,
        };
        let px = vec![0u8; (width * height * 3) as usize];
        let art = IdleArt { pixels: ArtPixels::Rgb888(&px), w: u16::try_from(width).expect("u16"), h: u16::try_from(height).expect("u16"), generation: 0 };
        view.art_layer(width, height, Some(&art)).expect("cover layer").placement()
    }

    /// The two covers, whole-panel sized, and the placement to compose them in.
    #[must_use]
    pub fn scene(width: u32, height: u32) -> Scene {
        let placement = Self::placement(width, height);
        Scene { placement, covers: [cover(width, height, 0), cover(width, height, 1)], width, height }
    }
}

/// Two covers and where they go.
pub struct Scene {
    placement: ArtPlacement,
    covers: [Vec<u8>; 2],
    width: u32,
    height: u32,
}

impl Scene {
    /// Frame `k` of the transition from cover `from` to the other, as 666 rows
    /// (`width` x `height`, 3 bytes per pixel).
    ///
    /// # Panics
    ///
    /// Panics if the kernel refuses the frame, which the fixed scene never provokes.
    #[must_use]
    pub fn frame(&self, preview: XfadePreview, from: usize, k: u32) -> Vec<u8> {
        let (old, new) = (&self.covers[from & 1], &self.covers[(from + 1) & 1]);
        let clip = DstRect { x: 0, y: 0, w: self.width, h: self.height };
        let s = transition_step(preview.variant, k, preview.steps, clip);
        let wh = (self.width, self.height);
        let f = XfadeFrame { placement: self.placement, ground: GROUND, layers: [layer(old, wh, s.old), layer(new, wh, s.new)], panel_w: self.width };
        let mut out = vec![0u8; (3 * self.width * self.height) as usize];
        assert_eq!(compose_rows666(&f, 0, self.height, &mut out), out.len(), "kernel refused the frame");
        out
    }

    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

fn layer(px: &[u8], (w, h): (u32, u32), (dst, alpha): (DstRect, u16)) -> Option<XfadeLayer<'_>> {
    XfadeLayer::new(ArtPixels::Rgb888(px), w, h, dst, alpha)
}

/// Synthetic cover `which`: 0 is a warm diagonal wash with a bold ring and a
/// marker bar; 1 is a cool wash with a ring, a cross and stripes. Features
/// with hard edges so motion and scaling are easy to judge by eye.
fn cover(w: u32, h: u32, which: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 3) as usize);
    let (cx, cy) = (i64::from(w) / 2, i64::from(h) / 2);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x * 255 / w, y * 255 / h);
            let (dx, dy) = (i64::from(x) - cx, i64::from(y) - cy);
            let d2 = dx * dx + dy * dy;
            let r = i64::from(h) / 3;
            let ring = d2 > (r - 6) * (r - 6) && d2 < (r + 6) * (r + 6);
            let mut px = if which == 0 { [fx, 200 - fy / 2, 40 + fy / 3] } else { [30 + fy / 3, fy, 255 - fx] };
            if which == 0 && y > h * 3 / 4 && y < h * 3 / 4 + 14 {
                px = [250, 250, 250];
            }
            if which == 1 && (dx.abs() < 4 || dy.abs() < 4 || (x / 12) % 2 == 0 && y < h / 8) {
                px = [250, 230, 40];
            }
            if ring {
                px = [255, 255, 255];
            }
            v.extend(px.map(|c| u8::try_from(c.min(255)).expect("clamped")));
        }
    }
    v
}
