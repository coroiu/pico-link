//! Daemon health: the state machine behind state-change-only logging and the
//! `status.json` file `pico-link-helper status` reads (design 2026-12-06 sec 5).
//!
//! `status` never opens USB (it would collide with the daemon's claim), so the
//! daemon publishes what it knows here, atomically, and only when something
//! changed (a 10 s retry loop must not rewrite the file or grow a log).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::transport::TransportError;

pub const RETRY: Duration = Duration::from_secs(10);
/// Back-off while the firmware speaks another `np_proto`: retrying faster
/// cannot fix it.
pub const INCOMPATIBLE_RETRY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No device (not plugged in): idle and retry.
    Waiting,
    /// Device present, old firmware without iface 7.
    NoInterface,
    PermissionDenied,
    Busy,
    /// Firmware and helper speak different `np_proto`.
    Incompatible,
    Connected,
    Error,
}

impl State {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::NoInterface => "no_interface",
            Self::PermissionDenied => "permission_denied",
            Self::Busy => "busy",
            Self::Incompatible => "incompatible",
            Self::Connected => "connected",
            Self::Error => "error",
        }
    }
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Waiting, Self::NoInterface, Self::PermissionDenied, Self::Busy, Self::Incompatible, Self::Connected, Self::Error].into_iter().find(|v| v.as_str() == s)
    }
}

/// State and human message for a transport failure (first-run messages, sec 5).
#[must_use]
pub fn classify(err: &TransportError) -> (State, String) {
    match err {
        TransportError::NotPresent => (State::Waiting, "waiting for Pico Link (device not plugged in)".into()),
        TransportError::NoNowPlayingInterface => (State::NoInterface, "device found, no now-playing interface: update the firmware".into()),
        TransportError::PermissionDenied => (State::PermissionDenied, "found the device but cannot open it: install the udev rule (Linux) or check USB permissions".into()),
        TransportError::Busy => (State::Busy, err.to_string()),
        TransportError::Incompatible { .. } => (State::Incompatible, err.to_string()),
        _ => (State::Error, err.to_string()),
    }
}

/// Extra wait after a step fails on an already-open device. Only a permanent
/// mismatch waits (a transient error reconnects at once).
#[must_use]
pub fn post_error_delay(state: State) -> Option<Duration> {
    (state == State::Incompatible).then_some(INCOMPATIBLE_RETRY)
}

#[must_use]
pub fn retry_delay(state: State) -> Duration {
    if state == State::Incompatible {
        INCOMPATIBLE_RETRY
    } else {
        RETRY
    }
}

/// The published snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusFile {
    pub state: State,
    pub detail: String,
    /// What the firmware reported, when the mismatch is the problem.
    pub device_np_proto: Option<u8>,
    pub helper_np_proto: u8,
    /// Which source layer feeds the device and why.
    pub source: String,
    pub track: Option<String>,
    pub pid: u32,
    pub updated_unix: u64,
}

impl StatusFile {
    #[must_use]
    pub fn to_json(&self) -> String {
        let v = json!({
            "state": self.state.as_str(),
            "detail": self.detail,
            "device_np_proto": self.device_np_proto,
            "helper_np_proto": self.helper_np_proto,
            "source": self.source,
            "track": self.track,
            "pid": self.pid,
            "updated_unix": self.updated_unix,
        });
        let mut s = serde_json::to_string_pretty(&v).unwrap_or_default();
        s.push('\n');
        s
    }

    #[must_use]
    pub fn from_json(s: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(s).ok()?;
        Some(Self {
            state: State::parse(v.get("state")?.as_str()?)?,
            detail: v.get("detail")?.as_str()?.to_owned(),
            device_np_proto: v.get("device_np_proto").and_then(Value::as_u64).and_then(|n| u8::try_from(n).ok()),
            helper_np_proto: u8::try_from(v.get("helper_np_proto")?.as_u64()?).ok()?,
            source: v.get("source")?.as_str()?.to_owned(),
            track: v.get("track").and_then(Value::as_str).map(str::to_owned),
            pid: u32::try_from(v.get("pid")?.as_u64()?).ok()?,
            updated_unix: v.get("updated_unix")?.as_u64()?,
        })
    }
}

