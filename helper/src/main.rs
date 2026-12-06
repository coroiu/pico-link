//! CLI.
//! - `pico-link-helper demo [SECS_PER_TRACK]` plays a scripted track list at
//!   the device so it can be exercised before a real adapter exists.
//! - `pico-link-helper macos [--dry-run]` feeds the real macOS now-playing
//!   session; `--dry-run` uses no USB and prints what would be sent.
//!
//! Reconnects when the device (or iface 7) is absent; exits cleanly on Ctrl-C
//! or when a scripted source ends. One helper per user (single-instance lock).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pico_link_helper::dryrun::DryRunTransport;
use pico_link_helper::lock;
use pico_link_helper::macos::MacSource;
use pico_link_helper::source::{FakeSource, Playback, Snapshot, Source};
use pico_link_helper::sync::Engine;
use pico_link_helper::transport::{self, UsbTransport};

const TICK: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_secs(10);

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("demo") => {
            let each = args.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(20);
            run_demo(Duration::from_secs(each));
        }
        Some("macos") => {
            let dry = args.next().as_deref() == Some("--dry-run");
            run_macos(dry);
        }
        _ => {
            eprintln!("usage: pico-link-helper demo [SECS_PER_TRACK]\n       pico-link-helper macos [--dry-run]");
            std::process::exit(2);
        }
    }
}

fn take_lock() -> lock::InstanceLock {
    match lock::acquire(&lock::default_path()) {
        Ok(l) => l,
        Err(lock::LockError::Held { pid }) => {
            eprintln!("another pico-link-helper is already running (pid {}); exiting", pid.as_deref().unwrap_or("unknown"));
            std::process::exit(1);
        }
        Err(lock::LockError::Io(e)) => {
            eprintln!("cannot take the single-instance lock: {e}");
            std::process::exit(1);
        }
    }
}

/// Wraps a source and prints each distinct snapshot (dry-run visibility).
struct Logging<S: Source>(S, Option<(String, Playback, Option<bool>)>);

impl<S: Source> Source for Logging<S> {
    fn poll(&mut self) -> Option<Snapshot> {
        let s = self.0.poll();
        let sig = s.as_ref().map(|s| (s.track.key.clone(), s.playback, Some(s.track.art.is_some())));
        if sig != self.1 {
            match &s {
                Some(s) => println!("source: {:?} {:?} / {:?} pos={:?}ms dur={:?}ms art={}", s.playback, s.track.title, s.track.artist, s.position_ms, s.track.duration_ms, s.track.art.as_ref().map_or_else(|| "none".to_owned(), |a| format!("{} bytes", a.len()))),
                None => println!("source: nothing playing"),
            }
            self.1 = sig;
        }
        s
    }
}

fn run_macos(dry: bool) {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    ctrlc::set_handler(move || s2.store(true, Ordering::SeqCst)).expect("ctrl-c handler");
    let _lock = (!dry).then(take_lock);
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() | 1);
    let start = Instant::now();
    let mut src = Logging(MacSource::from_env(), None);
    if dry {
        let mut e = Engine::new(DryRunTransport::default(), "Mac", nonce);
        while !stop.load(Ordering::SeqCst) {
            if e.step(&mut src, start.elapsed()).is_err() {
                break;
            }
            std::thread::sleep(TICK);
        }
        e.shutdown();
        return;
    }
    let mut engine: Option<Engine<UsbTransport>> = None;
    let mut last_open_err: Option<transport::TransportError> = None;
    while !stop.load(Ordering::SeqCst) {
        let Some(e) = engine.as_mut() else {
            match transport::try_open() {
                Ok(t) => {
                    eprintln!("device found");
                    last_open_err = None;
                    engine = Some(Engine::new(t, "Mac", nonce));
                }
                Err(err) => {
                    if last_open_err.as_ref() != Some(&err) {
                        eprintln!("{err}; retrying every {}s", RETRY.as_secs());
                        last_open_err = Some(err);
                    }
                    std::thread::sleep(RETRY);
                }
            }
            continue;
        };
        if let Err(err) = e.step(&mut src, start.elapsed()) {
            eprintln!("transport error: {err:?}; reconnecting");
            engine = None;
            continue;
        }
        std::thread::sleep(TICK);
    }
    if let Some(mut e) = engine {
        e.shutdown();
    }
}

fn run_demo(each: Duration) {
    let _lock = take_lock();
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    ctrlc::set_handler(move || s2.store(true, Ordering::SeqCst)).expect("ctrl-c handler");
    let mut src = FakeSource::demo(each);
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() | 1);
    let start = Instant::now();
    let mut last = start;
    let mut engine: Option<Engine<UsbTransport>> = None;
    let mut last_open_err: Option<transport::TransportError> = None;
    while !stop.load(Ordering::SeqCst) {
        let Some(e) = engine.as_mut() else {
            match transport::try_open() {
                Ok(t) => {
                    eprintln!("device found");
                    last_open_err = None;
                    engine = Some(Engine::new(t, "Demo", nonce));
                }
                Err(err) => {
                    if last_open_err.as_ref() != Some(&err) {
                        eprintln!("{err}; retrying every {}s", RETRY.as_secs());
                        last_open_err = Some(err);
                    }
                    std::thread::sleep(RETRY);
                }
            }
            continue;
        };
        let now = Instant::now();
        src.advance(now - last);
        last = now;
        if let Err(err) = e.step(&mut src, now - start) {
            eprintln!("transport error: {err:?}; reconnecting");
            engine = None;
            continue;
        }
        if pico_link_helper::source::Source::poll(&mut src).is_none() {
            break;
        }
        std::thread::sleep(TICK);
    }
    if let Some(mut e) = engine {
        e.shutdown();
    }
}
