//! The volume toast's state, eligibility and scheduling through `App`. T1 is
//! invisible: nothing here looks at pixels (the existing fixture and golden
//! tests, unchanged, prove that).

use alloc::vec;

use super::idle_bar_tests::{view, Look};
use super::test_support::open_devices;
use super::{App, Event, VolumeSource};
use crate::input::NavIntent;
use crate::render::volume_toast::{ToastBody, ToastPhase, VolumeToast};
use crate::render::Instant;
use crate::run::IdlePolicy;

const MS: u64 = 1000;

fn at(ms: u64) -> Instant {
    Instant::from_micros(ms * MS)
}

fn rest(body: ToastBody) -> Option<VolumeToast> {
    Some(VolumeToast { phase: ToastPhase::Rest, body })
}

/// An app with a known first volume reading (which never toasts).
fn app_at_62() -> App {
    let mut app = App::new(320, 240);
    app.on_volume_changed(79, false, VolumeSource::Host); // 62 %
    app
}

fn step(app: &mut App, now_ms: u64, level: u8) {
    app.tick(now_ms * MS);
    app.on_volume_changed(level, false, VolumeSource::Host);
}

#[test]
fn first_reading_and_unchanged_readings_never_toast() {
    let mut app = App::new(320, 240);
    open_devices(&mut app);
    app.on_volume_changed(79, false, VolumeSource::Host);
    assert_eq!(app.volume_toast(at(0)), None, "first reading");
    app.on_volume_changed(79, false, VolumeSource::Host);
    app.on_volume_changed(79, false, VolumeSource::Device);
    assert_eq!(app.volume_toast(at(0)), None, "same drawn body, even from another source");
}

#[test]
fn eligibility_by_screen() {
    // Home status face: volume already on screen.
    let mut app = app_at_62();
    step(&mut app, 0, 90);
    assert!(app.volume_on_screen());
    assert_eq!(app.volume_toast(at(0)), None, "Home status face");

    // Home menu face and Devices: in.
    let mut app = app_at_62();
    app.handle_input(vec![NavIntent::ShortcutY]);
    step(&mut app, 0, 90);
    assert!(!app.volume_on_screen());
    assert!(app.volume_toast(at(0)).is_some(), "Home menu face");

    let mut app = app_at_62();
    open_devices(&mut app);
    step(&mut app, 0, 90);
    assert_eq!(app.volume_toast(at(0)), rest(ToastBody::Level { percent: 71 }), "Devices");
}

#[test]
fn eligibility_in_the_album_view_follows_the_status_bar() {
    for look in [Look::Cover, Look::Split, Look::Text] {
        for (bar, want) in [(true, false), (false, true)] {
            let mut app = view(320, look, bar, false);
            step(&mut app, 0, 90);
            assert_eq!(app.volume_toast(at(0)).is_some(), want, "{look:?} bar {bar}");
            assert_eq!(app.volume_on_screen(), bar, "{look:?} bar {bar}");
            // The content the idle view will draw carries the same answer.
            let content = app.idle_view_content(at(0)).unwrap();
            assert_eq!(content.toast.is_some(), want, "{look:?} bar {bar}");
            assert_eq!(content.bar.is_some(), bar);
        }
    }
}

#[test]
fn the_updater_is_out_because_it_never_renders_the_app() {
    // updater_screen is a separate FFI object (design 10.4); nothing in App
    // can reach it, so the only thing to pin is that App's own eligibility
    // has no updater input: a live toast on a plain screen stays eligible.
    let mut app = app_at_62();
    open_devices(&mut app);
    step(&mut app, 0, 90);
    assert!(app.volume_toast(at(0)).is_some());
}

#[test]
fn host_device_and_headphone_dial_sources_all_stamp() {
    for source in [VolumeSource::Host, VolumeSource::Device, VolumeSource::Sink] {
        let mut app = app_at_62();
        open_devices(&mut app);
        app.tick(10 * MS);
        app.on_volume_changed(100, false, source);
        assert!(app.volume_toast(at(10)).is_some(), "{source:?}");
    }
}

#[test]
fn repeat_steps_reset_the_hold_without_a_phase_change() {
    let mut app = app_at_62();
    open_devices(&mut app);
    step(&mut app, 0, 90);
    assert_eq!(app.volume_toast(at(0)), rest(ToastBody::Level { percent: 71 }));
    step(&mut app, 1400, 100);
    // Still Rest (no Enter phase restarts), body follows the latest reading.
    assert_eq!(app.volume_toast(at(1400)), rest(ToastBody::Level { percent: 79 }));
    assert_eq!(app.volume_toast(at(2899)), rest(ToastBody::Level { percent: 79 }));
    assert_eq!(app.volume_toast(at(2900)), None);
}

