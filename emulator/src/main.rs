//! The `desktop` binary: the emulator entry point for the two host run
//! modes (windowed, headless). Both modes share the exact same
//! `pico_link_core::App` + `pico_link_core::run` loop; they differ only in which
//! concrete `DisplaySurface`/`InputSource` they hand to a
//! `platform::HostPlatform`.
//!
//! # Usage
//!
//! Windowed (default): `cargo run --bin desktop --target <host-triple>`
//!
//! Headless: `cargo run --bin desktop --target <host-triple> -- --headless
//! [--dump-png PATH] [--frames N]`. All modes take `--panel WxH` (`240x240`
//! default, or `320x240`). `--battery N` (0..=100) injects a headphone
//! battery reading at startup (bead `pico-link-6cd0.4`), for screenshots.
//! `--art-preview cover|split|home|menu|devices|settings [--art666]` shows one
//! frame with synthetic album art instead of running the app (window until
//! closed, or `--headless --dump-png PATH`): the idle now-playing view, or a
//! screen over the art's field. `--art666` composes it as an 18-bit panel
//! would (see `emulator::art_preview`).
//! `--dump-png` writes the framebuffer as
//! a PNG after `N` frames (default 1) and exits — the fast path for
//! automated/agent verification. Without `--dump-png`, headless mode runs
//! the loop until an HTTP shutdown, driven entirely over HTTP: `POST
//! /api/input` injects a `NavIntent` (drained every frame by
//! `platform::HttpInput`, the `InputSource` for this mode) and `GET
//! /api/screenshot` returns a PNG of whatever `platform::
//! SharedHeadlessSurface` most recently had flushed to it — the same
//! `HeadlessSurface` PNG path `--dump-png` uses, just shared with the HTTP
//! server thread instead of read once at loop exit. This is how an agent
//! drives and observes the shell with no window and no hardware.
//!
//! The HTTP server (`POST /api/input`, `GET /api/screenshot`, `POST
//! /api/shutdown`) runs in both modes. `/api/screenshot` only does
//! anything in headless mode (404 otherwise); `/api/input` is always
//! accepted, but windowed mode's `WindowedInput` never drains the queue it
//! feeds, so injecting there is a harmless no-op.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pico_link_core::app::{Event, StoreStatus};
use pico_link_core::platform::{Clock, DisplaySurface, Platform};
use pico_link_core::{run::Runner, App, DisplaySettings, ScreenBrightness};
use emulator::art_preview::{ArtPreview, PreviewFrame};
use emulator::xfade_preview::XfadePreview;
use emulator::desktop::HttpServer;
use emulator::fake_voice::{FakeVoice, FAKE_VOICE_STATES};
use emulator::fake_volume::FakeVolume;
use pico_link_core::input::NavIntent;
use emulator::platform::{FileStorage, HeadlessSurface, HostPlatform, HttpInput, MinifbSurface, RecordingPowerControl, SharedHeadlessSurface, WindowedInput};
use emulator::panel_arg::panel_from_args;
use minifb::{Window, WindowOptions};

const WINDOW_SCALE: u32 = 3;
/// ~30fps: light on CPU for a background/agent-driven headless run.
const FRAME_BUDGET: Duration = Duration::from_millis(33);

struct Args {
    headless: bool,
    dump_png: Option<String>,
    frames: u32,
    /// `--panel WxH`; default 240x240 (Waveshare Pico-LCD-1.3).
    width: u32,
    height: u32,
    /// `--battery N`: headphone battery percent injected at startup.
    battery: Option<u8>,
    art_preview: Option<ArtPreview>,
    /// `--xfade push|scale [PERIOD_MS]`: play the cover transition.
    xfade: Option<XfadePreview>,
    /// `--voice STATE`: fake a connected headset with HD voice.
    voice: Option<String>,
    /// `--volume PERCENT`: the starting volume (default 50).
    volume: u8,
    /// `--knob DETENTS`: turn the knob at startup, positive is clockwise.
    knob: i16,
    /// `--knob-only`: no Left/Right, as on the custom board.
    knob_only: bool,
    /// `--phone-ask`: a phone is asking to pair at startup (the Allow/Ignore modal).
    phone_ask: bool,
}

