//! `--panel` plumbing: a headless capture at each supported panel size has
//! exactly that size, and 240x240 is the unchanged default.

use std::time::Duration;

use emulator::platform::{FileStorage, HostPlatform, HttpInput, RecordingPowerControl, SharedHeadlessSurface};
use pico_link_core::{run, App};

fn capture(width: u32, height: u32) -> image::RgbImage {
    let surface = SharedHeadlessSurface::new();
    let handle = surface.handle();
    let queue = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    let path = std::env::temp_dir().join(format!("pico-link-panel-test-{}.json", uuid::Uuid::new_v4()));
    let kv = FileStorage::new(path).expect("temp kv store");
    let mut platform = HostPlatform::new(surface, HttpInput::new(queue), kv, RecordingPowerControl::new());
    let mut app = App::new(width, height);
    let mut frames = 0;
    run(&mut platform, &mut app, Duration::from_millis(1), None, None, || {
        frames += 1;
        frames <= 2
    });
    let png = handle.lock().unwrap().encode_png().expect("a frame was flushed");
    image::load_from_memory(&png).expect("valid png").to_rgb8()
}

#[test]
fn headless_capture_at_320x240_has_those_dimensions() {
    let img = capture(320, 240);
    assert_eq!((img.width(), img.height()), (320, 240));
}

#[test]
fn headless_capture_at_default_240x240_is_square() {
    let img = capture(240, 240);
    assert_eq!((img.width(), img.height()), (240, 240));
}
