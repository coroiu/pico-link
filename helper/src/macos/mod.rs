//! macOS now-playing source, layered (bead pico-link-24wp.25, finding
//! .research/findings/2026-12-06-macos-now-playing.md):
//!
//! 1. `MediaRemote` via the ungive/mediaremote-adapter perl route (any player,
//!    artwork, works on 15.4+), used when the adapter's own `test` passes.
//! 2. AppleScript for Spotify then Music, polled at 1 Hz.
//!
//! The layer is chosen once at startup (reason logged). If the perl layer
//! starts failing at run time it degrades to AppleScript, logged once.
//! Everything external goes through [`Runner`], so the layer logic is tested
//! with canned outputs and no player.

pub mod mra;
pub mod osa;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::source::{Playback, Snapshot, Source, TrackInfo};

/// Minimum spacing between real polls; the engine calls `poll` every ~100 ms.
pub const POLL_INTERVAL: Duration = Duration::from_millis(1000);
/// Artwork may arrive after the track (adapter README); retry a few times.
const ART_RETRY_EVERY: Duration = Duration::from_millis(2000);
const ART_MAX_TRIES: u8 = 5;
const PERL_FAILS_BEFORE_FALLBACK: u8 = 3;
const CMD_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ART_BYTES: usize = 8 * 1024 * 1024;

pub const PERL: &str = "/usr/bin/perl";
pub const ENV_DIR: &str = "PICO_LINK_MRA_DIR";
pub const ENV_FORCE: &str = "PICO_LINK_MAC_LAYER";
/// The mediaremote-adapter commit the release builds (kept equal to `PIN` in
/// `macos/fetch-mediaremote-adapter.sh`; a test checks it).
pub const ADAPTER_PIN: &str = "9e9dcbe4f05e322a35e818c256b3e960c3a74f28";

pub struct Out {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

pub trait Runner {
    fn run(&mut self, prog: &str, args: &[String], timeout: Duration) -> Result<Out, String>;
}

/// Real subprocesses with a hard timeout (a hung perl/osascript must not wedge
/// the helper loop).
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&mut self, prog: &str, args: &[String], timeout: Duration) -> Result<Out, String> {
        let mut child = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("spawn {prog}: {e}"))?;
        let mut so = child.stdout.take().ok_or("no stdout")?;
        let mut se = child.stderr.take().ok_or("no stderr")?;
        let t_out = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = so.by_ref().take(MAX_ART_BYTES as u64 * 2).read_to_end(&mut b);
            b
        });
        let t_err = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = se.by_ref().take(64 * 1024).read_to_end(&mut b);
            b
        });
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(s) => break Some(s),
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let stdout = t_out.join().unwrap_or_default();
        let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
        match status {
            Some(s) => Ok(Out { ok: s.success(), stdout, stderr }),
            None => Err(format!("{prog} timed out after {timeout:?}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterPaths {
    pub script: PathBuf,
    pub framework: PathBuf,
    pub test_client: PathBuf,
}

impl AdapterPaths {
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self { script: dir.join("mediaremote-adapter.pl"), framework: dir.join("MediaRemoteAdapter.framework"), test_client: dir.join("MediaRemoteAdapterTestClient") }
    }
    #[must_use]
    pub fn exists(&self) -> bool {
        self.script.is_file() && self.framework.exists() && self.test_client.is_file()
    }
    fn args(&self, cmd: &[&str]) -> Vec<String> {
        let mut a = vec![self.script.display().to_string(), self.framework.display().to_string()];
        a.extend(cmd.iter().map(|s| (*s).to_owned()));
        a
    }
}

/// Where `macos/fetch-mediaremote-adapter.sh` installs by default.
#[must_use]
pub fn default_adapter_dir(home: Option<&str>) -> Option<PathBuf> {
    home.map(|h| Path::new(h).join("Library/Application Support/pico-link-helper/mediaremote-adapter"))
}

/// `<exe dir>/../libexec/mediaremote-adapter`: where a tarball or package
/// manager install ships the prebuilt adapter next to the binary.
#[must_use]
pub fn libexec_adapter_dir(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.join("../libexec/mediaremote-adapter"))
}

