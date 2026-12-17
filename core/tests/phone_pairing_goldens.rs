//! The phone-asks-to-pair screens of a screen board (bead `pico-link-l838.22.5`, UX
//! `.planning/design/2026-12-17-phone-pairing-ux.md`): the Allow/Ignore modal, the
//! "Phone allowed" flash, the Settings "Phone control" row and its info page, on the
//! 240x240 and the custom board's 320x240 layouts, plus the behaviour around them.
//! Goldens are committed at 3x under `field-screenshots/phone-pairing/`;
//! `UPDATE_GOLDENS=1` rewrites them.

use std::path::Path;

use pico_link_core::input::NavIntent;
use pico_link_core::run::IdlePolicy;
use pico_link_core::platform::Instant;
use pico_link_core::{App, Command, Event};

const ZOOM: u32 = 3;
const PANELS: [(&str, u32); 2] = [("240x240", 240), ("320x240", 320)];
const T0: u64 = 1_000_000;

fn expand(v: u16) -> [u8; 3] {
    let (r, g, b) = ((v >> 11) as u8, ((v >> 5) & 0x3F) as u8, (v & 0x1F) as u8);
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

fn shot(app: &mut App, w: u32) -> image::RgbImage {
    let rgb: Vec<u8> = app.render().as_raw_u16().iter().flat_map(|&v| expand(v)).collect();
    let image = image::RgbImage::from_raw(w, 240, rgb).expect("panel-sized buffer");
    image::imageops::resize(&image, w * ZOOM, 240 * ZOOM, image::imageops::FilterType::Nearest)
}

fn phones(app: &mut App, gen: u8) {
    app.handle_event(Event::PhonesChanged { window_open: false, confirm_gen: gen, phones: Vec::new() });
}

/// Phone control reported (BLE built), then request 1 arrives at `T0`, drawn once.
fn asked(w: u32) -> App {
    let mut app = App::new(w, 240);
    app.tick(T0);
    phones(&mut app, 1);
    app.render();
    app
}

fn at(app: &mut App, micros_after: u64) {
    app.tick(T0 + micros_after);
    app.render();
}

fn open_settings(app: &mut App) {
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
}

fn commands(app: &mut App) -> Vec<Command> {
    std::iter::from_fn(|| app.poll_command()).collect()
}

fn scenes(w: u32) -> Vec<(&'static str, image::RgbImage)> {
    let mut out = Vec::new();

    let mut app = asked(w);
    at(&mut app, 200_000);
    out.push(("ask_unarmed", shot(&mut app, w)));
    at(&mut app, 5_000_000);
    out.push(("ask_armed_25s", shot(&mut app, w)));
    at(&mut app, 29_200_000);
    out.push(("ask_last_second", shot(&mut app, w)));
    app.handle_input(vec![NavIntent::Select]);
    out.push(("phone_allowed", shot(&mut app, w)));

    // Four phones already allowed: the ask and the flash say the longest-ago phone goes.
    let mut app = App::new(w, 240);
    app.tick(T0);
    let four = (0..4u8).map(|slot| pico_link_core::app::PhoneEntry { slot, flags: 0, id_tail: [slot, slot] }).collect::<Vec<_>>();
    app.handle_event(Event::PhonesChanged { window_open: false, confirm_gen: 0, phones: four.clone() });
    app.handle_event(Event::PhonesChanged { window_open: false, confirm_gen: 1, phones: four });
    app.render();
    at(&mut app, 200_000);
    out.push(("ask_replaces", shot(&mut app, w)));
    at(&mut app, 5_000_000);
    app.handle_input(vec![NavIntent::Select]);
    out.push(("phone_allowed_replaced", shot(&mut app, w)));

    // Over Settings: the modal is above any screen.
    let mut app = App::new(w, 240);
    app.tick(T0);
    phones(&mut app, 0);
    open_settings(&mut app);
    phones(&mut app, 3);
    at(&mut app, 2_000_000);
    out.push(("ask_over_settings", shot(&mut app, w)));

    // The Settings row, On and Off, with and without the USB rows above it.
    let mut app = App::new(w, 240);
    phones(&mut app, 0);
    open_settings(&mut app);
    app.handle_input(vec![NavIntent::Down; 6]);
    out.push(("settings_row_on", shot(&mut app, w)));
    app.handle_input(vec![NavIntent::Select]);
    out.push(("settings_row_off", shot(&mut app, w)));
    app.handle_input(vec![NavIntent::ShortcutY]);
    out.push(("info_page", shot(&mut app, w)));
    let mut app = App::new(w, 240);
    app.handle_event(Event::UsbClassStatus { active: 2, committed: 2, trial: 0, last_result: 0, modes_supported: 6, last_trial: 0, hires: 0 });
    phones(&mut app, 0);
    open_settings(&mut app);
    app.handle_input(vec![NavIntent::Down; 8]);
    out.push(("settings_row_under_usb", shot(&mut app, w)));
    out
}

#[test]
fn phone_pairing_screens_match_the_committed_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("field-screenshots").join("phone-pairing");
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    let mut bad = Vec::new();
    for (dir, w) in PANELS {
        let shots = scenes(w);
        for (i, (a, ia)) in shots.iter().enumerate() {
            for (b, ib) in &shots[i + 1..] {
                assert!(ia.as_raw() != ib.as_raw(), "{dir}: {a} and {b} are the same frame");
            }
        }
        for (name, image) in shots {
            let path = root.join(dir).join(format!("{name}.png"));
            if update {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                image.save(&path).unwrap();
            }
            let fresh = std::env::temp_dir().join(format!("phone-pairing-golden-{}-{dir}-{name}.png", std::process::id()));
            image.save(&fresh).unwrap();
            if std::fs::read(&path).ok() != std::fs::read(&fresh).ok() {
                bad.push(format!("{dir}/{name}"));
            }
            let _ = std::fs::remove_file(&fresh);
        }
    }
    assert!(bad.is_empty(), "phone-pairing goldens differ: {bad:?}; UPDATE_GOLDENS=1 rewrites them");
}

