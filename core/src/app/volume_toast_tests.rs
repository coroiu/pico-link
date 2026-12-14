//! The volume toast's state, eligibility and scheduling through `App`. T1 is
//! invisible: nothing here looks at pixels (the existing fixture and golden
//! tests, unchanged, prove that).

use alloc::vec;

use super::idle_bar_tests::{view, Look};
use super::now_playing::{MSG_STATE, NP_PROTO};
use super::test_support::open_devices;
use super::{App, Event, VolumeSource};
use crate::input::NavIntent;
use crate::render::volume_toast::{ToastBody, ToastPhase, VolumeToast};
use crate::render::Instant;

const MS: u64 = 1000;

fn at(ms: u64) -> Instant {
    Instant::from_micros(ms * MS)
}

fn at_phase(phase: ToastPhase, body: ToastBody) -> Option<VolumeToast> {
    Some(VolumeToast { phase, body })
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
fn a_resent_reading_with_another_source_changes_nothing_but_real_changes_still_toast() {
    let mut app = App::new(320, 240);
    open_devices(&mut app);
    app.on_volume_changed(79, false, VolumeSource::Host);
    app.render();
    assert!(!app.dirty());
    app.tick(10 * MS);
    app.on_volume_changed(79, false, VolumeSource::Sink);
    assert!(!app.dirty(), "no repaint");
    assert_eq!(app.model().volume.map(|v| v.source), Some(VolumeSource::Host), "source kept");
    assert_eq!(app.model().volume_stepped_at, None, "no step stamp");
    assert_eq!(app.volume_toast(at(10)), None, "no toast");
    // Same percent from a different 0..127 level is also a re-send.
    app.on_volume_changed(7, false, VolumeSource::Host);
    app.tick(5000 * MS);
    app.on_volume_changed(8, false, VolumeSource::Sink);
    assert_eq!(app.volume_toast(at(5000)), None);
    app.on_volume_changed(79, false, VolumeSource::Host);
    app.tick(10 * MS);
    // A mute toggle and a percent change still toast.
    app.on_volume_changed(79, true, VolumeSource::Host);
    assert!(app.volume_toast(at(10)).is_some(), "mute toggle");
    let mut app = app_at_62();
    open_devices(&mut app);
    step(&mut app, 0, 90);
    assert!(app.volume_toast(at(0)).is_some(), "percent change");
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
    assert_eq!(app.volume_toast(at(0)), at_phase(ToastPhase::Enter1, ToastBody::Level { percent: 71 }), "Devices");
    assert_eq!(app.volume_toast(at(200)), rest(ToastBody::Level { percent: 71 }), "Devices at rest");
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
    assert_eq!(app.volume_toast(at(200)), rest(ToastBody::Level { percent: 71 }));
    step(&mut app, 1400, 100);
    // Still Rest (no Enter phase restarts), body follows the latest reading.
    assert_eq!(app.volume_toast(at(1400)), rest(ToastBody::Level { percent: 79 }));
    assert_eq!(app.volume_toast(at(2899)), rest(ToastBody::Level { percent: 79 }));
    assert_eq!(app.volume_toast(at(2900)).map(|t| t.phase), Some(ToastPhase::Exit1));
    assert_eq!(app.volume_toast(at(2940)), None);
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
    assert_eq!(app.volume_toast(at(1499)).map(|t| t.phase), Some(ToastPhase::Rest));
    assert_eq!(app.volume_toast(at(1500)).map(|t| t.phase), Some(ToastPhase::Exit1), "hold ran from the mute, not the muted slider move");
    assert_eq!(app.volume_toast(at(1540)), None);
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
    // Every phase boundary asks once: Enter2, Rest, Exit1, gone. The loop is
    // awake for the slide (80 ms) and one exit step (40 ms), then sleeps.
    for (ms, last) in [(140, false), (180, false), (1600, false), (1640, true)] {
        assert_eq!(app.next_redraw_at, Some(at(ms)), "boundary {ms}");
        app.tick((ms - 1) * MS);
        assert!(!app.dirty(), "not before {ms}");
        app.tick(ms * MS);
        assert!(app.dirty(), "at {ms}");
        app.render();
        if last {
            assert_eq!(app.next_redraw_at, None, "once: the toast asks for nothing after");
        }
    }
    app.tick(60_000 * MS);
    assert!(!app.dirty());
}


/// A paused Text view: no progress tick and no meter, so the only deadline the
/// app can have is the toast's.
fn paused_text_view(bar: bool) -> App {
    let mut app = view(320, Look::Text, bar, false);
    let mut state = 1u32.to_le_bytes().to_vec();
    state.push(1); // paused
    state.extend(1000u16.to_le_bytes());
    state.extend(1000u32.to_le_bytes());
    state.extend(200_000u32.to_le_bytes());
    let mut msg = vec![NP_PROTO, MSG_STATE];
    msg.extend_from_slice(&u16::try_from(state.len()).unwrap().to_le_bytes());
    msg.extend(state);
    app.with_now_playing(|np, now| np.put(&msg, now).unwrap());
    app
}

#[test]
fn the_timer_is_scheduled_in_the_album_view_and_not_with_the_bar_on() {
    let mut app = paused_text_view(false);
    app.tick(0);
    app.render();
    assert_eq!(app.next_redraw_at, None, "fixture: no other deadline");
    app.tick(100 * MS);
    app.on_volume_changed(100, false, VolumeSource::Host);
    app.render();
    assert_eq!(app.next_redraw_at, Some(at(140)), "first slide step, exactly");

    let mut app = paused_text_view(true);
    app.tick(0);
    app.render();
    assert_eq!(app.next_redraw_at, None, "fixture: no other deadline");
    app.tick(100 * MS);
    app.on_volume_changed(100, false, VolumeSource::Host);
    app.render();
    assert_eq!(app.next_redraw_at, None, "bar on: the toast schedules nothing");
}

fn damage_rows(app: &mut App) -> u32 {
    app.render().damage.rects().iter().map(|r| r.size.height).sum()
}

#[test]
fn toast_start_and_end_damage_the_strip_on_the_navigator_and_in_the_album() {
    for album in [false, true] {
        let mut app = if album {
            paused_text_view(false)
        } else {
            let mut a = app_at_62();
            open_devices(&mut a);
            a
        };
        app.tick(0);
        app.render();
        assert_eq!(damage_rows(&mut app), 0, "settled, album {album}");
        app.tick(100 * MS);
        app.on_volume_changed(100, false, VolumeSource::Host);
        assert!(app.volume_toast(at(100)).is_some(), "album {album}");
        let want = 24;
        assert_eq!(damage_rows(&mut app), want, "toast start, album {album}");
        for ms in [140, 180, 1600, 1640] {
            app.tick(ms * MS);
            assert!(app.dirty(), "{ms} renders, album {album}");
            assert_eq!(damage_rows(&mut app), want, "{ms}, album {album}");
        }
        assert_eq!(damage_rows(&mut app), 0, "settled again, album {album}");
    }
}

/// Raw levels that draw the same percent (the hero's mapping) change nothing
/// the strip draws, so the album view repaints nothing.
#[test]
fn a_same_percent_step_in_the_album_view_damages_nothing() {
    for look in [Look::Cover, Look::Split, Look::Text] {
        let mut app = view(320, look, false, false);
        app.tick(0);
        app.render();
        app.tick(100 * MS);
        app.on_volume_changed(101, false, VolumeSource::Host);
        assert_eq!(damage_rows(&mut app), 24, "{look:?}: toast start");
        let percent = |level: u8| ToastBody::of(&crate::app::VolumeState { level, muted: false, source: VolumeSource::Host });
        let same = (101..=127u8).find(|&l| percent(l) == percent(101)).expect("two raw levels share a percent");
        app.tick(200 * MS);
        app.render(); // settle the slide first
        app.on_volume_changed(same, false, VolumeSource::Host);
        assert_eq!(damage_rows(&mut app), 0, "{look:?}: a raw step that draws the same thing");
    }
}

#[test]
fn d3_d4b_in_the_bar_off_view_a_knob_step_and_a_mute_both_toast_and_the_knob_is_consumed() {
    for look in [Look::Cover, Look::Split, Look::Text] {
        let mut app = view(240, look, false, false);
        app.tick(10 * MS);
        assert!(app.view_volume_input(&[NavIntent::KnobCw]), "{look:?}");
        app.on_volume_changed(80, false, VolumeSource::Device); // 63 %: the platform's echo
        assert!(matches!(app.volume_toast(at(10)).map(|t| t.body), Some(ToastBody::Level { .. })), "{look:?}");
        app.tick(5_000 * MS);
        app.on_volume_changed(80, true, VolumeSource::Sink);
        assert_eq!(app.volume_toast(at(5_000)).map(|t| t.body), Some(ToastBody::Words("MUTED ON THE HEADPHONES")), "{look:?}");
    }
}