/// Adapter directories in lookup order: env override, then next to the
/// binary, then App Support (developer install).
#[must_use]
pub fn adapter_candidates(dir_override: Option<&str>, exe: Option<&Path>, real_exe: Option<&Path>, home: Option<&str>) -> Vec<PathBuf> {
    let beside = exe.and_then(libexec_adapter_dir);
    // A package manager's bin/ symlink (brew) points into a Cellar that holds libexec/; only the resolved path sees it.
    let resolved = real_exe.filter(|r| Some(*r) != exe).and_then(libexec_adapter_dir);
    dir_override.map(PathBuf::from).into_iter().chain(beside).chain(resolved).chain(default_adapter_dir(home)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    MediaRemote,
    AppleScript,
}

pub struct Selection {
    pub kind: LayerKind,
    pub reason: String,
}

/// Pick the layer. `force` is `PICO_LINK_MAC_LAYER` (`mediaremote` |
/// `osascript`), `dir_override` is `PICO_LINK_MRA_DIR`.
pub fn select(runner: &mut dyn Runner, force: Option<&str>, dir_override: Option<&str>, home: Option<&str>) -> (Selection, Option<AdapterPaths>) {
    select_in(runner, force, &adapter_candidates(dir_override, None, None, home))
}

/// [`select`] over an explicit ordered candidate list: the first directory
/// holding a complete adapter wins; otherwise the first is named in the reason.
pub fn select_in(runner: &mut dyn Runner, force: Option<&str>, candidates: &[PathBuf]) -> (Selection, Option<AdapterPaths>) {
    let all: Vec<AdapterPaths> = candidates.iter().map(|d| AdapterPaths::in_dir(d)).collect();
    let paths = all.iter().find(|p| p.exists()).or_else(|| all.first()).cloned();
    let dir = candidates.first();
    let sel = |kind, reason: String| Selection { kind, reason };
    if force == Some("osascript") {
        return (sel(LayerKind::AppleScript, format!("AppleScript forced by {ENV_FORCE}")), paths);
    }
    let Some(p) = paths.filter(AdapterPaths::exists) else {
        let why = match dir {
            Some(d) => format!("AppleScript: mediaremote-adapter not installed in {} (run helper/macos/fetch-mediaremote-adapter.sh)", d.display()),
            None => "AppleScript: no HOME, mediaremote-adapter location unknown".to_owned(),
        };
        return (sel(LayerKind::AppleScript, why), None);
    };
    let mut args = p.args(&[]);
    args.insert(2, p.test_client.display().to_string());
    args.push("test".into());
    match runner.run(PERL, &args, Duration::from_secs(15)) {
        Ok(o) if o.ok => (sel(LayerKind::MediaRemote, "MediaRemote adapter self test passed".into()), Some(p)),
        Ok(o) => (sel(LayerKind::AppleScript, format!("AppleScript: adapter self test failed ({})", o.stderr.trim().lines().next().unwrap_or("nonzero exit"))), Some(p)),
        Err(e) => (sel(LayerKind::AppleScript, format!("AppleScript: adapter self test could not run ({e})")), Some(p)),
    }
}

/// Per-track artwork bookkeeping shared by both layers.
#[derive(Default)]
struct ArtState {
    key: Option<String>,
    art: Option<Vec<u8>>,
    tries: u8,
    last_try: Option<Duration>,
}

impl ArtState {
    /// Reset on a new track key. Returns true if `key` changed.
    fn track(&mut self, key: &str) -> bool {
        if self.key.as_deref() == Some(key) {
            return false;
        }
        *self = Self { key: Some(key.to_owned()), ..Self::default() };
        true
    }
    fn wants_try(&self, now: Duration) -> bool {
        self.art.is_none() && self.tries < ART_MAX_TRIES && self.last_try.is_none_or(|t| now.saturating_sub(t) >= ART_RETRY_EVERY)
    }
    /// Nothing yet and tries remain.
    fn pending(&self) -> bool {
        self.art.is_none() && self.tries < ART_MAX_TRIES
    }
    fn tried(&mut self, now: Duration) {
        self.tries += 1;
        self.last_try = Some(now);
    }
}

pub struct MacSource {
    runner: Box<dyn Runner>,
    kind: LayerKind,
    paths: Option<AdapterPaths>,
    mono: Box<dyn FnMut() -> Duration>,
    epoch_micros: Box<dyn FnMut() -> u64>,
    last_poll: Option<Duration>,
    cached: Option<Snapshot>,
    art: ArtState,
    perl_fails: u8,
    warned_denied: bool,
    last_err: Option<String>,
    reason: String,
}

impl MacSource {
    /// Select a layer with the real runner and environment; logs the reason.
    #[must_use]
    pub fn from_env() -> Self {
        let mut runner = SystemRunner;
        let exe = std::env::current_exe().ok();
        // Canonicalized ONLY for the libexec lookup; autostart keeps the unresolved path.
        let real = exe.as_deref().and_then(|e| e.canonicalize().ok());
        let cands = adapter_candidates(std::env::var(ENV_DIR).ok().as_deref(), exe.as_deref(), real.as_deref(), std::env::var("HOME").ok().as_deref());
        let (sel, paths) = select_in(&mut runner, std::env::var(ENV_FORCE).ok().as_deref(), &cands);
        eprintln!("macos source: {}", sel.reason);
        let start = Instant::now();
        let mut me = Self::new(Box::new(runner), sel.kind, paths, Box::new(move || start.elapsed()), Box::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_micros()).unwrap_or(0))));
        me.reason = sel.reason;
        me
    }

    /// Why this layer was chosen (for `status.json`).
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    #[must_use]
    pub fn new(runner: Box<dyn Runner>, kind: LayerKind, paths: Option<AdapterPaths>, mono: Box<dyn FnMut() -> Duration>, epoch_micros: Box<dyn FnMut() -> u64>) -> Self {
        Self { runner, kind, paths, mono, epoch_micros, last_poll: None, cached: None, art: ArtState::default(), perl_fails: 0, warned_denied: false, last_err: None, reason: String::new() }
    }

    #[must_use]
    pub fn kind(&self) -> LayerKind {
        self.kind
    }

    fn warn_once(&mut self, msg: String) {
        if self.last_err.as_deref() != Some(&msg) {
            eprintln!("macos source: {msg}");
            self.last_err = Some(msg);
        }
    }

    fn poll_perl(&mut self, now: Duration) -> Result<Option<Snapshot>, String> {
        let paths = self.paths.clone().ok_or("no adapter paths")?;
        let epoch = (self.epoch_micros)();
        let o = self.runner.run(PERL, &paths.args(&["get", "--micros", "--no-artwork"]), CMD_TIMEOUT)?;
        if !o.ok {
            return Err(format!("adapter get failed: {}", o.stderr.trim().lines().next().unwrap_or("nonzero exit")));
        }
        let Some(p) = mra::parse_get(&String::from_utf8_lossy(&o.stdout), epoch)? else { return Ok(None) };
        let mut snap = p.snapshot;
        self.art.track(&snap.track.key);
        if self.art.wants_try(now) {
            self.art.tried(now);
            // Full `get` carries the (large) artwork; only on a new track, and
            // retried until it shows up.
            let o = self.runner.run(PERL, &paths.args(&["get", "--micros"]), CMD_TIMEOUT)?;
            if o.ok {
                if let Ok(Some(full)) = mra::parse_get(&String::from_utf8_lossy(&o.stdout), epoch) {
                    if full.snapshot.track.key == snap.track.key {
                        self.art.art = full.art;
                    }
                }
            }
        }
        snap.track.art = self.art.art.clone();
        snap.track.art_pending = self.art.pending();
        Ok(Some(snap))
    }

    fn poll_osa(&mut self, now: Duration) -> Option<Snapshot> {
        let mut best: Option<osa::Sample> = None;
        for app in [osa::App::Spotify, osa::App::Music] {
            let o = match self.runner.run("/usr/bin/osascript", &["-e".to_owned(), app.script()], CMD_TIMEOUT) {
                Ok(o) => o,
                Err(e) => {
                    self.warn_once(e);
                    continue;
                }
            };
            if !o.ok {
                if o.stderr.contains("-1743") {
                    if !self.warned_denied {
                        self.warned_denied = true;
                        eprintln!("macos source: Automation permission for {} denied; allow it in System Settings > Privacy & Security > Automation", app.name());
                    }
                } else {
                    self.warn_once(format!("osascript {}: {}", app.name(), o.stderr.trim()));
                }
                continue;
            }
            match osa::parse(app, &String::from_utf8_lossy(&o.stdout)) {
                Ok(osa::Reading::Track(s)) => {
                    if best.as_ref().is_none_or(|b| b.playback != Playback::Playing && s.playback == Playback::Playing) {
                        best = Some(*s);
                    }
                }
                Ok(_) => {}
                Err(e) => self.warn_once(e),
            }
        }
        let s = best?;
        let key = format!("{}|{}|{}|{}|{}", s.app.name(), s.id, s.artist, s.title, s.duration_ms.unwrap_or(0));
        self.art.track(&key);
        if self.art.wants_try(now) {
            self.art.tried(now);
            self.art.art = self.fetch_osa_art(&s);
        }
        Some(Snapshot {
            track: TrackInfo { key, title: s.title, artist: s.artist, duration_ms: s.duration_ms, art: self.art.art.clone(), art_pending: self.art.pending() },
            playback: s.playback,
            position_ms: s.position_ms,
            rate_permille: if s.playback == Playback::Playing { 1000 } else { 0 },
        })
    }

    fn fetch_osa_art(&mut self, s: &osa::Sample) -> Option<Vec<u8>> {
        match s.app {
            osa::App::Spotify => {
                let url = s.art_url.as_ref()?;
                if !url.starts_with("https://") {
                    return None;
                }
                let args = ["-sSfL", "-m", "5", "--max-filesize", "5000000", "--proto", "=https", url.as_str()].map(str::to_owned);
                self.runner.run("/usr/bin/curl", &args, Duration::from_secs(8)).ok().filter(|o| o.ok && !o.stdout.is_empty()).map(|o| o.stdout)
            }
            osa::App::Music => {
                let path = std::env::temp_dir().join(format!("pico-link-helper-art-{}", std::process::id()));
                let p = path.display().to_string();
                let o = self.runner.run("/usr/bin/osascript", &["-e".to_owned(), osa::music_art_script(&p)], CMD_TIMEOUT).ok()?;
                let bytes = (o.ok && String::from_utf8_lossy(&o.stdout).trim() == "ok").then(|| std::fs::read(&path).ok()).flatten();
                let _ = std::fs::remove_file(&path);
                bytes.filter(|b| !b.is_empty())
            }
        }
    }
}

impl Source for MacSource {
    fn poll(&mut self) -> Option<Snapshot> {
        let now = (self.mono)();
        if self.last_poll.is_some_and(|t| now.saturating_sub(t) < POLL_INTERVAL) {
            return self.cached.clone();
        }
        self.last_poll = Some(now);
        if self.kind == LayerKind::MediaRemote {
            match self.poll_perl(now) {
                Ok(s) => {
                    self.perl_fails = 0;
                    self.cached = s;
                    return self.cached.clone();
                }
                Err(e) => {
                    self.perl_fails += 1;
                    self.warn_once(format!("mediaremote layer: {e}"));
                    if self.perl_fails < PERL_FAILS_BEFORE_FALLBACK {
                        return self.cached.clone();
                    }
                    eprintln!("macos source: mediaremote layer failed {} times; falling back to AppleScript", self.perl_fails);
                    self.kind = LayerKind::AppleScript;
                    self.art = ArtState::default();
                }
            }
        }
        self.cached = self.poll_osa(now);
        self.cached.clone()
    }
}

#[cfg(test)]
mod tests;