fn parse_args() -> Args {
    let raw: Vec<String> = std::env::args().collect();
    let headless = raw.iter().any(|a| a == "--headless");
    let dump_png = raw
        .iter()
        .position(|a| a == "--dump-png")
        .and_then(|i| raw.get(i + 1))
        .cloned();
    let frames = raw
        .iter()
        .position(|a| a == "--frames")
        .and_then(|i| raw.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let (width, height) = panel_from_args(&raw).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    let battery = raw
        .iter()
        .position(|a| a == "--battery")
        .and_then(|i| raw.get(i + 1))
        .map(|s| match s.parse::<u8>() {
            Ok(p) if p <= 100 => p,
            _ => {
                eprintln!("--battery takes 0..=100, got {s:?}");
                std::process::exit(2);
            }
        });
    let art_preview = ArtPreview::from_args(&raw).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    let xfade = XfadePreview::from_args(&raw).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    let voice = raw.iter().position(|a| a == "--voice").and_then(|i| raw.get(i + 1)).cloned();
    if voice.as_deref().is_some_and(|v| FakeVoice::from_name(v).is_none()) {
        eprintln!("--voice takes {FAKE_VOICE_STATES}");
        std::process::exit(2);
    }
    let number = |flag: &str, default: i16| {
        raw.iter().position(|a| a == flag).map_or(default, |i| {
            raw.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or_else(|| {
                eprintln!("{flag} takes a number");
                std::process::exit(2);
            })
        })
    };
    let volume = u8::try_from(number("--volume", 50).clamp(0, 100)).unwrap_or(50);
    let knob = number("--knob", 0);
    let knob_only = raw.iter().any(|a| a == "--knob-only");
    let phone_ask = raw.iter().any(|a| a == "--phone-ask");
    Args { headless, dump_png, frames, width, height, battery, art_preview, xfade, voice, volume, knob, knob_only, phone_ask }
}

fn main() {
    let args = parse_args();

    if let Some(preview) = args.xfade {
        show_xfade(preview, &args);
        return;
    }

    if let Some(preview) = args.art_preview {
        show_art_preview(preview, &args);
        return;
    }

    println!("Starting desktop emulator ({} mode)...", if args.headless { "headless" } else { "windowed" });

    let mut server = HttpServer::new("127.0.0.1:8080").expect("Failed to start HTTP server");
    let shutdown_signal = server.get_shutdown_signal();
    let input_queue = server.get_input_queue_ref();

    // The headless screenshot surface has to be created here (before the
    // server is moved into its request-loop thread below) so the same
    // `Arc<Mutex<HeadlessSurface>>` can be registered on `server` *and*
    // handed to `run_headless`'s `HostPlatform` — that shared handle is
    // what lets `GET /api/screenshot` (served on the HTTP thread) see
    // frames the render loop (on this thread) flushes. Windowed mode never
    // constructs one, so `/api/screenshot` there stays 404.
    let screenshot_surface = if args.headless {
        let surface = SharedHeadlessSurface::new();
        server.set_screenshot_surface(surface.handle());
        Some(surface)
    } else {
        None
    };

    let kv_storage = FileStorage::new_default().expect("Failed to open kv store");

    // The persisted screensaver dim/off + timeout setting, loaded once here
    // before `kv_storage` is moved into whichever `HostPlatform` gets built
    // below. Defaults to `Off`/1 min if never explicitly saved (or only the
    // legacy `IdlePowerSetting` key was -- see `DisplaySettings::load`).
    //
    // Unlike a future on-device build (where the live Settings screen's
    // picks apply immediately via `Runner::step`'s
    // `take_display_settings_to_apply`), this baked `idle_timeout`/
    // `deep_sleep_timeout` pair only matters for `run`'s *very first*
    // `IdlePolicy` construction -- `app.set_display_settings` below seeds
    // the same value into the live `App`, so a pick made in the emulator's
    // own Settings screen still takes effect immediately, exactly like the
    // real device.
    let display_settings = DisplaySettings::load(&kv_storage);
    let screen_brightness = ScreenBrightness::load(&kv_storage);
    let idle_timeout = display_settings.idle_timeout();
    let deep_sleep_timeout = display_settings.deep_sleep_timeout();

    std::thread::spawn(move || {
        println!("HTTP server running on http://127.0.0.1:8080");
        println!("Endpoints:");
        println!("  POST /api/input - Inject a NavIntent (JSON; headless mode only takes effect)");
        println!("  GET  /api/screenshot - PNG of the current framebuffer (headless mode only)");
        println!("  POST /api/shutdown - Shutdown emulator");
        loop {
            if let Err(e) = server.handle_request() {
                eprintln!("HTTP server error: {e}");
            }
        }
    });

    let mut app = App::new(args.width, args.height);
    app.set_display_settings(display_settings);
    app.set_screen_brightness(screen_brightness);
    app.set_knob_only_input(args.knob_only);
    // An empty preset store, as the firmware reports at boot: without it
    // "New effect" stays gated.
    app.handle_event(Event::PresetStoreLoaded { count: 0, status: StoreStatus::FirstBoot, next_id: 1 });
    if let Some(percent) = args.battery {
        app.handle_event(Event::BatteryChanged { percent: Some(percent) });
    }

    let fake_voice = args.voice.as_deref().and_then(FakeVoice::from_name);
    if let Some(fake) = &fake_voice {
        fake.seed(&mut app);
    }

    if args.phone_ask {
        // The phones snapshot as C reports it with request 1 held: pushes the modal, as on the device.
        app.handle_event(Event::PhonesChanged { window_open: false, confirm_gen: 1, phones: Vec::new() });
    }

    let volume = FakeVolume::seed(&mut app, args.volume);
    let detent = if args.knob < 0 { NavIntent::KnobCcw } else { NavIntent::KnobCw };
    app.handle_input(vec![detent; usize::from(args.knob.unsigned_abs())]);

    // The `PowerControl` capability, shared by both run modes the same way
    // any other capability field would be (only one branch below actually
    // moves it into a `HostPlatform`).
    let power = RecordingPowerControl::new();

    if args.headless {
        let surface = screenshot_surface.expect("headless mode always constructs a screenshot surface above");
        // Keep a second handle to the same `HeadlessSurface` around:
        // `surface` itself is about to be moved into `platform`, but
        // `--dump-png` still needs to read the final frame back out after
        // the loop stops.
        let surface_handle = surface.handle();
        let mut platform = HostPlatform::new(surface, HttpInput::new(input_queue), kv_storage, power);
        run_headless(&mut platform, &mut app, &shutdown_signal, &surface_handle, &args, idle_timeout, deep_sleep_timeout, (fake_voice, volume));
    } else {
        run_windowed(&mut app, (args.width, args.height), kv_storage, &shutdown_signal, power, idle_timeout, deep_sleep_timeout, (fake_voice, volume));
    }

    println!("Emulator closed.");
}

fn show_art_preview(preview: ArtPreview, args: &Args) {
    let frame = preview.render(args.width, args.height);
    if args.headless {
        let Some(path) = &args.dump_png else {
            eprintln!("--art-preview --headless needs --dump-png PATH");
            std::process::exit(2);
        };
        let mut surface = HeadlessSurface::new();
        match &frame {
            PreviewFrame::Rgb565(fb) => surface.flush(fb).unwrap_or_else(|e| match e {}),
            PreviewFrame::Rgb888 { width, height, pixels } => surface.present_rgb888(*width, *height, pixels),
        }
        surface.save_png(path).expect("failed to save headless PNG");
        println!("Wrote art preview to {path}");
        return;
    }
    let window = open_window(args.width, args.height);
    let mut display = MinifbSurface::new(Rc::clone(&window), args.width, args.height, WINDOW_SCALE);
    while window.borrow().is_open() {
        let shown = match &frame {
            PreviewFrame::Rgb565(fb) => display.flush(fb),
            PreviewFrame::Rgb888 { pixels, .. } => display.present_rgb888(pixels),
        };
        shown.expect("failed to update the window");
    }
}

/// Holds on a finished cover between transitions in the window.
const XFADE_HOLD: Duration = Duration::from_millis(900);

/// `--xfade`: headless writes `PATH-NN.png` for steps 0..=N of one transition
/// (`--dump-png PATH`); windowed loops A -> B -> A at the chosen frame period.
fn show_xfade(preview: XfadePreview, args: &Args) {
    let scene = XfadePreview::scene(args.width, args.height);
    let (w, h) = scene.size();
    if args.headless {
        let Some(path) = &args.dump_png else {
            eprintln!("--xfade --headless needs --dump-png PREFIX (writes PREFIX-00.png ...)");
            std::process::exit(2);
        };
        let mut surface = HeadlessSurface::new();
        for k in 0..=preview.steps {
            surface.present_rgb888(w, h, &scene.frame(preview, 0, k));
            surface.save_png(format!("{path}-{k:02}.png")).expect("failed to save PNG");
        }
        println!("Wrote {} frames to {path}-NN.png ({:?}, {} steps)", preview.steps + 1, preview.variant, preview.steps);
        return;
    }
    let window = open_window(w, h);
    let mut display = MinifbSurface::new(Rc::clone(&window), w, h, WINDOW_SCALE);
    let period = Duration::from_millis(u64::from(preview.period_ms));
    println!("{:?}, {} steps, {} ms/step = {} ms per transition. Close the window to stop.", preview.variant, preview.steps, preview.period_ms, u64::from(preview.steps) * u64::from(preview.period_ms));
    let mut from = 0;
    while window.borrow().is_open() {
        let rest = scene.frame(preview, from, 0);
        let hold_until = std::time::Instant::now() + XFADE_HOLD;
        while window.borrow().is_open() && std::time::Instant::now() < hold_until {
            display.present_rgb888(&rest).expect("failed to update the window");
        }
        // Compose ahead of the deadline: the host is far faster than the device,
        // so only the period is under test, not the compose time.
        let frames: Vec<Vec<u8>> = (1..=preview.steps).map(|k| scene.frame(preview, from, k)).collect();
        let mut next = std::time::Instant::now();
        for frame in &frames {
            next += period;
            if let Some(wait) = next.checked_duration_since(std::time::Instant::now()) {
                std::thread::sleep(wait);
            }
            display.present_rgb888(frame).expect("failed to update the window");
        }
        from ^= 1;
    }
}

fn open_window(width: u32, height: u32) -> Rc<RefCell<Window>> {
    let mut window = Window::new(
        "Pico Link - Desktop Emulator",
        (width * WINDOW_SCALE) as usize,
        (height * WINDOW_SCALE) as usize,
        WindowOptions::default(),
    )
    .unwrap_or_else(|e| panic!("Unable to create window: {e}"));
    window.set_target_fps(60);
    Rc::new(RefCell::new(window))
}

/// The fake firmware sides that run between frames.
type Fakes = (Option<FakeVoice>, FakeVolume);

/// `pico_link_core::run`, plus the fake firmware between frames.
fn run_with_fake<P: Platform>(
    platform: &mut P,
    app: &mut App,
    idle_timeout: Option<Duration>,
    deep_sleep_timeout: Option<Duration>,
    (mut fake, mut volume): Fakes,
    mut should_continue: impl FnMut() -> bool,
) where
    <P::Display as DisplaySurface>::Error: std::fmt::Debug,
{
    let mut runner = Runner::new(platform.clock().now(), idle_timeout, deep_sleep_timeout);
    while should_continue() {
        let frame_start = platform.clock().now();
        if let Some(fake) = &mut fake {
            fake.step(app, frame_start);
        }
        volume.step(app);
        runner.step(platform, app, frame_start);
        let elapsed = platform.clock().now().saturating_duration_since(frame_start);
        if let Some(remaining) = FRAME_BUDGET.checked_sub(elapsed) {
            platform.clock().sleep(remaining);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_headless(
    platform: &mut HostPlatform<SharedHeadlessSurface, HttpInput>,
    app: &mut App,
    shutdown_signal: &Arc<std::sync::atomic::AtomicBool>,
    surface_handle: &Arc<Mutex<HeadlessSurface>>,
    args: &Args,
    idle_timeout: Option<Duration>,
    deep_sleep_timeout: Option<Duration>,
    fakes: Fakes,
) {
    if let Some(path) = &args.dump_png {
        // Bounded run for automated/agent verification: N frames, then dump
        // and exit.
        let mut frame = 0u32;
        run_with_fake(platform, app, idle_timeout, deep_sleep_timeout, fakes, || {
            frame += 1;
            frame <= args.frames
        });
        surface_handle.lock().unwrap().save_png(path).expect("failed to save headless PNG");
        println!("Wrote headless screenshot to {path} ({}x{}, {} frame(s))", args.width, args.height, args.frames);
    } else {
        println!("Headless mode running. Drive it over HTTP: POST /api/input (NavIntent JSON), GET /api/screenshot (PNG).");
        run_with_fake(platform, app, idle_timeout, deep_sleep_timeout, fakes, || !shutdown_signal.load(Ordering::Relaxed));
    }
}

fn run_windowed(
    app: &mut App,
    (width, height): (u32, u32),
    storage: FileStorage,
    shutdown_signal: &Arc<std::sync::atomic::AtomicBool>,
    power: RecordingPowerControl,
    idle_timeout: Option<Duration>,
    deep_sleep_timeout: Option<Duration>,
    fakes: Fakes,
) {
    println!("Controls: Arrow Up/Down (Prev/Next), Enter (Activate), Backspace/Esc (Back), [ ] (Knob)");
    println!("Window size: {}x{} ({WINDOW_SCALE}x scale)", width * WINDOW_SCALE, height * WINDOW_SCALE);

    let window = open_window(width, height);

    let display = MinifbSurface::new(Rc::clone(&window), width, height, WINDOW_SCALE);
    let input = WindowedInput::new(Rc::clone(&window));
    let mut platform = HostPlatform::new(display, input, storage, power);

    println!("Emulator started!");

    let window_for_should_continue = Rc::clone(&window);
    run_with_fake(&mut platform, app, idle_timeout, deep_sleep_timeout, fakes, || {
        window_for_should_continue.borrow().is_open() && !shutdown_signal.load(Ordering::Relaxed)
    });
}
