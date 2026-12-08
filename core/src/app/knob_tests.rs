use alloc::vec;

use super::{App, Event, VolumeSource, VolumeState};
use crate::input::NavIntent;
use crate::run::IdlePolicy;

#[test]
fn knob_on_home_status_face_steps_volume_and_coalesces() {
    let mut app = App::new(320, 240);
    app.handle_input(vec![NavIntent::KnobCw, NavIntent::KnobCw, NavIntent::KnobCw]);
    app.handle_input(vec![NavIntent::KnobCcw]);
    assert_eq!(app.take_volume_step(), Some(2));
    assert_eq!(app.take_volume_step(), None);
}

#[test]
fn joystick_up_down_never_touch_volume() {
    let mut app = App::new(240, 240);
    app.handle_input(vec![NavIntent::Up, NavIntent::Down, NavIntent::JumpBy(3)]);
    assert_eq!(app.take_volume_step(), None);
    assert!(app.is_at_home_root());
}

#[test]
fn knob_navigates_like_up_down_away_from_the_status_face() {
    let mut knob = App::new(320, 240);
    let mut dpad = App::new(320, 240);
    knob.handle_input(vec![NavIntent::Select, NavIntent::KnobCw]);
    dpad.handle_input(vec![NavIntent::Select, NavIntent::Down]);
    knob.render();
    dpad.render();
    assert_eq!(knob.framebuffer_raw(), dpad.framebuffer_raw());
    knob.handle_input(vec![NavIntent::KnobCcw]);
    dpad.handle_input(vec![NavIntent::Up]);
    knob.render();
    dpad.render();
    assert_eq!(knob.framebuffer_raw(), dpad.framebuffer_raw());
    assert_eq!(knob.take_volume_step(), None);
}

#[test]
fn wake_batch_keeps_only_the_home_knob() {
    let mut app = App::new(320, 240);
    app.handle_wake_input(&[NavIntent::KnobCw, NavIntent::Select]);
    assert_eq!(app.take_volume_step(), Some(1));
    // Select was swallowed: still on the status face.
    app.handle_input(vec![NavIntent::KnobCw]);
    assert_eq!(app.take_volume_step(), Some(1));
}

#[test]
fn wake_batch_over_the_menu_face_is_swallowed_whole() {
    let mut app = App::new(320, 240);
    app.handle_input(vec![NavIntent::Select]);
    app.handle_wake_input(&[NavIntent::KnobCw]);
    assert_eq!(app.take_volume_step(), None);
}

#[test]
fn first_detent_counts_from_a_sleeping_display() {
    let mut app = App::new(320, 240);
    let mut idle = IdlePolicy::new(Some(core::time::Duration::from_secs(1)), None);
    let at = |s: u64| crate::platform::Instant::from_micros(s * 1_000_000);
    idle.tick(at(0), false, true, true, false);
    idle.tick(at(2), false, true, true, false);
    assert!(idle.on_input(), "asleep");
    app.handle_wake_input(&[NavIntent::KnobCcw]);
    assert_eq!(app.take_volume_step(), Some(-1));
}

#[test]
fn each_step_moves_the_shown_percent_by_exactly_one() {
    for level in 0..=127 {
        let v = VolumeState { level, muted: false, source: VolumeSource::Host };
        for (delta, want) in [(1, (v.percent() + 1).min(100)), (-1, v.percent().saturating_sub(1))] {
            let next = VolumeState { level: v.stepped_level(delta), ..v };
            assert_eq!(next.percent(), want, "level {level} delta {delta}");
        }
    }
}

#[test]
fn device_volume_event_updates_the_model() {
    let mut app = App::new(320, 240);
    app.handle_event(Event::VolumeChanged { level: 65, muted: false, source: VolumeSource::Device });
    assert_eq!(app.model.borrow().volume.map(|v| v.percent()), Some(51));
}
