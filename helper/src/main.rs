//! CLI.
//! - `pico-link-helper run [--dry-run]` feeds the platform's now-playing
//!   session at the device. This is what service files invoke (they never name
//!   a platform). `--dry-run` uses no USB and prints what would be sent.
//! - `status` prints what the daemon published (never opens USB).
//! - `autostart on|off` installs/removes the login service (macOS only so far).
//! - `--version` prints the helper version, `np_proto` and the adapter pin.
//! - `demo [SECS_PER_TRACK]` plays a scripted track list at the device.
//! - `macos [--dry-run]` is the older spelling of `run` on macOS.
//!
//! Reconnects when the device (or iface 7) is absent; exits cleanly on Ctrl-C
//! or when a scripted source ends. One helper per user (single-instance lock;
//! a second copy exits 0 so a service manager does not respawn it).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pico_link_helper::autostart;
use pico_link_helper::bg::BackgroundSource;
use pico_link_helper::dryrun::DryRunTransport;
use pico_link_helper::lock;
use pico_link_helper::macos::{self, MacSource, SystemRunner};
use pico_link_helper::proto::NP_PROTO;
use pico_link_helper::source::{FakeSource, Playback, Snapshot, Source};
use pico_link_helper::status::{self, Reporter, StatusFile};
use pico_link_helper::sync::Engine;
use pico_link_helper::transport::{self, UsbTransport};

const TICK: Duration = Duration::from_millis(100);
/// Sleep slice so Ctrl-C/SIGTERM is noticed during a long (60 s) back-off.
const SLICE: Duration = Duration::from_millis(200);

const USAGE: &str = "usage: pico-link-helper run [--dry-run]\n       pico-link-helper status\n       pico-link-helper autostart on|off\n       pico-link-helper --version\n       pico-link-helper demo [SECS_PER_TRACK]";

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("run" | "macos") => {
            let dry = args.next().as_deref() == Some("--dry-run");
            if cfg!(target_os = "macos") {
                run_macos(dry);
            } else {
                eprintln!("run: no now-playing source for {} yet (macOS only; see bead pico-link-24wp.8)", std::env::consts::OS);
                std::process::exit(1);
            }
        }
        Some("status") => print_status(),
        Some("autostart") => {
            let on = match args.next().as_deref() {
                Some("on") => true,
                Some("off") => false,
                _ => usage(),
            };
            autostart_cmd(on);
        }
        Some("--version" | "-V" | "version") => println!("pico-link-helper {}\nnp_proto {NP_PROTO}\nmediaremote-adapter pin {}", env!("CARGO_PKG_VERSION"), macos::ADAPTER_PIN),
        Some("demo") => {
            let each = args.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(20);
            run_demo(Duration::from_secs(each));
        }
        _ => usage(),
    }
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn print_status() {
    let file = status::default_status_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| StatusFile::from_json(&s));
    let running = lock::holder(&lock::default_path());
    print!("{}", status::render(file.as_ref(), running.as_ref()));
}

fn autostart_cmd(on: bool) {
    let home = std::env::var("HOME").ok();
    // Not canonicalized: a package-manager symlink (brew's bin/) must stay in the plist so it survives upgrades.
    let exe = std::env::current_exe().ok();
    let env = home.as_deref().zip(exe).map(|(h, e)| autostart::Env::for_home(std::path::Path::new(h), e, std::env::var(autostart::ENV_LABEL).ok().as_deref()));
    match autostart::run(on, env.as_ref(), &mut SystemRunner, std::env::consts::OS) {
        Ok(m) => println!("{m}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

fn take_lock() -> lock::InstanceLock {
    match lock::acquire(&lock::default_path()) {
        Ok(l) => l,
        Err(lock::LockError::Held { pid }) => {
            // Exit 0: launchd's KeepAlive SuccessfulExit=false must not respawn this.
            eprintln!("another pico-link-helper is already running (pid {}); exiting", pid.as_deref().unwrap_or("unknown"));
            std::process::exit(0);
        }
        Err(lock::LockError::Io(e)) => {
            eprintln!("cannot take the single-instance lock: {e}");
            std::process::exit(1);
        }
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn nonce() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() | 1)
}

fn reporter() -> Reporter {
    let path = status::default_status_path();
    Reporter::new(
        Box::new(|m| eprintln!("{m}")),
        Box::new(move |f| {
            if let Some(p) = &path {
                if let Err(e) = status::write_atomic(p, &f.to_json()) {
                    eprintln!("cannot write {}: {e}", p.display());
                }
            }
        }),
        Box::new(unix_now),
        std::process::id(),
    )
}

fn stop_flag() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    ctrlc::set_handler(move || s2.store(true, Ordering::SeqCst)).expect("ctrl-c handler");
    stop
}

fn nap(total: Duration, stop: &AtomicBool) {
    let end = Instant::now() + total;
    while !stop.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(SLICE.min(end - Instant::now()));
    }
}

/// Wraps a source: prints each distinct snapshot and tells the reporter the track.
struct Logging<S: Source>(S, Option<(String, Playback, Option<bool>)>, Option<std::rc::Rc<std::cell::RefCell<Reporter>>>);

impl<S: Source> Source for Logging<S> {
    fn poll(&mut self) -> Option<Snapshot> {
        let s = self.0.poll();
        let sig = s.as_ref().map(|s| (s.track.key.clone(), s.playback, Some(s.track.art.is_some())));
        if sig != self.1 {
            match &s {
                Some(s) => eprintln!("source: {:?} {:?} / {:?} pos={:?}ms dur={:?}ms art={}", s.playback, s.track.title, s.track.artist, s.position_ms, s.track.duration_ms, s.track.art.as_ref().map_or_else(|| "none".to_owned(), |a| format!("{} bytes", a.len()))),
                None => eprintln!("source: nothing playing"),
            }
            if let Some(r) = &self.2 {
                r.borrow_mut().set_track(s.as_ref().map(|s| s.track.title.clone()));
            }
            self.1 = sig;
        }
        s
    }
}

fn run_macos(dry: bool) {
    let stop = stop_flag();
    let _lock = (!dry).then(take_lock);
    let nonce = nonce();
    let start = Instant::now();
    // The source (perl/osascript/curl, up to 8 s per call) runs on its own
    // thread so a slow art fetch never stalls the heartbeat (bead ytto).
    // `MacSource` is built on the worker (it is not `Send`); the layer reason comes back by channel.
    let (reason_tx, reason_rx) = std::sync::mpsc::channel();
    let mac = BackgroundSource::spawn(
        move || {
            let m = MacSource::from_env();
            let _ = reason_tx.send(m.reason().to_owned());
            m
        },
        Duration::from_millis(250),
    );
    let reason = match pico_link_helper::bg::startup_reason(reason_rx.recv_timeout(Duration::from_secs(20))) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("helper: {e}");
            std::process::exit(1);
        }
    };
    if dry {
        let mut src = Logging(mac, None, None);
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
    let rep = std::rc::Rc::new(std::cell::RefCell::new(reporter()));
    rep.borrow_mut().set_source(&reason);
    let mut src = Logging(mac, None, Some(rep.clone()));
    drive(&mut src, nonce, start, &stop, &rep);
    rep.borrow_mut().stopped();
}

