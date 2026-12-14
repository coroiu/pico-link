//! Source adapter interface: what the OS media session looks like to the sync
//! engine. Real adapters (macOS, Windows, Linux) are follow-up beads; only the
//! trait and a scripted fake live here.

use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackInfo {
    /// Stable identity of the track (adapter-chosen, e.g. a persistent ID or
    /// "artist|title|duration"). A different key = a new track on the device.
    pub key: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<u32>,
    /// Encoded artwork (PNG/JPEG) if the source has any yet. May arrive later
    /// than the track itself.
    pub art: Option<Vec<u8>>,
    /// No artwork yet, but the adapter is still trying to get it. While set
    /// the engine does not tell the device the track has no art.
    pub art_pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub track: TrackInfo,
    pub playback: Playback,
    /// Position at the moment of this poll (the adapter folds the OS's
    /// (position, timestamp) pair into position-at-poll; protocol sec 5).
    pub position_ms: Option<u32>,
    /// 1000 = normal speed.
    pub rate_permille: u16,
}

pub trait Source {
    /// Current session, or `None` when nothing is playing / the player quit.
    fn poll(&mut self) -> Option<Snapshot>;
}

/// One entry of a [`FakeSource`] script.
#[derive(Debug, Clone)]
pub struct ScriptedTrack {
    pub info: TrackInfo,
    /// How long it plays before the next entry starts.
    pub length: Duration,
}

/// Deterministic scripted source: tracks play back to back as `advance` moves
/// the fake clock; after the last one the session ends (`poll` -> `None`).
pub struct FakeSource {
    script: Vec<ScriptedTrack>,
    elapsed: Duration,
    pub paused: bool,
}

impl FakeSource {
    #[must_use]
    pub fn new(script: Vec<ScriptedTrack>) -> Self {
        Self { script, elapsed: Duration::ZERO, paused: false }
    }

    pub fn advance(&mut self, dt: Duration) {
        if !self.paused {
            self.elapsed += dt;
        }
    }

    pub fn set_paused(&mut self, p: bool) {
        self.paused = p;
    }

    /// A built-in demo list (no artwork; text exercises transliteration).
    #[must_use]
    pub fn demo(each: Duration) -> Self {
        let mk = |k: &str, t: &str, a: &str, secs: u32| ScriptedTrack {
            info: TrackInfo { key: k.into(), title: t.into(), artist: a.into(), duration_ms: Some(secs * 1000), art: None, art_pending: false },
            length: each,
        };
        Self::new(vec![
            mk("1", "Blue in Green", "Miles Davis", 337),
            mk("2", "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{6b4c}", "\u{c5}ngstr\u{f6}m", 200),
            mk("3", "Privet", "\u{41a}\u{438}\u{43d}\u{43e}", 245),
        ])
    }
}

impl Source for FakeSource {
    fn poll(&mut self) -> Option<Snapshot> {
        let mut t = self.elapsed;
        for s in &self.script {
            if t < s.length {
                let pos = t; // advance() is a no-op while paused, so the position is already frozen
                return Some(Snapshot {
                    track: s.info.clone(),
                    playback: if self.paused { Playback::Paused } else { Playback::Playing },
                    position_ms: Some(u32::try_from(pos.as_millis()).unwrap_or(u32::MAX)),
                    rate_permille: if self.paused { 0 } else { 1000 },
                });
            }
            t -= s.length;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_through_script_then_ends() {
        let mut f = FakeSource::demo(Duration::from_secs(10));
        assert_eq!(f.poll().unwrap().track.key, "1");
        f.advance(Duration::from_secs(10));
        let s = f.poll().unwrap();
        assert_eq!((s.track.key.as_str(), s.position_ms), ("2", Some(0)));
        f.advance(Duration::from_secs(5));
        assert_eq!(f.poll().unwrap().position_ms, Some(5000));
        f.advance(Duration::from_secs(100));
        assert!(f.poll().is_none());
    }

    #[test]
    fn pause_freezes_position() {
        let mut f = FakeSource::demo(Duration::from_secs(10));
        f.advance(Duration::from_secs(4));
        f.set_paused(true);
        f.advance(Duration::from_secs(3));
        let s = f.poll().unwrap();
        assert_eq!((s.playback, s.position_ms, s.rate_permille), (Playback::Paused, Some(4000), 0));
    }
}