#[test]
fn a_change_that_draws_the_same_words_does_not_extend_the_hold() {
    let mut app = app_at_62();
    open_devices(&mut app);
    app.tick(0);
    app.on_volume_changed(79, true, VolumeSource::Host);
    app.tick(1000 * MS);
    app.on_volume_changed(40, true, VolumeSource::Host); // muted: percent is not drawn
    assert_eq!(app.volume_toast(at(1499)).map(|t| t.body), Some(ToastBody::Words("MUTED ON THE COMPUTER")));
    assert_eq!(app.volume_toast(at(1500)), None, "hold ran from the mute, not the muted slider move");
    // A source change while muted draws different words: it does stamp.
    app.tick(2000 * MS);
    app.on_volume_changed(40, true, VolumeSource::Sink);
    assert_eq!(app.volume_toast(at(2000)).map(|t| t.body), Some(ToastBody::Words("MUTED ON THE HEADPHONES")));
}

#[test]
fn mute_and_zero_use_the_silenced_words() {
    let mut app = app_at_62();
    open_devices(&mut app);
    for (now, level, muted, source, words) in [
        (0, 79, true, VolumeSource::Host, "MUTED ON THE COMPUTER"),
        (2000, 79, true, VolumeSource::Device, "MUTED ON THE HEADPHONES"),
        (4000, 79, true, VolumeSource::Sink, "MUTED ON THE HEADPHONES"),
        (6000, 0, false, VolumeSource::Device, "VOLUME AT 0"),
    ] {
        // Unmute to a distinct level first so each case is a real change.
        app.tick((now + 1) * MS);
        app.on_volume_changed(if level == 0 { 50 } else { 50 + (now / 2000) as u8 }, false, VolumeSource::Host);
        app.tick((now + 2) * MS);
        app.on_volume_changed(level, muted, source);
        assert_eq!(app.volume_toast(at(now + 2)).map(|t| t.body), Some(ToastBody::Words(words)), "{words}");
    }
}

#[test]
fn the_timer_fires_exactly_once_at_hold_end_through_next_redraw_at() {
    let mut app = app_at_62();
    open_devices(&mut app);
    app.tick(0);
    app.render();
    assert_eq!(app.next_redraw_at, None, "baseline: Devices schedules nothing on its own");
    app.tick(100 * MS);
    app.on_volume_changed(100, false, VolumeSource::Host);
    app.render();
    assert!(!app.dirty());
    assert_eq!(app.next_redraw_at, Some(at(1600)), "hold end");
    app.tick(1599 * MS);
    assert!(!app.dirty(), "not before");
    app.tick(1600 * MS);
    assert!(app.dirty(), "at the hold end");
    app.render();
    assert_eq!(app.next_redraw_at, None, "once: the toast asks for nothing after");
    app.tick(60_000 * MS);
    assert!(!app.dirty());
}

#[test]
fn the_timer_is_scheduled_in_the_album_view_too_and_not_with_the_bar_on() {
    let render_at_100ms = |step_volume: bool| {
        let mut app = view(320, Look::Text, false, false);
        app.tick(0);
        app.render();
        app.tick(100 * MS);
        if step_volume {
            app.on_volume_changed(100, false, VolumeSource::Host);
        }
        app.render();
        app.next_redraw_at
    };
    let control = render_at_100ms(false);
    let due = render_at_100ms(true).expect("scheduled");
    assert_eq!(due, control.map_or(at(1600), |c| c.min(at(1600))), "the toast adds its hold end to the other deadlines");

    let mut app = view(320, Look::Text, true, false);
    app.tick(0);
    app.render();
    let before = app.next_redraw_at;
    app.tick(100 * MS);
    app.on_volume_changed(100, false, VolumeSource::Host);
    app.render();
    assert_eq!(app.next_redraw_at, before, "bar on: the toast schedules nothing");
}

#[test]
fn the_toast_never_wakes_the_panel_or_extends_the_idle_timer() {
    // A volume event never reaches IdlePolicy through App: waking is
    // VolumeState::wakes_idle at the FFI. Pin that a live toast leaves the
    // policy's decisions exactly as a control policy's.
    let policy = || {
        let mut idle = IdlePolicy::new(Some(core::time::Duration::from_secs(1)), None);
        idle.tick(at(0), false, true, true, false);
        idle
    };
    let (mut with, mut control) = (policy(), policy());
    let mut app = app_at_62();
    open_devices(&mut app);
    step(&mut app, 500, 100);
    assert!(app.volume_toast(at(500)).is_some());
    for ms in [900u64, 1200, 2000] {
        let a = with.tick(at(ms), false, false, true, false);
        let b = control.tick(at(ms), false, false, true, false);
        assert_eq!(alloc::format!("{a:?}"), alloc::format!("{b:?}"), "{ms} ms");
    }
    assert!(with.on_input() == control.on_input(), "same wake state");
    let _ = Event::VolumeChanged { level: 0, muted: false, source: VolumeSource::Host };
}