/// Per-user data dir for `status.json`. `os` is `std::env::consts::OS`.
#[must_use]
pub fn data_dir(os: &str, home: Option<&str>, xdg_state_home: Option<&str>, local_app_data: Option<&str>) -> Option<PathBuf> {
    let name = "pico-link-helper";
    match os {
        "macos" => home.map(|h| Path::new(h).join("Library/Application Support").join(name)),
        "windows" => local_app_data.map(|d| Path::new(d).join(name)),
        _ => xdg_state_home.filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).or_else(|| home.map(|h| Path::new(h).join(".local/state").join(name))),
    }
}

/// `PICO_LINK_STATUS_FILE`, else `<data dir>/status.json` for this OS.
#[must_use]
pub fn default_status_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("PICO_LINK_STATUS_FILE") {
        return Some(PathBuf::from(p));
    }
    let var = |k: &str| std::env::var(k).ok();
    data_dir(std::env::consts::OS, var("HOME").as_deref(), var("XDG_STATE_HOME").as_deref(), var("LOCALAPPDATA").as_deref()).map(|d| d.join("status.json"))
}

/// Write via a temp file and rename so a reader never sees a torn file.
pub fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)
}

type LogFn = Box<dyn FnMut(&str)>;
type Sig = (State, String, Option<u8>, String, Option<String>);
type WriteFn = Box<dyn FnMut(&StatusFile)>;

/// Logs and publishes only on change. Everything external is injected.
pub struct Reporter {
    log: LogFn,
    write: WriteFn,
    now_unix: Box<dyn FnMut() -> u64>,
    pid: u32,
    state: State,
    detail: String,
    device_np_proto: Option<u8>,
    source: String,
    track: Option<String>,
    written: Option<Sig>,
}

impl Reporter {
    pub fn new(log: LogFn, write: WriteFn, now_unix: Box<dyn FnMut() -> u64>, pid: u32) -> Self {
        Self { log, write, now_unix, pid, state: State::Waiting, detail: String::new(), device_np_proto: None, source: String::new(), track: None, written: None }
    }

    pub fn set_source(&mut self, source: &str) {
        source.clone_into(&mut self.source);
        self.flush();
    }

    pub fn set_track(&mut self, track: Option<String>) {
        self.track = track;
        self.flush();
    }

    /// Record the daemon state; logs `detail` only when state or detail changed.
    pub fn set_state(&mut self, state: State, detail: &str, device_np_proto: Option<u8>) {
        if self.state != state || self.detail != detail || self.written.is_none() {
            let line = if state == State::Connected || state == State::Waiting && detail.is_empty() {
                detail.to_owned()
            } else {
                format!("{detail}; retrying every {}s", retry_delay(state).as_secs())
            };
            if !line.is_empty() {
                (self.log)(&line);
            }
        }
        self.state = state;
        detail.clone_into(&mut self.detail);
        self.device_np_proto = device_np_proto;
        self.flush();
    }

    /// Clean shutdown: publish "not connected" without a retry log line.
    pub fn stopped(&mut self) {
        self.state = State::Waiting;
        "stopped".clone_into(&mut self.detail);
        self.device_np_proto = None;
        self.track = None;
        self.flush();
    }

    /// The first successful engine step: only now is the device really
    /// usable (opening it succeeds even when the firmware is incompatible, so
    /// marking Connected on open would flap against Incompatible).
    pub fn step_ok(&mut self) {
        if self.state != State::Connected {
            self.set_state(State::Connected, "device found", None);
        }
    }

    pub fn failed(&mut self, err: &TransportError) {
        let (state, msg) = classify(err);
        let proto = if let TransportError::Incompatible { device_proto } = err { Some(*device_proto) } else { None };
        self.set_state(state, &msg, proto);
    }

    #[must_use]
    pub fn state(&self) -> State {
        self.state
    }

