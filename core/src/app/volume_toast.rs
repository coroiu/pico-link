//! The volume toast's clock. Lives in `App`, not `BtModel`: only `App` reads
//! it, and Home's `volume_stepped_at` is a different rule (percent only) read
//! by a widget rebuilt from the model. They share `VOLUME_STEP_SHOWN_FOR`.
//!
//! Pure: every method takes the instant. `phase` is `Rest` for the whole hold
//! (no motion yet) and `None` outside it.

use core::time::Duration;

use crate::render::hero::VOLUME_STEP_SHOWN_FOR;
use crate::render::volume_toast::ToastPhase;
use crate::render::Instant;

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct VolumeToastClock {
    /// When the current toast first appeared; kept for the motion step.
    appeared_at: Option<Instant>,
    changed_at: Option<Instant>,
}

impl VolumeToastClock {
    /// The drawn body changed at `now`: start a toast, or restart the hold of
    /// a live one without a new appearance.
    pub(crate) fn note_change(&mut self, now: Instant) {
        if self.phase(now).is_none() {
            self.appeared_at = Some(now);
        }
        self.changed_at = Some(now);
    }

    fn ends_at(&self) -> Option<Instant> {
        self.changed_at.map(|at| at + VOLUME_STEP_SHOWN_FOR)
    }

    pub(crate) fn phase(&self, now: Instant) -> Option<ToastPhase> {
        let _ = self.appeared_at;
        self.ends_at().filter(|end| now < *end).map(|_| ToastPhase::Rest)
    }

    /// Time until the phase next changes, while a toast is live.
    pub(crate) fn next_boundary(&self, now: Instant) -> Option<Duration> {
        self.phase(now)?;
        self.ends_at().map(|end| end.saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        Instant::from_micros(ms * 1000)
    }

    #[test]
    fn rest_for_the_whole_hold_then_gone() {
        let mut c = VolumeToastClock::default();
        assert_eq!(c.phase(at(0)), None);
        c.note_change(at(100));
        for ms in [100, 133, 166, 1000, 1599] {
            assert_eq!(c.phase(at(ms)), Some(ToastPhase::Rest), "{ms}");
        }
        for ms in [1600, 1632, 5000] {
            assert_eq!(c.phase(at(ms)), None, "{ms}");
        }
    }

    #[test]
    fn repeat_resets_the_hold_without_a_new_appearance() {
        let mut c = VolumeToastClock::default();
        c.note_change(at(0));
        c.note_change(at(1400));
        assert_eq!(c.appeared_at, Some(at(0)));
        assert_eq!(c.phase(at(2899)), Some(ToastPhase::Rest));
        assert_eq!(c.phase(at(2900)), None);
        c.note_change(at(3000));
        assert_eq!(c.appeared_at, Some(at(3000)));
    }

    #[test]
    fn boundary_is_the_hold_end_and_absent_outside() {
        let mut c = VolumeToastClock::default();
        assert_eq!(c.next_boundary(at(0)), None);
        c.note_change(at(0));
        assert_eq!(c.next_boundary(at(400)), Some(Duration::from_millis(1100)));
        assert_eq!(c.next_boundary(at(1500)), None);
    }
}
