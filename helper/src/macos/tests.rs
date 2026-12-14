use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

type Reply = Result<(bool, Vec<u8>, &'static str), String>;
type Calls = Rc<RefCell<Vec<(String, Vec<String>)>>>;

/// Replies by program; each program has a queue, the last reply repeats.
struct Fake {
    calls: Calls,
    replies: Vec<(&'static str, Reply)>,
    seq: Vec<(&'static str, VecDeque<Vec<u8>>)>,
}

impl Runner for Fake {
    fn run(&mut self, prog: &str, args: &[String], _t: Duration) -> Result<Out, String> {
        self.calls.borrow_mut().push((prog.to_owned(), args.to_vec()));
        if let Some((_, q)) = self.seq.iter_mut().find(|(p, _)| *p == prog) {
            let b = if q.len() > 1 { q.pop_front().unwrap() } else { q.front().cloned().unwrap_or_default() };
            return Ok(Out { ok: true, stdout: b, stderr: String::new() });
        }
        match self.replies.iter().find(|(p, _)| *p == prog) {
            Some((_, Ok((ok, so, se)))) => Ok(Out { ok: *ok, stdout: so.clone(), stderr: (*se).to_owned() }),
            Some((_, Err(e))) => Err(e.clone()),
            None => Err(format!("unexpected {prog}")),
        }
    }
}

fn clock() -> (Rc<RefCell<Duration>>, Box<dyn FnMut() -> Duration>) {
    let t = Rc::new(RefCell::new(Duration::ZERO));
    let t2 = t.clone();
    (t, Box::new(move || *t2.borrow()))
}

fn tmp_adapter(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("plh-mra-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(d.join("MediaRemoteAdapter.framework")).unwrap();
    std::fs::write(d.join("mediaremote-adapter.pl"), "").unwrap();
    std::fs::write(d.join("MediaRemoteAdapterTestClient"), "").unwrap();
    d
}

const NOART: &str = r#"{"playing":true,"timestampEpochMicros":1000000000,"elapsedTimeMicros":5000000,"bundleIdentifier":"b","title":"T","artist":"A","durationMicros":100000000}"#;
const WITHART: &str = r#"{"playing":true,"timestampEpochMicros":1000000000,"elapsedTimeMicros":5000000,"bundleIdentifier":"b","title":"T","artist":"A","durationMicros":100000000,"artworkData":"iVBORw0KGgo="}"#;

fn perl_source(seq: Vec<Vec<u8>>, calls: &Calls) -> (MacSource, Rc<RefCell<Duration>>) {
    let (t, mono) = clock();
    let fake = Fake { calls: calls.clone(), replies: vec![], seq: vec![(PERL, seq.into())] };
    let p = AdapterPaths::in_dir(Path::new("/x"));
    (MacSource::new(Box::new(fake), LayerKind::MediaRemote, Some(p), mono, Box::new(|| 1_002_000_000)), t)
}

#[test]
fn select_uses_adapter_when_selftest_passes() {
    let d = tmp_adapter("pass");
    let calls: Calls = Rc::default();
    let mut f = Fake { calls: calls.clone(), replies: vec![(PERL, Ok((true, vec![], "")))], seq: vec![] };
    let (sel, p) = select(&mut f, None, Some(d.to_str().unwrap()), None);
    assert_eq!(sel.kind, LayerKind::MediaRemote);
    assert!(sel.reason.contains("passed"));
    assert!(p.is_some());
    let args = &calls.borrow()[0].1;
    assert_eq!((args[2].ends_with("MediaRemoteAdapterTestClient"), args[3].as_str()), (true, "test"));
}

#[test]
fn select_falls_back_with_a_reason() {
    let d = tmp_adapter("fail");
    let mut f = Fake { calls: Rc::default(), replies: vec![(PERL, Ok((false, vec![], "boom\nmore")))], seq: vec![] };
    let (sel, _) = select(&mut f, None, Some(d.to_str().unwrap()), None);
    assert_eq!(sel.kind, LayerKind::AppleScript);
    assert!(sel.reason.contains("self test failed (boom)"), "{}", sel.reason);
    let (sel, p) = select(&mut f, None, Some("/nonexistent/dir"), None);
    assert!((sel.kind, p.is_none()) == (LayerKind::AppleScript, true) && sel.reason.contains("not installed"), "{}", sel.reason);
    let mut f2 = Fake { calls: Rc::default(), replies: vec![(PERL, Err("timed out".into()))], seq: vec![] };
    assert!(select(&mut f2, None, Some(d.to_str().unwrap()), None).0.reason.contains("could not run (timed out)"));
    // forcing osascript never runs the self test
    let calls: Calls = Rc::default();
    let mut f3 = Fake { calls: calls.clone(), replies: vec![], seq: vec![] };
    assert_eq!(select(&mut f3, Some("osascript"), Some(d.to_str().unwrap()), None).0.kind, LayerKind::AppleScript);
    assert!(calls.borrow().is_empty());
}

#[test]
fn polls_are_rate_limited_to_one_hertz() {
    let calls: Calls = Rc::default();
    let (mut s, t) = perl_source(vec![NOART.into()], &calls);
    assert!(s.poll().is_some());
    let n = calls.borrow().len();
    for ms in [100, 500, 900] {
        *t.borrow_mut() = Duration::from_millis(ms);
        assert!(s.poll().is_some());
    }
    assert_eq!(calls.borrow().len(), n, "cached between polls");
    *t.borrow_mut() = Duration::from_millis(1000);
    s.poll();
    assert!(calls.borrow().len() > n);
}

#[test]
fn perl_artwork_is_requested_only_until_found_then_per_track() {
    let calls: Calls = Rc::default();
    // 1st: no-art get, then full get without art (art late); next poll: full get has it.
    let (mut s, t) = perl_source(vec![NOART.into(), NOART.into(), NOART.into(), NOART.into(), WITHART.into(), NOART.into()], &calls);
    let first = s.poll().unwrap().track;
    assert!(first.art.is_none() && first.art_pending);
    *t.borrow_mut() = Duration::from_millis(1000);
    assert!(s.poll().unwrap().track.art.is_none(), "retry spacing: 2 s not elapsed");
    *t.borrow_mut() = Duration::from_millis(2100);
    assert!(s.poll().unwrap().track.art.is_some());
    let full_gets = |c: &Calls| c.borrow().iter().filter(|(_, a)| a.contains(&"--micros".to_owned()) && !a.contains(&"--no-artwork".to_owned())).count();
    let before = full_gets(&calls);
    *t.borrow_mut() = Duration::from_millis(5000);
    assert!(s.poll().unwrap().track.art.is_some(), "art kept");
    assert_eq!(full_gets(&calls), before, "no more full gets once art is in hand");
}

#[test]
fn perl_failures_degrade_to_applescript_after_three() {
    let calls: Calls = Rc::default();
    let (t, mono) = clock();
    let fake = Fake { calls: calls.clone(), replies: vec![(PERL, Ok((true, b"not json".to_vec(), ""))), ("/usr/bin/osascript", Ok((true, b"notrunning\n".to_vec(), "")))], seq: vec![] };
    let mut s = MacSource::new(Box::new(fake), LayerKind::MediaRemote, Some(AdapterPaths::in_dir(Path::new("/x"))), mono, Box::new(|| 0));
    for i in 0..3u64 {
        *t.borrow_mut() = Duration::from_secs(i * 2);
        assert!(s.poll().is_none());
    }
    assert_eq!(s.kind(), LayerKind::AppleScript);
    assert!(calls.borrow().iter().any(|(p, _)| p == "/usr/bin/osascript"));
}

fn osa_reply(state: &str, id: &str, title: &str, url: &str) -> Vec<u8> {
    format!("{state}\u{1f}{id}\u{1f}{title}\u{1f}Art\u{1f}200000\u{1f}1000\u{1f}{url}\n").into_bytes()
}

fn osa_source(spotify: Vec<u8>, music: Vec<u8>, curl: Result<Vec<u8>, String>, calls: &Calls) -> (MacSource, Rc<RefCell<Duration>>) {
    let (t, mono) = clock();
    struct R {
        calls: Calls,
        spotify: Vec<u8>,
        music: Vec<u8>,
        curl: Result<Vec<u8>, String>,
    }
    impl Runner for R {
        fn run(&mut self, prog: &str, args: &[String], _t: Duration) -> Result<Out, String> {
            self.calls.borrow_mut().push((prog.to_owned(), args.to_vec()));
            let ok = |b: &Vec<u8>| Ok(Out { ok: true, stdout: b.clone(), stderr: String::new() });
            match prog {
                "/usr/bin/osascript" if args[1].contains("\"Spotify\"") => ok(&self.spotify),
                "/usr/bin/osascript" => ok(&self.music),
                "/usr/bin/curl" => self.curl.clone().map(|b| Out { ok: true, stdout: b, stderr: String::new() }),
                _ => Err("?".into()),
            }
        }
    }
    (MacSource::new(Box::new(R { calls: calls.clone(), spotify, music, curl }), LayerKind::AppleScript, None, mono, Box::new(|| 0)), t)
}

#[test]
fn spotify_art_is_fetched_once_per_track() {
    let calls: Calls = Rc::default();
    let url = "https://i.scdn.co/image/x";
    let (mut s, t) = osa_source(osa_reply("playing", "id1", "Song", url), b"notrunning\n".to_vec(), Ok(vec![1, 2, 3]), &calls);
    assert_eq!(s.poll().unwrap().track.art, Some(vec![1, 2, 3]));
    let curls = |c: &Calls| c.borrow().iter().filter(|(p, _)| p == "/usr/bin/curl").count();
    assert_eq!(curls(&calls), 1);
    for i in 1..4u64 {
        *t.borrow_mut() = Duration::from_secs(i * 2);
        assert!(s.poll().unwrap().track.art.is_some());
    }
    assert_eq!(curls(&calls), 1, "same track: no refetch");
}

#[test]
fn failed_art_fetch_retries_a_bounded_number_of_times() {
    let calls: Calls = Rc::default();
    let (mut s, t) = osa_source(osa_reply("playing", "id1", "Song", "https://x/y"), b"notrunning\n".to_vec(), Err("offline".into()), &calls);
    for i in 0..12u64 {
        *t.borrow_mut() = Duration::from_secs(i * 3);
        let tr = s.poll().unwrap().track;
        assert!(tr.art.is_none());
        assert_eq!(tr.art_pending, i + 1 < u64::from(ART_MAX_TRIES), "pending until the last try, poll {i}");
    }
    assert_eq!(calls.borrow().iter().filter(|(p, _)| p == "/usr/bin/curl").count(), usize::from(ART_MAX_TRIES));
}

#[test]
fn http_artwork_url_is_never_fetched() {
    let calls: Calls = Rc::default();
    let (mut s, _) = osa_source(osa_reply("playing", "1", "S", "http://insecure/x"), b"notrunning\n".to_vec(), Ok(vec![9]), &calls);
    assert!(s.poll().unwrap().track.art.is_none());
    assert!(!calls.borrow().iter().any(|(p, _)| p == "/usr/bin/curl"));
}

#[test]
fn playing_app_beats_paused_app_and_stopped_is_none() {
    let calls: Calls = Rc::default();
    let (mut s, _) = osa_source(osa_reply("paused", "1", "SpotifyTrack", ""), osa_reply("playing", "2", "MusicTrack", ""), Ok(vec![]), &calls);
    let snap = s.poll().unwrap();
    assert_eq!((snap.track.title.as_str(), snap.playback), ("MusicTrack", Playback::Playing));
    let (mut s2, _) = osa_source(b"stopped\n".to_vec(), b"notrunning\n".to_vec(), Ok(vec![]), &Rc::default());
    assert!(s2.poll().is_none());
    let (mut s3, _) = osa_source(osa_reply("paused", "1", "P", ""), b"stopped\n".to_vec(), Ok(vec![]), &Rc::default());
    let p = s3.poll().unwrap();
    assert_eq!((p.playback, p.rate_permille, p.position_ms), (Playback::Paused, 0, Some(1000)));
}

#[test]
fn adapter_lookup_order_is_env_then_libexec_then_app_support() {
    let c = adapter_candidates(Some("/env/dir"), Some(Path::new("/opt/pl/bin/pico-link-helper")), None, Some("/Users/a"));
    assert_eq!(c, vec![PathBuf::from("/env/dir"), PathBuf::from("/opt/pl/bin/../libexec/mediaremote-adapter"), PathBuf::from("/Users/a/Library/Application Support/pico-link-helper/mediaremote-adapter")]);
    assert_eq!(adapter_candidates(None, None, None, None), Vec::<PathBuf>::new());
}

#[test]
fn adapter_lookup_includes_symlink_resolved_cellar_libexec() {
    let link = Path::new("/opt/homebrew/bin/pico-link-helper");
    let real = Path::new("/opt/homebrew/Cellar/pico-link-helper/0.1.0/bin/pico-link-helper");
    let c = adapter_candidates(None, Some(link), Some(real), None);
    assert_eq!(c, vec![PathBuf::from("/opt/homebrew/bin/../libexec/mediaremote-adapter"), PathBuf::from("/opt/homebrew/Cellar/pico-link-helper/0.1.0/bin/../libexec/mediaremote-adapter")]);
    // Same path: no duplicate candidate.
    assert_eq!(adapter_candidates(None, Some(link), Some(link), None).len(), 1);
}

#[test]
fn select_in_takes_first_complete_candidate() {
    let root = std::env::temp_dir().join(format!("plh-cands-{}", std::process::id()));
    let (a, b, c) = (root.join("a"), root.join("b"), root.join("c"));
    for d in [&b, &c] {
        let p = AdapterPaths::in_dir(d);
        std::fs::create_dir_all(&p.framework).unwrap();
        std::fs::write(&p.script, "").unwrap();
        std::fs::write(&p.test_client, "").unwrap();
    }
    let mut f = Fake { calls: Rc::default(), replies: vec![(PERL, Ok((true, vec![], "")))], seq: vec![] };
    let (_, p) = select_in(&mut f, None, &[a, b.clone(), c]);
    assert_eq!(p.unwrap(), AdapterPaths::in_dir(&b));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn adapter_pin_matches_the_fetch_script() {
    let script = include_str!("../../macos/fetch-mediaremote-adapter.sh");
    assert!(script.contains(&format!("PIN={ADAPTER_PIN}")));
}
