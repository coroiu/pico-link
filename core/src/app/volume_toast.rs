//! The volume toast's clock. Lives in `App`, not `BtModel`: only `App` reads
//! it, and Home's `volume_stepped_at` is a different rule (percent only) read
//! by a widget rebuilt from the model. They share `VOLUME_STEP_SHOWN_FOR`.
//!
//! Pure: every method takes the instant. `phase` is a function of the clock
//! alone (design 3.2): a late frame draws the position for its own time.

use core::time::Duration;

use crate::render::hero::VOLUME_STEP_SHOWN_FOR;
use crate::render::volume_toast::ToastPhase;
use crate::render::Instant;

/// One slide step. Two steps in, one out: the slide is 80 ms in and 40 ms out.
/// 40 ms is the cheapest interval that still reads as motion (25 fps for the
/// three positions) while a 24-row strip frame (about 8 ms render and blit)
/// takes a fifth of it, leaving the superloop and the audio path four fifths.
/// The loop stays awake 40 ms past the hold, far under the 150 ms budget.
pub(crate) const TOAST_STEP: Duration = Duration::from_millis(40);

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct VolumeToastClock {
    /// When the slide in started. A change during the exit moves it back so
    /// the pill re-enters from `Enter2`, the nearest position to where it is.
    appeared_at: Option<Instant>,
    changed_at: Option<Instant>,
}

impl VolumeToastClock {
    /// The drawn body changed at `now`: start a toast, or restart the hold of
    /// a live one without sliding again. During the exit the pill resumes
    /// from the `Enter2` position (no pop back to the top, no second slide).
    pub(crate) fn note_change(&mut self, now: Instant) {
        match self.phase(now) {
            None => self.appeared_at = Some(now),
            Some(ToastPhase::Exit1) => {
                let step = u64::try_from(TOAST_STEP.as_micros()).unwrap_or(u64::MAX);
                self.appeared_at = Some(Instant::from_micros(now.as_micros().saturating_sub(step)));
            }
            Some(_) => {}
        }
        self.changed_at = Some(now);
    }

    fn ends_at(&self) -> Option<Instant> {
        self.changed_at.map(|at| at + VOLUME_STEP_SHOWN_FOR)
    }

    pub(crate) fn phase(&self, now: Instant) -> Option<ToastPhase> {
        let end = self.ends_at()?;
        if now >= end + TOAST_STEP {
            return None;
        }
        if now >= end {
            return Some(ToastPhase::Exit1);
        }
        let age = now.saturating_duration_since(self.appeared_at?);
        Some(if age < TOAST_STEP {
            ToastPhase::Enter1
        } else if age < TOAST_STEP * 2 {
            ToastPhase::Enter2
        } else {
            ToastPhase::Rest
        })
    }

    /// Time until the phase next changes, while a toast is live.
    pub(crate) fn next_boundary(&self, now: Instant) -> Option<Duration> {
        self.phase(now)?;
        let end = self.ends_at()?;
        let appeared = self.appeared_at?;
        [appeared + TOAST_STEP, appeared + TOAST_STEP * 2, end, end + TOAST_STEP]
            .into_iter()
            .filter(|at| *at > now)
            .map(|at| at.saturating_duration_since(now))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        Instant::from_micros(ms * 1000)
    }

    use ToastPhase::{Enter1, Enter2, Exit1, Rest};

    fn clock_at_100() -> VolumeToastClock {
        let mut c = VolumeToastClock::default();
        assert_eq!(c.phase(at(0)), None);
        c.note_change(at(100));
        c
    }

    /// Design 5.1 table: hold is 1500 ms, step 40 ms.
    #[test]
    fn phase_table() {
        let c = clock_at_100();
        for (ms, want) in [
            (100, Some(Enter1)),
            (139, Some(Enter1)),
            (140, Some(Enter2)),
            (179, Some(Enter2)),
            (180, Some(Rest)),
            (1599, Some(Rest)),
            (1600, Some(Exit1)),
            (1639, Some(Exit1)),
            (1640, None),
            (5000, None),
        ] {
            assert_eq!(c.phase(at(ms)), want, "{ms}");
        }
    }

    #[test]
    fn a_late_first_frame_draws_its_own_time() {
        let c = clock_at_100();
        assert_eq!(c.phase(at(300)), Some(Rest));
        assert_eq!(c.phase(at(1620)), Some(Exit1));
        assert_eq!(c.phase(at(1700)), None);
    }

    #[test]
    fn repeat_during_enter_resets_the_hold_and_never_re_slides() {
        let mut c = clock_at_100();
        c.note_change(at(120));
        assert_eq!(c.phase(at(120)), Some(Enter1), "still the first step");
        assert_eq!(c.phase(at(140)), Some(Enter2), "the slide carries on, not restarted");
        assert_eq!(c.phase(at(180)), Some(Rest));
        assert_eq!(c.phase(at(1619)), Some(Rest), "hold ran from the repeat");
        assert_eq!(c.phase(at(1620)), Some(Exit1));
    }

    #[test]
    fn repeat_during_the_hold_resets_it_with_no_enter_phase() {
        let mut c = clock_at_100();
        c.note_change(at(1500));
        assert_eq!(c.phase(at(1500)), Some(Rest));
        assert_eq!(c.phase(at(2999)), Some(Rest));
        assert_eq!(c.phase(at(3000)), Some(Exit1));
        assert_eq!(c.phase(at(3040)), None);
    }

    #[test]
    fn a_change_during_exit_re_enters_from_enter2_then_rests() {
        let mut c = clock_at_100();
        assert_eq!(c.phase(at(1620)), Some(Exit1));
        c.note_change(at(1620));
        assert_eq!(c.phase(at(1620)), Some(Enter2), "no pop to rest, no restart from the top");
        assert_eq!(c.phase(at(1659)), Some(Enter2));
        assert_eq!(c.phase(at(1660)), Some(Rest));
        assert_eq!(c.phase(at(3119)), Some(Rest));
        assert_eq!(c.phase(at(3120)), Some(Exit1));
        assert_eq!(c.phase(at(3160)), None);
    }

    #[test]
    fn a_change_after_the_exit_is_a_fresh_appearance() {
        let mut c = clock_at_100();
        c.note_change(at(3000));
        assert_eq!(c.phase(at(3000)), Some(Enter1));
    }

    #[test]
    fn every_boundary_is_scheduled_once_and_the_loop_sleeps_after_the_exit() {
        let c = clock_at_100();
        let mut now = 100;
        let mut seen = alloc::vec::Vec::new();
        while let Some(d) = c.next_boundary(at(now)) {
            now += u64::try_from(d.as_millis()).unwrap();
            seen.push((now, c.phase(at(now))));
        }
        assert_eq!(seen, [(140, Some(Enter2)), (180, Some(Rest)), (1600, Some(Exit1)), (1640, None)]);
        assert_eq!(c.next_boundary(at(1640)), None);
        let awake = c.next_boundary(at(1600)).unwrap() + Duration::from_millis(0);
        assert!(awake <= Duration::from_millis(150), "past the hold the loop is awake at most one step");
    }
}