    fn flush(&mut self) {
        let sig = (self.state, self.detail.clone(), self.device_np_proto, self.source.clone(), self.track.clone());
        if self.written.as_ref() == Some(&sig) {
            return;
        }
        let f = StatusFile { state: self.state, detail: self.detail.clone(), device_np_proto: self.device_np_proto, helper_np_proto: crate::proto::NP_PROTO, source: self.source.clone(), track: self.track.clone(), pid: self.pid, updated_unix: (self.now_unix)() };
        (self.write)(&f);
        self.written = Some(sig);
    }
}

/// One-screen text for `pico-link-helper status`. `running` is the lock holder
/// (`Some(pid text)` when a daemon holds the lock).
#[must_use]
pub fn render(file: Option<&StatusFile>, running: Option<&Option<String>>) -> String {
    let mut out = String::new();
    match running {
        Some(pid) => out.push_str(&format!("daemon: running (pid {})\n", pid.as_deref().unwrap_or("unknown"))),
        None => out.push_str("daemon: not running\n"),
    }
    match file {
        None => out.push_str("no status file yet (the daemon has not run)\n"),
        Some(f) => {
            let stale = if running.is_none() { " (last known; daemon is not running)" } else { "" };
            out.push_str(&format!("state: {}{stale}\n", f.state.as_str()));
            if !f.detail.is_empty() {
                out.push_str(&format!("detail: {}\n", f.detail));
            }
            if let Some(d) = f.device_np_proto {
                out.push_str(&format!("np_proto: firmware {d}, helper {}\n", f.helper_np_proto));
            }
            if !f.source.is_empty() {
                out.push_str(&format!("source: {}\n", f.source));
            }
            out.push_str(&format!("track: {}\n", f.track.as_deref().unwrap_or("(none)")));
            out.push_str(&format!("updated: {} (unix)\n", f.updated_unix));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Harness = (Reporter, Rc<RefCell<Vec<String>>>, Rc<RefCell<Vec<StatusFile>>>);
    fn reporter() -> Harness {
        let logs = Rc::new(RefCell::new(Vec::new()));
        let writes = Rc::new(RefCell::new(Vec::new()));
        let (l, w) = (logs.clone(), writes.clone());
        let mut t = 100;
        let r = Reporter::new(Box::new(move |s| l.borrow_mut().push(s.to_owned())), Box::new(move |f| w.borrow_mut().push(f.clone())), Box::new(move || { t += 1; t }), 42);
        (r, logs, writes)
    }

    #[test]
    fn status_file_round_trips() {
        let f = StatusFile { state: State::Incompatible, detail: "d \"q\"".into(), device_np_proto: Some(2), helper_np_proto: 1, source: "AppleScript: x".into(), track: Some("Song".into()), pid: 7, updated_unix: 99 };
        assert_eq!(StatusFile::from_json(&f.to_json()), Some(f));
        let g = StatusFile { track: None, device_np_proto: None, state: State::Connected, ..StatusFile::from_json(&StatusFile { state: State::Waiting, detail: String::new(), device_np_proto: None, helper_np_proto: 1, source: String::new(), track: None, pid: 1, updated_unix: 1 }.to_json()).unwrap() };
        assert_eq!(StatusFile::from_json(&g.to_json()), Some(g));
        assert_eq!(StatusFile::from_json("not json"), None);
    }

    #[test]
    fn repeated_failures_log_and_write_once() {
        let (mut r, logs, writes) = reporter();
        for _ in 0..5 {
            r.failed(&TransportError::NotPresent);
        }
        assert_eq!(logs.borrow().len(), 1);
        assert!(logs.borrow()[0].contains("not plugged in") && logs.borrow()[0].contains("every 10s"));
        assert_eq!(writes.borrow().len(), 1);
        r.step_ok();
        r.step_ok();
        r.failed(&TransportError::NotPresent);
        assert_eq!(logs.borrow().len(), 3);
        assert_eq!(writes.borrow().len(), 3);
    }

    #[test]
    fn track_change_writes_but_does_not_log() {
        let (mut r, logs, writes) = reporter();
        r.step_ok();
        r.set_track(Some("A".into()));
        r.set_track(Some("A".into()));
        r.set_track(None);
        assert_eq!(logs.borrow().len(), 1);
        assert_eq!(writes.borrow().len(), 3);
        assert_eq!(writes.borrow()[1].track.as_deref(), Some("A"));
    }

    #[test]
    fn incompatible_logs_once_and_backs_off_to_60s() {
        let (mut r, logs, writes) = reporter();
        let e = TransportError::Incompatible { device_proto: 2 };
        for _ in 0..4 {
            r.failed(&e);
        }
        assert_eq!(r.state(), State::Incompatible);
        assert_eq!(retry_delay(r.state()), Duration::from_secs(60));
        assert_eq!(retry_delay(State::Waiting), Duration::from_secs(10));
        assert_eq!(logs.borrow().len(), 1);
        assert!(logs.borrow()[0].contains("np_proto 2") && logs.borrow()[0].contains("every 60s"));
        assert_eq!(writes.borrow().len(), 1);
        assert_eq!(writes.borrow()[0].device_np_proto, Some(2));
    }

    #[test]
    fn incompatible_open_step_fail_cycle_never_reports_connected_or_relogs() {
        let (mut r, logs, writes) = reporter();
        let e = TransportError::Incompatible { device_proto: 2 };
        // Each 60 s cycle: open succeeds (no report), first step fails.
        for _ in 0..3 {
            r.failed(&e);
            assert_eq!(r.state(), State::Incompatible);
        }
        assert_eq!(logs.borrow().len(), 1);
        assert_eq!(writes.borrow().len(), 1);
        assert!(writes.borrow().iter().all(|w| w.state != State::Connected));
        // Once the firmware is fixed, the first good step connects.
        r.step_ok();
        assert_eq!(writes.borrow().last().unwrap().state, State::Connected);
    }

    #[test]
    fn only_incompatible_waits_after_a_step_error() {
        assert_eq!(post_error_delay(State::Incompatible), Some(Duration::from_secs(60)));
        assert_eq!(post_error_delay(State::Error), None);
        assert_eq!(post_error_delay(State::Waiting), None);
    }

    #[test]
    fn first_run_messages_are_distinct() {
        assert_eq!(classify(&TransportError::NotPresent).0, State::Waiting);
        assert!(classify(&TransportError::NoNowPlayingInterface).1.contains("update the firmware"));
        assert!(classify(&TransportError::PermissionDenied).1.contains("udev"));
        assert_eq!(classify(&TransportError::Stall).0, State::Error);
    }

    #[test]
    fn data_dir_per_os() {
        assert_eq!(data_dir("macos", Some("/Users/a"), None, None).unwrap(), Path::new("/Users/a/Library/Application Support/pico-link-helper"));
        assert_eq!(data_dir("linux", Some("/home/a"), None, None).unwrap(), Path::new("/home/a/.local/state/pico-link-helper"));
        assert_eq!(data_dir("linux", Some("/home/a"), Some("/s"), None).unwrap(), Path::new("/s/pico-link-helper"));
        assert_eq!(data_dir("windows", None, None, Some("C:\\L")).unwrap(), Path::new("C:\\L").join("pico-link-helper"));
        assert_eq!(data_dir("macos", None, None, None), None);
    }

    #[test]
    fn atomic_write_creates_dirs_and_leaves_no_tmp() {
        let d = std::env::temp_dir().join(format!("plh-status-{}", std::process::id()));
        let p = d.join("sub/status.json");
        write_atomic(&p, "one").unwrap();
        write_atomic(&p, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "two");
        assert!(!d.join("sub/status.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn render_marks_stale_state_when_not_running() {
        let f = StatusFile { state: State::Connected, detail: String::new(), device_np_proto: None, helper_np_proto: 1, source: "s".into(), track: None, pid: 1, updated_unix: 5 };
        assert!(render(Some(&f), None).contains("daemon: not running") && render(Some(&f), None).contains("last known"));
        let pid = Some("123".to_owned());
        let t = render(Some(&f), Some(&pid));
        assert!(t.contains("running (pid 123)") && !t.contains("last known"));
        assert!(render(None, None).contains("no status file"));
    }
}