#[test]
fn a_pending_request_pushes_the_modal_from_over_any_screen() {
    let mut app = App::new(240, 240);
    phones(&mut app, 0);
    open_settings(&mut app);
    assert_eq!(app.navigator_depth(), 2);
    phones(&mut app, 4);
    assert_eq!(app.navigator_depth(), 3);
    assert_eq!(app.current_screen_title(), "Phone control");
}

#[test]
fn allow_is_dead_for_the_first_second_then_arms() {
    let mut app = asked(240);
    at(&mut app, 999_000);
    app.handle_input(vec![NavIntent::Select]);
    assert!(commands(&mut app).is_empty(), "not armed at 0.999 s");
    assert_eq!(app.navigator_depth(), 2);
    at(&mut app, 1_000_000);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(commands(&mut app), vec![Command::PhoneConfirm { gen: 1, accept: true }]);
}

#[test]
fn allow_flashes_for_one_and_a_half_seconds_then_returns() {
    let mut app = asked(240);
    at(&mut app, 2_000_000);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.navigator_depth(), 2, "the flash replaces the modal");
    at(&mut app, 3_400_000);
    assert_eq!(app.navigator_depth(), 2, "still up at 1.4 s");
    at(&mut app, 3_500_000);
    assert_eq!(app.navigator_depth(), 1, "gone at 1.5 s");
    // C then reports the request resolved: nothing else appears.
    phones(&mut app, 0);
    assert_eq!(app.navigator_depth(), 1);
}

#[test]
fn ignore_declines_at_once_even_before_the_card_arms() {
    let mut app = asked(240);
    at(&mut app, 100_000);
    app.handle_input(vec![NavIntent::Back]);
    assert_eq!(commands(&mut app), vec![Command::PhoneConfirm { gen: 1, accept: false }]);
    assert_eq!(app.navigator_depth(), 1, "nothing is left behind");
}

#[test]
fn nothing_but_a_and_b_answers() {
    let mut app = asked(240);
    at(&mut app, 2_000_000);
    app.handle_input(vec![NavIntent::Up, NavIntent::Down, NavIntent::Left, NavIntent::Right, NavIntent::ShortcutX, NavIntent::ShortcutY, NavIntent::KnobCw]);
    assert!(commands(&mut app).is_empty());
    assert_eq!(app.navigator_depth(), 2);
}

#[test]
fn a_request_that_ends_closes_the_modal_silently_from_any_depth() {
    let mut app = App::new(240, 240);
    phones(&mut app, 0);
    open_settings(&mut app);
    phones(&mut app, 2);
    phones(&mut app, 0);
    assert_eq!(app.navigator_depth(), 2, "back on Settings, no message");
    assert!(commands(&mut app).is_empty());
}

#[test]
fn a_new_request_replaces_the_modal_and_restarts_the_arm_and_countdown() {
    let mut app = asked(240);
    at(&mut app, 5_000_000);
    phones(&mut app, 2);
    assert_eq!(app.navigator_depth(), 2, "replaced, not stacked");
    at(&mut app, 5_100_000);
    app.handle_input(vec![NavIntent::Select]);
    assert!(commands(&mut app).is_empty(), "the new card is not armed");
    at(&mut app, 6_200_000);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(commands(&mut app), vec![Command::PhoneConfirm { gen: 2, accept: true }]);
}

#[test]
fn the_modal_wakes_a_sleeping_panel_and_holds_off_the_screensaver() {
    let mut app = App::new(240, 240);
    phones(&mut app, 0);
    let mut policy = IdlePolicy::new(Some(std::time::Duration::from_secs(60)), None);
    let t0 = Instant::from_micros(0);
    policy.tick(t0, false, app.is_at_home_root(), true, false);
    let asleep = policy.tick(t0 + std::time::Duration::from_secs(61), false, app.is_at_home_root(), true, false);
    assert!(asleep.power_transition.is_some(), "the saver started at Home");
    phones(&mut app, 1);
    let woke = policy.tick(t0 + std::time::Duration::from_secs(62), false, app.is_at_home_root(), true, false);
    assert!(woke.power_transition.is_some(), "the modal wakes the panel");
    let later = policy.tick(t0 + std::time::Duration::from_secs(300), false, app.is_at_home_root(), true, false);
    assert_eq!(later.power_transition, None, "no screensaver over the modal");
}

#[test]
fn the_settings_row_is_hidden_without_ble_and_toggles_in_place() {
    let mut app = App::new(240, 240);
    open_settings(&mut app);
    let none = shot(&mut app, 240);
    app.handle_input(vec![NavIntent::Back]);
    phones(&mut app, 0);
    open_settings(&mut app);
    assert_ne!(shot(&mut app, 240).as_raw(), none.as_raw(), "the row appears with the snapshot");
    app.handle_input(vec![NavIntent::Down; 6]);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(commands(&mut app), vec![Command::SetPhoneControl { on: false }]);
    assert_eq!(app.navigator_depth(), 2, "no confirm, no navigation");
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(commands(&mut app), vec![Command::SetPhoneControl { on: true }]);
}
