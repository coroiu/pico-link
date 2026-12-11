//! Headless proof of the aurora saver through the real `Runner::step` and
//! the real headless surface (bead `pico-link-sube.8`, design sec 7). A
//! scripted clock crosses the 30 s timeout in zero wall time; every
//! assertion reads the captured PNG or the surface's power level.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use emulator::platform::{FileStorage, HeadlessSurface, HttpInput, RecordingPowerControl, SharedHeadlessSurface};
use pico_link_core::input::NavIntent;
use pico_link_core::platform::{Clock, DisplayPower, Instant, Platform};
use pico_link_core::power::{DisplaySettings, SaverBright, ScreensaverMode, ScreensaverTimeout};
use pico_link_core::run::Runner;
use pico_link_core::{App, Event, LinkState};

#[derive(Clone)]
struct FakeClock(Rc<Cell<u64>>);
impl Clock for FakeClock {
    fn now(&self) -> Instant {
        Instant::from_micros(self.0.get())
    }
    fn sleep(&self, _: Duration) {}
}

struct Plat {
    display: SharedHeadlessSurface,
    input: HttpInput,
    clock: FakeClock,
    storage: FileStorage,
    power: RecordingPowerControl,
}
impl Platform for Plat {
    type Display = SharedHeadlessSurface;
    type Input = HttpInput;
    type Clock = FakeClock;
    type Storage = FileStorage;
    type Power = RecordingPowerControl;
    fn display(&mut self) -> &mut Self::Display {
        &mut self.display
    }
    fn input(&mut self) -> &mut Self::Input {
        &mut self.input
    }
    fn clock(&self) -> &Self::Clock {
        &self.clock
    }
    fn storage(&mut self) -> &mut Self::Storage {
        &mut self.storage
    }
    fn power(&mut self) -> &mut Self::Power {
        &mut self.power
    }
}

struct Rig {
    plat: Plat,
    app: App,
    runner: Runner,
    queue: Arc<Mutex<VecDeque<NavIntent>>>,
    surface: Arc<Mutex<HeadlessSurface>>,
    now: Rc<Cell<u64>>,
}

impl Rig {
    fn new(disconnected: ScreensaverMode, connected: ScreensaverMode) -> Self {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let display = SharedHeadlessSurface::new();
        let surface = display.handle();
        let now = Rc::new(Cell::new(1_000_000));
        let path = std::env::temp_dir().join(format!("pico-link-aurora-e2e-{}.json", uuid::Uuid::new_v4()));
        let plat = Plat {
            display,
            input: HttpInput::new(Arc::clone(&queue)),
            clock: FakeClock(Rc::clone(&now)),
            storage: FileStorage::new(path).unwrap(),
            power: RecordingPowerControl::new(),
        };
        let mut app = App::new(240, 240);
        app.set_display_settings(DisplaySettings { mode: disconnected, connected_mode: connected, timeout: ScreensaverTimeout::Sec30, saver_bright: SaverBright::default(), ..DisplaySettings::default() });
        let runner = Runner::new(plat.clock.now(), Some(Duration::from_secs(30)), None);
        let mut rig = Self { plat, app, runner, queue, surface, now };
        rig.run_for(Duration::from_millis(500));
        rig
    }
    fn run_for(&mut self, d: Duration) {
        let end = self.now.get() + d.as_micros() as u64;
        while self.now.get() < end {
            self.now.set(self.now.get() + 100_000);
            let t = self.plat.clock.now();
            self.runner.step(&mut self.plat, &mut self.app, t);
        }
    }
    fn shot(&self) -> image::RgbImage {
        let png = self.surface.lock().unwrap().encode_png().expect("a frame was flushed");
        image::load_from_memory(&png).unwrap().to_rgb8()
    }
    fn power(&self) -> DisplayPower {
        self.surface.lock().unwrap().power()
    }
    fn press(&mut self) {
        self.queue.lock().unwrap().push_back(NavIntent::Down);
        self.run_for(Duration::from_millis(300));
    }
    fn link(&mut self, up: bool) {
        self.app.handle_event(Event::LinkStateChanged(if up { LinkState::Connected } else { LinkState::Idle }));
        self.run_for(Duration::from_millis(300));
    }
}

