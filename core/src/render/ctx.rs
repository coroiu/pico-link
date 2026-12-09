//! Frame-scoped facts every widget may read while drawing.
//!
//! `RenderCtx` is sampled **once per frame** by `App::render` and threaded
//! through the entire render call (`measure`, `render`,
//! `chrome_contribution`), so every widget and the chrome observe the SAME
//! instant. A pull-based clock (each widget calling `Clock::now()` on its
//! own) cannot promise that, and the tearing that results is exactly what
//! this type exists to prevent.
//!
//! See `.planning/decisions/2026-08-31-render-ctx-frame-scoped-clock.md` for
//! the full design and the alternatives it rejects (a `Clock` trait object,
//! time folded into the model, an `Rc<Cell<Instant>>` mailbox). The seam
//! choice is settled there — this module is the implementation, not a place
//! to re-litigate it.

use core::time::Duration;

use crate::platform::Instant;

use super::volume_toast::VolumeToast;
use super::widget::VolumeChrome;

/// Frame-scoped facts every widget may read while drawing.
///
/// `Copy`, a few bytes, no heap — cheap enough to pass by value everywhere.
/// `#[non_exhaustive]` plus a constructor and accessors so the next
/// frame-scoped fact (dim state, a reduce-motion setting, a frame counter)
/// is an additive field, not another break of every widget signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderCtx {
    now: Instant,
    mic_live: bool,
    volume_toast: Option<VolumeToast>,
    silenced: Option<VolumeChrome>,
}

impl RenderCtx {
    /// Builds a `RenderCtx` for a frame rendered at `now`.
    #[must_use]
    pub const fn at(now: Instant) -> Self {
        Self { now, mic_live: false, volume_toast: None, silenced: None }
    }

    /// An app-wide chrome fact: the title bar of every screen draws the MIC
    /// chip while the headset microphone is live.
    #[must_use]
    pub const fn with_mic_live(self, mic_live: bool) -> Self {
        Self { mic_live, ..self }
    }

    /// An app-wide chrome fact: the volume toast to draw in the status strip,
    /// if one is live. Carried only; nothing draws or keys on it yet.
    #[must_use]
    pub const fn with_volume_toast(self, volume_toast: Option<VolumeToast>) -> Self {
        Self { volume_toast, ..self }
    }

    /// Chrome only: no widget may read this.
    #[must_use]
    #[allow(dead_code)]
    pub(in crate::render) const fn volume_toast(&self) -> Option<VolumeToast> {
        self.volume_toast
    }

    /// An app-wide chrome fact: the output is silenced (muted, or volume 0), so
    /// a navigator screen's status line shows the amber `MUTE` / `0` (D5).
    /// `None` while the volume is audible or unknown.
    #[must_use]
    pub const fn with_silenced(self, silenced: Option<VolumeChrome>) -> Self {
        Self { silenced, ..self }
    }

    /// Chrome only: no widget may read this.
    #[must_use]
    pub(in crate::render) const fn silenced(&self) -> Option<VolumeChrome> {
        self.silenced
    }

    #[must_use]
    pub const fn mic_live(&self) -> bool {
        self.mic_live
    }

    /// The instant this frame is being rendered at.
    #[must_use]
    pub const fn now(&self) -> Instant {
        self.now
    }

    /// The elapsed [`Duration`] between this frame's instant and `earlier`,
    /// saturating to [`Duration::ZERO`] rather than underflowing if
    /// `earlier` is actually later than `self.now()` -- see
    /// [`Instant::saturating_duration_since`].
    #[must_use]
    pub const fn elapsed_since(&self, earlier: Instant) -> Duration {
        self.now.saturating_duration_since(earlier)
    }
}

#[cfg(test)]
mod tests {
    use super::RenderCtx;
    use crate::platform::Instant;
    use core::time::Duration;

    #[test]
    fn at_and_now_round_trip() {
        let now = Instant::from_micros(1_000);
        let ctx = RenderCtx::at(now);
        assert_eq!(ctx.now(), now);
    }

    #[test]
    fn elapsed_since_computes_forward_span() {
        let earlier = Instant::from_micros(1_000);
        let now = Instant::from_micros(1_500);
        let ctx = RenderCtx::at(now);
        assert_eq!(ctx.elapsed_since(earlier), Duration::from_micros(500));
    }

    #[test]
    fn elapsed_since_saturates_when_earlier_is_actually_later() {
        let earlier = Instant::from_micros(2_000);
        let now = Instant::from_micros(1_000);
        let ctx = RenderCtx::at(now);
        assert_eq!(ctx.elapsed_since(earlier), Duration::ZERO);
    }

    #[test]
    fn elapsed_since_same_instant_is_zero() {
        let now = Instant::from_micros(42);
        let ctx = RenderCtx::at(now);
        assert_eq!(ctx.elapsed_since(now), Duration::ZERO);
    }
}
