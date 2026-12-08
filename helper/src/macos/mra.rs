//! Parsing for `mediaremote-adapter.pl ... get --micros [--no-artwork]`.

use base64::Engine as _;
use serde_json::Value;

use crate::source::{Playback, Snapshot, TrackInfo};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub bundle: String,
    /// `art` is always `None` here; see `art`.
    pub snapshot: Snapshot,
    pub art: Option<Vec<u8>>,
}

fn micros_to_ms(v: Option<&Value>) -> Option<u64> {
    v.and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0).map(|x| (x / 1000.0).round() as u64)
}

/// `Ok(None)` = nothing is playing (`null`, `{}`, or no title). `now_epoch_micros`
/// folds the OS's (elapsed, timestamp) pair into position-at-poll.
pub fn parse_get(json: &str, now_epoch_micros: u64) -> Result<Option<Parsed>, String> {
    let v: Value = serde_json::from_str(json.trim()).map_err(|e| format!("bad adapter JSON: {e}"))?;
    let Some(o) = v.as_object() else {
        return if v.is_null() { Ok(None) } else { Err("adapter JSON is neither object nor null".into()) };
    };
    let Some(title) = o.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()) else { return Ok(None) };
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let bundle = s("bundleIdentifier");
    let artist = s("artist");
    let duration_ms = micros_to_ms(o.get("durationMicros")).filter(|&d| d > 0).map(|d| u32::try_from(d).unwrap_or(u32::MAX));
    let playing = o.get("playing").and_then(Value::as_bool).unwrap_or(false);
    let rate_permille = if playing {
        match o.get("playbackRate").and_then(Value::as_f64) {
            Some(r) if r > 0.0 && r.is_finite() => (r * 1000.0).round().min(f64::from(u16::MAX)) as u16,
            _ => 1000,
        }
    } else {
        0
    };
    let position_ms = micros_to_ms(o.get("elapsedTimeMicros")).map(|elapsed| {
        let mut pos = elapsed;
        if playing {
            if let Some(ts) = o.get("timestampEpochMicros").and_then(Value::as_u64) {
                let dt_ms = now_epoch_micros.saturating_sub(ts) / 1000;
                pos += dt_ms * u64::from(rate_permille) / 1000;
            }
        }
        if let Some(d) = duration_ms {
            pos = pos.min(u64::from(d));
        }
        u32::try_from(pos).unwrap_or(u32::MAX)
    });
    let art = o
        .get("artworkData")
        .and_then(Value::as_str)
        .filter(|a| !a.is_empty())
        .and_then(|a| base64::engine::general_purpose::STANDARD.decode(a).ok())
        .filter(|b| !b.is_empty());
    let key = format!("{bundle}|{artist}|{title}|{}", duration_ms.unwrap_or(0));
    Ok(Some(Parsed {
        bundle,
        snapshot: Snapshot {
            track: TrackInfo { key, title: title.to_owned(), artist, duration_ms, art: None, art_pending: false },
            playback: if playing { Playback::Playing } else { Playback::Paused },
            position_ms,
            rate_permille,
        },
        art,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured from `get --micros --no-artwork` on macOS 15.2 (Spotify paused).
    const PAUSED: &str = r#"{"playing":false,"timestampEpochMicros":1796399794014685,"album":"Honky Tonk & Co.","mediaType":"kMRMediaRemoteNowPlayingInfoTypeAudio","trackNumber":1,"elapsedTimeMicros":84562000,"bundleIdentifier":"com.spotify.client","processIdentifier":55698,"title":"Honky tonk","totalDiscCount":1,"totalTrackCount":20,"durationMicros":143000000,"artist":"Mora Träsk","contentItemIdentifier":"F3225297"}"#;

    #[test]
    fn paused_session_keeps_position_frozen() {
        let p = parse_get(PAUSED, 1_796_399_894_014_685).unwrap().unwrap();
        let s = p.snapshot;
        assert_eq!((s.playback, s.position_ms, s.rate_permille, s.track.duration_ms), (Playback::Paused, Some(84_562), 0, Some(143_000)));
        assert_eq!((s.track.title.as_str(), s.track.artist.as_str(), p.bundle.as_str()), ("Honky tonk", "Mora Tr\u{e4}sk", "com.spotify.client"));
        assert!(p.art.is_none());
    }

    #[test]
    fn playing_position_advances_by_timestamp_age_and_rate() {
        let j = PAUSED.replace("\"playing\":false", "\"playing\":true");
        let ts = 1_796_399_794_014_685u64;
        let p = parse_get(&j, ts + 10_000_000).unwrap().unwrap();
        assert_eq!((p.snapshot.playback, p.snapshot.position_ms, p.snapshot.rate_permille), (Playback::Playing, Some(94_562), 1000));
        let j2 = j.replace("\"playing\"", "\"playbackRate\":2.0,\"playing\"");
        assert_eq!(parse_get(&j2, ts + 10_000_000).unwrap().unwrap().snapshot.position_ms, Some(104_562));
        // clamped to the duration, clock skew into the past is not negative
        assert_eq!(parse_get(&j, ts + 900_000_000).unwrap().unwrap().snapshot.position_ms, Some(143_000));
        assert_eq!(parse_get(&j, ts - 5_000_000).unwrap().unwrap().snapshot.position_ms, Some(84_562));
    }

    #[test]
    fn nothing_playing_shapes_are_none() {
        for j in ["null", "{}", "  null\n", r#"{"playing":true,"bundleIdentifier":"x"}"#, r#"{"title":"","playing":true}"#] {
            assert_eq!(parse_get(j, 0).unwrap(), None, "{j}");
        }
    }

    #[test]
    fn garbage_is_an_error_so_the_layer_can_count_failures() {
        assert!(parse_get("", 0).is_err());
        assert!(parse_get("Can't locate", 0).is_err());
        assert!(parse_get("[]", 0).is_err());
    }

    #[test]
    fn artwork_decodes_and_bad_base64_is_missing_art_not_an_error() {
        let with = PAUSED.replacen('{', "{\"artworkData\":\"iVBORw0KGgo=\",\"artworkMimeType\":\"image/png\",", 1);
        assert_eq!(parse_get(&with, 0).unwrap().unwrap().art.as_deref(), Some(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a][..]));
        let bad = PAUSED.replacen('{', "{\"artworkData\":\"!!!\",", 1);
        assert!(parse_get(&bad, 0).unwrap().unwrap().art.is_none());
    }

    #[test]
    fn quotes_and_unicode_in_titles() {
        let j = r#"{"playing":true,"bundleIdentifier":"b","title":"\"Hi\" 日本語 🎵","artist":"A\\B","durationMicros":1000000,"elapsedTimeMicros":0}"#;
        let s = parse_get(j, 0).unwrap().unwrap().snapshot;
        assert_eq!((s.track.title.as_str(), s.track.artist.as_str()), ("\"Hi\" \u{65e5}\u{672c}\u{8a9e} \u{1f3b5}", "A\\B"));
    }

    #[test]
    fn key_changes_with_track_not_with_position() {
        let a = parse_get(PAUSED, 0).unwrap().unwrap().snapshot.track.key;
        let b = parse_get(&PAUSED.replace("84562000", "90000000"), 0).unwrap().unwrap().snapshot.track.key;
        let c = parse_get(&PAUSED.replace("Honky tonk", "Other"), 0).unwrap().unwrap().snapshot.track.key;
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
