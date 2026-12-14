//! Runs a (possibly slow) [`Source`] on its own thread so the sync engine's
//! heartbeat never waits for it (bead pico-link-ytto). A perl `get` with
//! artwork (up to 5 s) or an osascript + curl art fetch (up to 8 s) used to
//! run inside `poll()` on the engine thread, starving the 1 Hz STATE past the
//! device's 3 s lease: the device dropped the card and everything was
//! announced again. Now `poll()` returns instantly with the latest snapshot,
//! its position advanced by the time since the source last produced news.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::source::{Playback, Snapshot, Source};

/// Slowest legitimate poll is the 8 s osascript + curl art fetch; a worker
/// whose last completed poll is older than this is hung, not slow (8 s plus
/// 7 s of slack for a loaded machine). `poll()` then reports nothing so the
/// engine's debounce clears the card instead of heartbeating stale data.
pub const STALE_AFTER: Duration = Duration::from_secs(15);
/// A dead (panicked) worker is reported as nothing immediately; this long
/// after the death the fatal hook fires. Above `CLEAR_GRACE` (5 s) so the
/// engine has sent CLEAR to the device before the process goes away.
pub const FATAL_AFTER: Duration = Duration::from_secs(7);

struct Latest {
    /// `None` until the first poll finished; `Some(None)` = source says nothing.
    snap: Option<Option<Snapshot>>,
    /// When the snapshot content last changed (the position is as of then).
    changed_at: Instant,
    /// When the last poll finished (changed or not): the liveness signal.
    completed_at: Option<Instant>,
    /// The worker panicked (message, when): it will never poll again.
    dead: Option<(String, Instant)>,
}

pub struct BackgroundSource {
    shared: Arc<Mutex<Latest>>,
    stop: Arc<AtomicBool>,
    stale_after: Duration,
    fatal_after: Duration,
    fatal: Box<dyn FnMut(&str)>,
    fatal_fired: bool,
}

fn payload(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "non-string panic payload".to_owned())
}

/// What the process does when the worker is dead: log and exit non-zero so
/// launchd / brew services restarts the helper.
fn exit_process(msg: &str) {
    eprintln!("helper: {msg}; exiting so the service manager restarts it");
    std::process::exit(70);
}

impl BackgroundSource {
    /// `make` runs on the worker thread (the source need not be `Send`);
    /// the worker polls it every `every`, however long each poll takes.
    pub fn spawn<S: Source + 'static>(make: impl FnOnce() -> S + Send + 'static, every: Duration) -> Self {
        Self::spawn_with(make, every, STALE_AFTER, FATAL_AFTER, Box::new(exit_process))
    }

    /// As `spawn`, with explicit bounds and the hook called (once, from
    /// `poll()`) when the worker has been dead for `fatal_after`.
    pub fn spawn_with<S: Source + 'static>(make: impl FnOnce() -> S + Send + 'static, every: Duration, stale_after: Duration, fatal_after: Duration, fatal: Box<dyn FnMut(&str)>) -> Self {
        let shared = Arc::new(Mutex::new(Latest { snap: None, changed_at: Instant::now(), completed_at: None, dead: None }));
        let stop = Arc::new(AtomicBool::new(false));
        let (sh, st) = (shared.clone(), stop.clone());
        std::thread::spawn(move || {
            let die = |what: &str, p: &(dyn std::any::Any + Send)| {
                let msg = format!("{what} panicked: {}", payload(p));
                eprintln!("helper: now-playing worker {msg}");
                if let Ok(mut l) = sh.lock() {
                    l.dead = Some((msg, Instant::now()));
                }
            };
            let mut src = match catch_unwind(AssertUnwindSafe(make)) {
                Ok(s) => s,
                Err(p) => return die("source construction", p.as_ref()),
            };
            while !st.load(Ordering::Relaxed) {
                let s = match catch_unwind(AssertUnwindSafe(|| src.poll())) {
                    Ok(s) => s,
                    Err(p) => return die("poll", p.as_ref()),
                };
                if let Ok(mut l) = sh.lock() {
                    l.completed_at = Some(Instant::now());
                    // A cached repeat of the same snapshot must not refresh the
                    // timestamp, or its stale position would look fresh.
                    if l.snap.as_ref() != Some(&s) {
                        l.changed_at = Instant::now();
                        l.snap = Some(s);
                    }
                }
                std::thread::sleep(every);
            }
        });
        Self { shared, stop, stale_after, fatal_after, fatal, fatal_fired: false }
    }
}

