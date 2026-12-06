//! CLI. `pico-link-helper demo [SECS_PER_TRACK]` plays a scripted track list
//! at the device so it can be exercised before a real adapter exists.
//! Reconnects when the device (or iface 7) is absent; exits cleanly on Ctrl-C
//! or when the script ends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pico_link_helper::source::FakeSource;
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
        _ => {
            eprintln!("usage: pico-link-helper demo [SECS_PER_TRACK]\n(real source adapters are separate follow-up work)");
            std::process::exit(2);
        }
    }
}

fn run_demo(each: Duration) {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    ctrlc::set_handler(move || s2.store(true, Ordering::SeqCst)).expect("ctrl-c handler");
    let mut src = FakeSource::demo(each);
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() | 1);
    let start = Instant::now();
    let mut last = start;
    let mut engine: Option<Engine<UsbTransport>> = None;
    while !stop.load(Ordering::SeqCst) {
        let Some(e) = engine.as_mut() else {
            match transport::try_open() {
                Some(t) => {
                    eprintln!("device found");
                    engine = Some(Engine::new(t, "Demo", nonce));
                }
                None => {
                    eprintln!("no device / iface 7; retrying in {}s", RETRY.as_secs());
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