/// The reconnect loop for `run`.
fn drive(src: &mut dyn Source, nonce: u32, start: Instant, stop: &AtomicBool, rep: &std::cell::RefCell<Reporter>) {
    let mut engine: Option<Engine<UsbTransport>> = None;
    while !stop.load(Ordering::SeqCst) {
        let Some(e) = engine.as_mut() else {
            match transport::try_open() {
                Ok(t) => engine = Some(Engine::new(t, "Mac", nonce)),
                Err(err) => {
                    rep.borrow_mut().failed(&err);
                    let d = status::retry_delay(rep.borrow().state());
                    nap(d, stop);
                }
            }
            continue;
        };
        if let Err(err) = e.step(src, start.elapsed()) {
            rep.borrow_mut().failed(&err);
            engine = None;
            let d = status::post_error_delay(rep.borrow().state());
            if let Some(d) = d {
                nap(d, stop);
            }
            continue;
        }
        rep.borrow_mut().step_ok();
        std::thread::sleep(TICK);
    }
    if let Some(mut e) = engine {
        e.shutdown();
    }
}

/// Lets the demo loop advance the script while the engine polls it.
struct Shared<'a>(&'a std::cell::RefCell<FakeSource>);

impl Source for Shared<'_> {
    fn poll(&mut self) -> Option<Snapshot> {
        self.0.borrow_mut().poll()
    }
}

fn run_demo(each: Duration) {
    let _lock = take_lock();
    let stop = stop_flag();
    let rep = std::cell::RefCell::new(reporter());
    rep.borrow_mut().set_source("demo (scripted)");
    let cell = std::cell::RefCell::new(FakeSource::demo(each));
    drive_demo(&mut Shared(&cell), &cell, nonce(), &stop, &rep);
}

fn drive_demo(src: &mut dyn Source, cell: &std::cell::RefCell<FakeSource>, nonce: u32, stop: &AtomicBool, rep: &std::cell::RefCell<Reporter>) {
    let start = Instant::now();
    let mut last = start;
    let mut engine: Option<Engine<UsbTransport>> = None;
    while !stop.load(Ordering::SeqCst) {
        let Some(e) = engine.as_mut() else {
            match transport::try_open() {
                Ok(t) => engine = Some(Engine::new(t, "Demo", nonce)),
                Err(err) => {
                    rep.borrow_mut().failed(&err);
                    let d = status::retry_delay(rep.borrow().state());
                    nap(d, stop);
                }
            }
            continue;
        };
        let now = Instant::now();
        cell.borrow_mut().advance(now - last);
        last = now;
        if let Err(err) = e.step(src, now - start) {
            rep.borrow_mut().failed(&err);
            engine = None;
            let d = status::post_error_delay(rep.borrow().state());
            if let Some(d) = d {
                nap(d, stop);
            }
            continue;
        }
        rep.borrow_mut().step_ok();
        if src.poll().is_none() {
            break;
        }
        std::thread::sleep(TICK);
    }
    if let Some(mut e) = engine {
        e.shutdown();
    }
}