impl Drop for BackgroundSource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Source for BackgroundSource {
    fn poll(&mut self) -> Option<Snapshot> {
        let l = self.shared.lock().ok()?;
        if let Some((msg, at)) = &l.dead {
            if !self.fatal_fired && at.elapsed() >= self.fatal_after {
                self.fatal_fired = true;
                (self.fatal)(msg);
            }
            return None;
        }
        if l.completed_at.is_none_or(|c| c.elapsed() > self.stale_after) {
            return None;
        }
        let mut s = l.snap.clone()??;
        if s.playback == Playback::Playing {
            if let Some(p) = s.position_ms {
                let dt = l.changed_at.elapsed().as_millis() * u128::from(s.rate_permille) / 1000;
                let mut pos = u128::from(p) + dt;
                if let Some(d) = s.track.duration_ms.filter(|&d| d > 0) {
                    pos = pos.min(u128::from(d));
                }
                s.position_ms = Some(u32::try_from(pos).unwrap_or(u32::MAX));
            }
        }
        Some(s)
    }
}

/// Turns the worker's start-up channel result into the layer reason, or an
/// explicit error: a dead or missing source must never become an empty reason.
pub fn startup_reason(r: Result<String, std::sync::mpsc::RecvTimeoutError>) -> Result<String, String> {
    use std::sync::mpsc::RecvTimeoutError;
    r.map_err(|e| match e {
        RecvTimeoutError::Disconnected => "now-playing source panicked or failed during start-up".to_owned(),
        RecvTimeoutError::Timeout => "now-playing source did not start within 20 s".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::TrackInfo;

    fn snap(pos: u32) -> Snapshot {
        Snapshot {
            track: TrackInfo { key: "k".into(), title: "T".into(), artist: "A".into(), duration_ms: Some(100_000), art: None, art_pending: false },
            playback: Playback::Playing,
            position_ms: Some(pos),
            rate_permille: 1000,
        }
    }

    /// First poll is quick; every later one blocks for `slow` (a slow art fetch).
    struct Slow {
        n: u32,
        slow: Duration,
    }
    impl Source for Slow {
        fn poll(&mut self) -> Option<Snapshot> {
            self.n += 1;
            if self.n > 1 {
                std::thread::sleep(self.slow);
            }
            Some(snap(1000))
        }
    }

    #[test]
    fn a_slow_source_never_blocks_poll_and_position_keeps_advancing() {
        let mut bg = BackgroundSource::spawn(|| Slow { n: 0, slow: Duration::from_millis(1500) }, Duration::from_millis(10));
        let t0 = Instant::now();
        while bg.poll().is_none() {
            assert!(t0.elapsed() < Duration::from_secs(2), "first snapshot never arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        let first = bg.poll().unwrap().position_ms.unwrap();
        let mut worst = Duration::ZERO;
        for _ in 0..30 {
            let t = Instant::now();
            let _ = bg.poll();
            worst = worst.max(t.elapsed());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(worst < Duration::from_millis(100), "poll blocked for {worst:?}");
        let later = bg.poll().unwrap().position_ms.unwrap();
        assert!(later >= first + 250, "position {first} -> {later} should advance while the source is stuck");
    }

    #[test]
    fn nothing_before_the_first_poll_and_none_when_the_source_says_none() {
        struct Never;
        impl Source for Never {
            fn poll(&mut self) -> Option<Snapshot> {
                std::thread::sleep(Duration::from_millis(300));
                None
            }
        }
        let mut bg = BackgroundSource::spawn(|| Never, Duration::from_millis(10));
        assert!(bg.poll().is_none());
        std::thread::sleep(Duration::from_millis(400));
        assert!(bg.poll().is_none());
    }

    type Fired = std::rc::Rc<std::cell::RefCell<Vec<String>>>;
    fn spawn_t<S: Source + 'static>(make: impl FnOnce() -> S + Send + 'static, stale_ms: u64, fatal_ms: u64) -> (BackgroundSource, Fired) {
        let fired: Fired = Fired::default();
        let f2 = fired.clone();
        let bg = BackgroundSource::spawn_with(make, Duration::from_millis(10), Duration::from_millis(stale_ms), Duration::from_millis(fatal_ms), Box::new(move |m| f2.borrow_mut().push(m.to_owned())));
        (bg, fired)
    }

    /// Answers `ok` times, then panics.
    struct Panics {
        n: u32,
        ok: u32,
    }
    impl Source for Panics {
        fn poll(&mut self) -> Option<Snapshot> {
            self.n += 1;
            assert!(self.n <= self.ok, "boom in poll");
            Some(snap(1000))
        }
    }

    #[test]
    fn a_panicking_poll_clears_the_card_and_requests_exit_after_the_bound() {
        let (mut bg, fired) = spawn_t(|| Panics { n: 0, ok: 3 }, 15_000, 300);
        std::thread::sleep(Duration::from_millis(100));
        assert!(bg.poll().is_none(), "dead worker must not keep heartbeating its last snapshot");
        assert!(fired.borrow().is_empty(), "not fatal before the bound");
        std::thread::sleep(Duration::from_millis(350));
        assert!(bg.poll().is_none());
        assert!(bg.poll().is_none());
        let f = fired.borrow();
        assert_eq!(f.len(), 1, "fatal hook fires exactly once: {f:?}");
        assert!(f[0].contains("poll panicked") && f[0].contains("boom in poll"), "{f:?}");
    }

    #[test]
    fn a_hung_worker_beyond_the_bound_reads_as_nothing() {
        struct Hangs(u32);
        impl Source for Hangs {
            fn poll(&mut self) -> Option<Snapshot> {
                self.0 += 1;
                if self.0 > 1 {
                    std::thread::sleep(Duration::from_secs(3));
                }
                Some(snap(1000))
            }
        }
        let (mut bg, fired) = spawn_t(|| Hangs(0), 200, 300);
        std::thread::sleep(Duration::from_millis(100));
        assert!(bg.poll().is_some(), "fresh");
        std::thread::sleep(Duration::from_millis(300));
        assert!(bg.poll().is_none(), "last completed poll is older than the bound");
        assert!(fired.borrow().is_empty(), "a hang is not a death: no exit");
    }

    #[test]
    fn a_panicking_make_is_dead_too() {
        let (mut bg, fired) = spawn_t(|| -> Panics { panic!("no perl") }, 15_000, 100);
        std::thread::sleep(Duration::from_millis(200));
        assert!(bg.poll().is_none());
        let f = fired.borrow();
        assert!(f.len() == 1 && f[0].contains("source construction panicked") && f[0].contains("no perl"), "{f:?}");
    }

    #[test]
    fn startup_reason_is_an_explicit_error_never_empty() {
        use std::sync::mpsc::{channel, RecvTimeoutError};
        assert_eq!(startup_reason(Ok("perl".into())), Ok("perl".to_owned()));
        let (tx, rx) = channel::<String>();
        drop(tx);
        let e = startup_reason(rx.recv_timeout(Duration::from_millis(1))).unwrap_err();
        assert!(e.contains("panicked or failed"), "{e}");
        assert!(startup_reason(Err(RecvTimeoutError::Timeout)).unwrap_err().contains("did not start"));
    }
}
