//! Runs a (possibly slow) [`Source`] on its own thread so the sync engine's
//! heartbeat never waits for it (bead pico-link-ytto). A perl `get` with
//! artwork (up to 5 s) or an osascript + curl art fetch (up to 8 s) used to
//! run inside `poll()` on the engine thread, starving the 1 Hz STATE past the
//! device's 3 s lease: the device dropped the card and everything was
//! announced again. Now `poll()` returns instantly with the latest snapshot,
//! its position advanced by the time since the source last produced news.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::source::{Playback, Snapshot, Source};

struct Latest {
    /// `None` until the first poll finished; `Some(None)` = source says nothing.
    snap: Option<Option<Snapshot>>,
    /// When the snapshot content last changed (the position is as of then).
    changed_at: Instant,
}

pub struct BackgroundSource {
    shared: Arc<Mutex<Latest>>,
    stop: Arc<AtomicBool>,
}

impl BackgroundSource {
    /// `make` runs on the worker thread (the source need not be `Send`);
    /// the worker polls it every `every`, however long each poll takes.
    pub fn spawn<S: Source + 'static>(make: impl FnOnce() -> S + Send + 'static, every: Duration) -> Self {
        let shared = Arc::new(Mutex::new(Latest { snap: None, changed_at: Instant::now() }));
        let stop = Arc::new(AtomicBool::new(false));
        let (sh, st) = (shared.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut src = make();
            while !st.load(Ordering::Relaxed) {
                let s = src.poll();
                if let Ok(mut l) = sh.lock() {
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
        Self { shared, stop }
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
}
