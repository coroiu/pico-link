//! Hold-to-repeat for d-pad volume on Home's status face. The platform sends
//! a press as `NavIntent::Up`/`Down` and, every iteration, which of the two
//! is physically held; the timing lives here. No held report means no repeat,
//! so a lost release can never run the volume away.

/// Hold time before the first repeat.
pub const REPEAT_DELAY_US: u64 = 400_000;
/// Repeat interval for the first [`SLOW_REPEATS`] repeats.
pub const SLOW_INTERVAL_US: u64 = 100_000;
/// Repeat interval after that.
pub const FAST_INTERVAL_US: u64 = 50_000;
pub const SLOW_REPEATS: u32 = 10;

#[derive(Debug, Clone, Copy)]
struct Armed {
    step: i16,
    /// Stamped by the first tick after the press, whose clock is fresh.
    next_at_us: Option<u64>,
    repeats: u32,
}

#[derive(Debug, Default)]
pub(crate) struct VolumeHold {
    held: i16,
    armed: Option<Armed>,
}

impl VolumeHold {
    /// A press that changed the volume by `step` (+1 or -1).
    pub(crate) fn press(&mut self, step: i16) {
        self.armed = Some(Armed { step, next_at_us: None, repeats: 0 });
    }

    pub(crate) fn cancel(&mut self) {
        self.armed = None;
    }

    pub(crate) fn set_held(&mut self, up: bool, down: bool) {
        self.held = i16::from(up) - i16::from(down);
        if self.armed.is_some_and(|a| a.step != self.held) {
            self.armed = None;
        }
    }

    /// The step due at `now_us`, if any. At most one per call, so a stalled
    /// loop never bursts.
    pub(crate) fn tick(&mut self, now_us: u64) -> Option<i16> {
        let held = self.held;
        let armed = self.armed.as_mut().filter(|a| a.step == held)?;
        let Some(due) = armed.next_at_us else {
            armed.next_at_us = Some(now_us.saturating_add(REPEAT_DELAY_US));
            return None;
        };
        if now_us < due {
            return None;
        }
        armed.repeats = armed.repeats.saturating_add(1);
        let interval = if armed.repeats < SLOW_REPEATS { SLOW_INTERVAL_US } else { FAST_INTERVAL_US };
        armed.next_at_us = Some(now_us.saturating_add(interval));
        Some(armed.step)
    }
}
