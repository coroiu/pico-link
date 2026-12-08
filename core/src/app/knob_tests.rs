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
fn joystick_up_is_louder_and_down_quieter_on_the_status_face() {
    let mut app = App::new(240, 240);
    app.handle_input(vec![NavIntent::Up, NavIntent::Up]);
    assert_eq!(app.take_volume_step(), Some(2));
    app.handle_input(vec![NavIntent::Down]);
    assert_eq!(app.take_volume_step(), Some(-1));
    app.handle_input(vec![NavIntent::Left, NavIntent::Right, NavIntent::JumpBy(3)]);
    assert_eq!(app.take_volume_step(), None);
    assert!(app.is_at_home_root());
}

#[test]
fn joystick_up_down_only_navigate_on_the_menu_face_and_never_repeat_there() {
    let mut app = App::new(240, 240);
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down]);
    app.set_vertical_held(false, true);
    assert_eq!(steps(&mut app, 0, 3_000_000), (0, 0));
}

/// Ticks every 10 ms over `from..=to`; returns (repeat count, summed step).
fn steps(app: &mut App, from: u64, to: u64) -> (u32, i16) {
    let mut out = (0, 0);
    for now in (from..=to).step_by(10_000) {
        app.tick(now);
        if let Some(step) = app.take_volume_step() {
            out = (out.0 + 1, out.1 + step);
        }
    }
    out
}

fn press_and_hold_up(app: &mut App) {
    app.handle_input(vec![NavIntent::Up]);
    app.set_vertical_held(true, false);
    assert_eq!(app.take_volume_step(), Some(1));
}

#[test]
fn holding_repeats_after_a_delay_then_speeds_up() {
    let mut app = App::new(240, 240);
    press_and_hold_up(&mut app);
    assert_eq!(steps(&mut app, 0, 390_000), (0, 0), "delay");
    // 400 ms, then every 100 ms: ten repeats by 1.3 s.
    assert_eq!(steps(&mut app, 400_000, 1_300_000), (10, 10));
    // Then every 50 ms.
    assert_eq!(steps(&mut app, 1_310_000, 2_300_000), (20, 20));
    app.set_vertical_held(false, false);
    assert_eq!(steps(&mut app, 2_310_000, 3_000_000), (0, 0));
    app.set_vertical_held(true, false);
    assert_eq!(steps(&mut app, 3_010_000, 4_000_000), (0, 0), "release ends it until a new press");
}

#[test]
fn a_stalled_loop_yields_one_repeat_not_a_burst() {
    let mut app = App::new(240, 240);
    press_and_hold_up(&mut app);
    app.tick(0);
    app.tick(5_000_000);
    assert_eq!(app.take_volume_step(), Some(1));
}

#[test]
fn a_press_never_reported_as_held_never_repeats() {
    let mut app = App::new(240, 240);
    app.handle_input(vec![NavIntent::Up]);
    app.take_volume_step();
    assert_eq!(steps(&mut app, 0, 3_000_000), (0, 0));
}

#[test]
fn any_other_input_ends_the_repeat() {
    let mut app = App::new(240, 240);
    press_and_hold_up(&mut app);
    // To the menu and back while still holding Up.
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Back]);
    assert_eq!(steps(&mut app, 0, 3_000_000), (0, 0));
}

#[test]
fn a_press_that_wakes_the_display_steps_and_can_be_held() {
    let mut app = App::new(240, 240);
    app.handle_wake_input(&[NavIntent::Down]);
    app.set_vertical_held(false, true);
    assert_eq!(app.take_volume_step(), Some(-1));
    assert_eq!(steps(&mut app, 0, 400_000), (1, -1));
}

#[test]
fn knob_navigates_like_up_down_away_from_the_status_face() {
    let mut knob = App::new(320, 240);
    let mut dpad = App::new(320, 240);
    knob.handle_input(vec![NavIntent::ShortcutY, NavIntent::KnobCw]);
    dpad.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down]);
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
    app.handle_input(vec![NavIntent::ShortcutY]);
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