fn mean(img: &image::RgbImage) -> f64 {
    img.pixels().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>() as f64 / (img.pixels().count() * 3) as f64
}
fn black(img: &image::RgbImage) -> bool {
    img.pixels().all(|p| p.0 == [0, 0, 0])
}
const T31: Duration = Duration::from_secs(31);

#[test]
fn idle_enters_the_aurora_after_the_timeout_and_it_animates() {
    let mut r = Rig::new(ScreensaverMode::Aurora, ScreensaverMode::Aurora);
    let home = r.shot();
    r.run_for(Duration::from_secs(28));
    assert!(!r.app.saver_active(), "not before the timeout");
    r.run_for(Duration::from_secs(3));
    assert!(r.app.saver_active(), "entered after 31 s idle");
    assert_eq!(r.power(), DisplayPower::Dim, "backlight at the saver level, panel not Off");
    let a = r.shot();
    assert!(!black(&a) && mean(&a) > 3.0, "aurora has real content, mean {}", mean(&a));
    assert_ne!(a, home);
    r.run_for(Duration::from_secs(20));
    let b = r.shot();
    assert_ne!(a, b, "frames differ over time");
}

#[test]
fn wake_restores_home_with_no_aurora_rows_left() {
    let mut r = Rig::new(ScreensaverMode::Aurora, ScreensaverMode::Aurora);
    let home = r.shot();
    r.run_for(T31);
    assert!(r.app.saver_active());
    r.press();
    assert!(!r.app.saver_active());
    assert_eq!(r.power(), DisplayPower::On);
    assert_eq!(r.app.navigator_depth(), 1, "the waking press is swallowed");
    assert_eq!(r.shot(), home, "Home pixel-identical to before the saver: every aurora row repainted");
}

#[test]
fn the_type_follows_the_headphones_state_live() {
    use ScreensaverMode::{Aurora, Dim, Off};
    // (disconnected, connected): what the panel does in each link state, asleep.
    for (disconnected, connected) in [(Aurora, Off), (Off, Aurora), (Aurora, Dim), (Dim, Aurora)] {
        let mut r = Rig::new(disconnected, connected);
        r.run_for(T31);
        let check = |r: &Rig, ty: ScreensaverMode, ctx: &str| {
            assert_eq!(r.app.saver_active(), ty == Aurora, "{disconnected:?}/{connected:?} {ctx}");
            let want = match ty {
                Off => DisplayPower::Off,
                _ => DisplayPower::Dim,
            };
            assert_eq!(r.power(), want, "{disconnected:?}/{connected:?} {ctx}");
        };
        check(&r, disconnected, "disconnected");
        r.link(true);
        check(&r, connected, "after connect");
        r.link(false);
        check(&r, disconnected, "after disconnect");
    }
}

#[test]
fn black_and_dim_are_unchanged() {
    let mut r = Rig::new(ScreensaverMode::Off, ScreensaverMode::Off);
    r.run_for(T31);
    assert!(!r.app.saver_active());
    assert_eq!(r.power(), DisplayPower::Off);
    assert!(black(&r.shot()));
    r.press();
    assert_eq!(r.power(), DisplayPower::On);

    let mut r = Rig::new(ScreensaverMode::Dim, ScreensaverMode::Dim);
    let home = r.shot();
    r.run_for(T31);
    assert!(!r.app.saver_active());
    assert_eq!(r.power(), DisplayPower::Dim);
    let (a, b) = (mean(&home), mean(&r.shot()));
    assert!(b > 1.0 && b < a, "Dim shows a dimmed (not blank, not full) Home (mean {a:.2} -> {b:.2})");
    r.press();
    assert_eq!(r.power(), DisplayPower::On);
}
