//! AppleScript layer parsing: the `osascript` output of the Spotify / Music
//! scripts below. Pure functions, tested against captured outputs.

use crate::source::Playback;

/// Field separator inside the one-line script result (ASCII unit separator;
/// cannot appear in a track title in practice and survives osascript).
pub const SEP: char = '\u{1f}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    Spotify,
    Music,
}

impl App {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            App::Spotify => "Spotify",
            App::Music => "Music",
        }
    }

    /// One-line script. Never launches the app (`is running` does not), and
    /// returns `notrunning` / `stopped` / `error` markers or `SEP`-joined
    /// `state, id, name, artist, duration_ms, position_ms, artwork_url`.
    /// Durations/positions are rounded to integer ms inside the script so the
    /// result does not depend on the locale's decimal separator (the parser
    /// tolerates one anyway).
    #[must_use]
    pub fn script(self) -> String {
        let app = self.name();
        let (id, dur, art) = match self {
            App::Spotify => ("id of trk", "duration of trk", "artwork url of trk"),
            App::Music => ("database ID of trk", "round ((duration of trk) * 1000)", "\"\""),
        };
        format!(
            "if application \"{app}\" is not running then return \"notrunning\"\n\
             tell application \"{app}\"\n\
             try\n\
             set pstate to player state as text\n\
             if pstate is \"stopped\" then return \"stopped\"\n\
             set trk to current track\n\
             set sepc to character id 31\n\
             return pstate & sepc & ({id} as text) & sepc & (name of trk) & sepc & (artist of trk) & sepc & ({dur}) & sepc & (round ((player position) * 1000)) & sepc & ({art})\n\
             on error\n\
             return \"error\"\n\
             end try\n\
             end tell"
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub app: App,
    pub playback: Playback,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<u32>,
    pub position_ms: Option<u32>,
    /// Spotify only; `None` for local files, ads and Music.
    pub art_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    NotRunning,
    Stopped,
    Track(Box<Sample>),
}

/// Parse a decimal that may use a comma (de_DE, sv_SE ...). With both `.` and
/// `,` present the last one is the decimal separator and the other groups
/// thousands. Returns milliseconds-or-whatever unit the caller gave, rounded.
#[must_use]
pub fn parse_num(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let normalized: String = match (s.rfind('.'), s.rfind(',')) {
        (Some(d), Some(c)) => {
            let dec = d.max(c);
            s.char_indices().filter_map(|(i, ch)| if i == dec { Some('.') } else if ch == '.' || ch == ',' { None } else { Some(ch) }).collect()
        }
        (None, Some(_)) => s.replace(',', "."),
        _ => s.to_owned(),
    };
    let v: f64 = normalized.parse().ok()?;
    if !v.is_finite() || v < 0.0 {
        return None;
    }
    Some(v.round().min(f64::from(u32::MAX)) as u32)
}

pub fn parse(app: App, out: &str) -> Result<Reading, String> {
    let out = out.strip_suffix('\n').unwrap_or(out);
    match out.trim() {
        "notrunning" => return Ok(Reading::NotRunning),
        "stopped" => return Ok(Reading::Stopped),
        "error" => return Err(format!("{} scripting error", app.name())),
        _ => {}
    }
    let f: Vec<&str> = out.splitn(7, SEP).collect();
    if f.len() != 7 {
        return Err(format!("unexpected {} output ({} fields)", app.name(), f.len()));
    }
    let playback = match f[0].trim() {
        "playing" => Playback::Playing,
        "paused" => Playback::Paused,
        "stopped" => return Ok(Reading::Stopped),
        other => return Err(format!("unknown player state {other:?}")),
    };
    let art = f[6].trim();
    Ok(Reading::Track(Box::new(Sample {
        app,
        playback,
        id: f[1].to_owned(),
        title: f[2].to_owned(),
        artist: f[3].to_owned(),
        duration_ms: parse_num(f[4]).filter(|&d| d > 0),
        position_ms: parse_num(f[5]),
        art_url: (art.starts_with("https://") || art.starts_with("http://")).then(|| art.to_owned()),
    })))
}

/// Script exporting the current Music track's artwork to `path` (raw bytes).
/// Returns `ok` or `none`. UNVERIFIED on a live Music.app (not running in the
/// dev session); the parse/IO around it is tested.
#[must_use]
pub fn music_art_script(path: &str) -> String {
    let p = path.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "if application \"Music\" is not running then return \"none\"\n\
         tell application \"Music\"\n\
         try\n\
         set d to raw data of artwork 1 of current track\n\
         on error\n\
         return \"none\"\n\
         end try\n\
         end tell\n\
         set f to open for access (POSIX file \"{p}\") with write permission\n\
         set eof f to 0\n\
         write d to f\n\
         close access f\n\
         return \"ok\""
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(fields: &[&str]) -> String {
        format!("{}\n", fields.join(&SEP.to_string()))
    }

    #[test]
    fn spotify_playing_with_artwork() {
        let out = line(&["playing", "spotify:track:abc", "Honky tonk", "Mora Tr\u{e4}sk", "143000", "84562", "https://i.scdn.co/image/ab67616d0000b273"]);
        let Reading::Track(s) = parse(App::Spotify, &out).unwrap() else { panic!() };
        assert_eq!((s.playback, s.duration_ms, s.position_ms), (Playback::Playing, Some(143_000), Some(84_562)));
        assert_eq!((s.title.as_str(), s.artist.as_str()), ("Honky tonk", "Mora Tr\u{e4}sk"));
        assert_eq!(s.art_url.as_deref(), Some("https://i.scdn.co/image/ab67616d0000b273"));
    }

    #[test]
    fn comma_decimals_and_grouping() {
        assert_eq!(parse_num("84,562"), Some(85));
        assert_eq!(parse_num("84.562"), Some(85));
        assert_eq!(parse_num("1.234,5"), Some(1235));
        assert_eq!(parse_num("1,234.5"), Some(1235));
        assert_eq!(parse_num("143000"), Some(143_000));
        assert_eq!(parse_num(" 12,0 "), Some(12));
        assert_eq!((parse_num(""), parse_num("abc"), parse_num("-3")), (None, None, None));
        let out = line(&["paused", "1", "T", "A", "143000,0", "84562,4", ""]);
        let Reading::Track(s) = parse(App::Music, &out).unwrap() else { panic!() };
        assert_eq!((s.duration_ms, s.position_ms, s.playback), (Some(143_000), Some(84_562), Playback::Paused));
    }

    #[test]
    fn missing_artwork_is_none_and_garbage_url_is_ignored() {
        for art in ["", "missing value", "file:///x.jpg"] {
            let Reading::Track(s) = parse(App::Spotify, &line(&["playing", "1", "T", "A", "1000", "0", art])).unwrap() else { panic!() };
            assert_eq!(s.art_url, None, "{art:?}");
        }
    }

    #[test]
    fn stopped_and_not_running() {
        assert_eq!(parse(App::Spotify, "stopped\n").unwrap(), Reading::Stopped);
        assert_eq!(parse(App::Spotify, "notrunning\n").unwrap(), Reading::NotRunning);
        assert_eq!(parse(App::Music, &line(&["stopped", "", "", "", "0", "0", ""])).unwrap(), Reading::Stopped);
        assert!(parse(App::Music, "error\n").is_err());
        assert!(parse(App::Music, "a\u{1f}b").is_err());
    }

    #[test]
    fn quotes_unicode_and_separator_free_titles_survive() {
        let title = "\"Quoted\" \\ \u{65e5}\u{672c}\u{8a9e} \u{1f3b5} it's";
        let Reading::Track(s) = parse(App::Spotify, &line(&["playing", "1", title, "\u{41a}\u{438}\u{43d}\u{43e}", "5000", "1", ""])).unwrap() else { panic!() };
        assert_eq!(s.title, title);
        assert_eq!(s.artist, "\u{41a}\u{438}\u{43d}\u{43e}");
    }

    #[test]
    fn unknown_state_is_an_error_not_a_track() {
        assert!(parse(App::Spotify, &line(&["fastforwarding", "1", "T", "A", "1", "1", ""])).is_err());
    }

    #[test]
    fn scripts_never_launch_the_app_and_escape_the_path() {
        assert!(App::Spotify.script().starts_with("if application \"Spotify\" is not running"));
        assert!(music_art_script("/tmp/a\"b\\c").contains("a\\\"b\\\\c"));
    }
}
