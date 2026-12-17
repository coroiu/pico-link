//! The on-device USB audio entry (bead `pico-link-53wk.5`).

use alloc::vec;
use embedded_graphics::prelude::Size;

use crate::input::NavIntent;
use crate::render::text::{face, Role};
use crate::render::Verb;

use super::{App, Command, Event};

fn status(active: u8, committed: u8, trial: u8, last_result: u8) -> Event {
    status_modes(active, committed, trial, last_result, 6)
}

fn status_modes(active: u8, committed: u8, trial: u8, last_result: u8, modes_supported: u8) -> Event {
    Event::UsbClassStatus { active, committed, trial, last_result, modes_supported, last_trial: 0, hires: 0 }
}

fn open_usb_picker(app: &mut App) {
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    app.handle_input(vec![NavIntent::Down; 6]);
    app.handle_input(vec![NavIntent::Select]);
}

fn arm(app: &mut App) {
    app.render();
    let t = app.now_us();
    app.tick(t + 400_000);
    app.render();
}

#[test]
fn the_row_is_hidden_until_c_reports_a_class() {
    let mut app = App::new(240, 240);
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    app.handle_input(vec![NavIntent::Down; 6]);
    app.handle_input(vec![NavIntent::Select]); // row 6 is Debug without the USB row
    assert_eq!(app.current_screen_title(), "Debug");
}

#[test]
fn picking_the_other_class_confirms_then_queues_one_set_usb_class() {
    let mut app = App::new(240, 240);
    app.handle_event(status(2, 2, 0, 0));
    open_usb_picker(&mut app);
    assert_eq!(app.current_screen_title(), "USB audio");
    // Standard is checked: picking it does nothing.
    let depth = app.navigator_depth();
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.navigator_depth(), depth);
    // Compatible: a confirm, and nothing queued until A is pressed armed.
    app.handle_input(vec![NavIntent::Down, NavIntent::Select]);
    assert_eq!(app.navigator_depth(), depth + 1);
    assert!(app.poll_command().is_none());
    app.handle_input(vec![NavIntent::Select]); // not armed yet
    assert!(app.poll_command().is_none());
    arm(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    assert!(matches!(app.poll_command(), Some(Command::SetUsbClass { class: 1 })));
    assert!(app.poll_command().is_none());
    assert_eq!(app.navigator_depth(), depth + 2, "the Restarting message is up");
}

#[test]
fn keeping_the_confirm_queues_nothing() {
    let mut app = App::new(240, 240);
    app.handle_event(status(2, 2, 0, 0));
    open_usb_picker(&mut app);
    app.handle_input(vec![NavIntent::Down, NavIntent::Select]);
    arm(&mut app);
    app.handle_input(vec![NavIntent::Back]);
    assert!(app.poll_command().is_none());
}

#[test]
fn during_a_trial_picking_the_committed_class_also_confirms() {
    let mut app = App::new(240, 240);
    app.handle_event(status(1, 2, 1, 0)); // trial of Compatible is running
    open_usb_picker(&mut app);
    let depth = app.navigator_depth();
    app.handle_input(vec![NavIntent::Select]); // Standard is first and unchecked
    assert_eq!(app.navigator_depth(), depth + 1);
    arm(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    assert!(matches!(app.poll_command(), Some(Command::SetUsbClass { class: 2 })));
}

#[test]
fn a_reverted_result_pushes_the_notice_once_and_dismissing_acks_once() {
    let mut app = App::new(240, 240);
    let depth = app.navigator_depth();
    app.handle_event(status(2, 2, 0, 2));
    assert_eq!(app.navigator_depth(), depth + 1);
    assert_eq!(app.current_screen_title(), "USB audio");
    // A repeated report does not push a second notice.
    app.handle_event(status(2, 2, 0, 2));
    assert_eq!(app.navigator_depth(), depth + 1);
    assert!(app.poll_command().is_none(), "nothing is acked while it is on screen");
    app.handle_input(vec![NavIntent::Select]); // A dismisses
    assert_eq!(app.navigator_depth(), depth);
    assert!(matches!(app.poll_command(), Some(Command::AckUsbClassResult)));
    assert!(app.poll_command().is_none());
}

#[test]
fn b_dismisses_the_notice_and_acks_too() {
    let mut app = App::new(240, 240);
    let depth = app.navigator_depth();
    app.handle_event(status(1, 1, 0, 2));
    app.handle_input(vec![NavIntent::Back]);
    assert_eq!(app.navigator_depth(), depth);
    assert!(matches!(app.poll_command(), Some(Command::AckUsbClassResult)));
}

#[test]
fn a_committed_result_or_none_shows_no_notice() {
    let mut app = App::new(240, 240);
    let depth = app.navigator_depth();
    app.handle_event(status(1, 1, 0, 1));
    app.handle_event(status(2, 2, 0, 0));
    assert_eq!(app.navigator_depth(), depth);
}

#[test]
fn the_confirm_copy_wraps_to_three_lines_at_240_and_the_headline_to_two() {
    let chrome = crate::render::compute_chrome(Size::new(240, 240));
    let fits = crate::render::confirm::text_width(chrome.content.size.width);
    for class in [1, 2] {
        let body = crate::app::screens::usb_audio::confirm_body(class);
        let lines = face(Role::Small).wrap(&body, fits, 3);
        assert_eq!(lines.join(" "), body, "nothing may be cut off");
        assert!(lines.len() <= 3, "{body}");
    }
    for headline in ["Switch to Compatible?", "Switch to Standard?"] {
        let lines = face(Role::Heading).wrap(headline, fits, 2);
        assert_eq!(lines.join(" "), headline);
    }
    assert_eq!(face(Role::Heading).wrap("Switch to Compatible?", fits, 2).len(), 2);
}

#[test]
fn the_revert_notice_fits_in_both_orders_at_240() {
    let fits = 195; // the message's real text width at 240, read off the golden
    for (headline, body) in [
        ("Switch didn't work", "Compatible didn't work after two tries. Pico Link is on Standard again."),
        ("Switch didn't work", "Standard didn't work after two tries. Pico Link is on Compatible again."),
    ] {
        assert_eq!(face(Role::Heading).wrap(headline, fits, 2).len(), 1, "{headline}");
        let lines = face(Role::Small).wrap(body, fits, 3);
        assert_eq!(lines.join(" "), body);
        assert!(lines.len() <= 3, "{body}: {}", lines.len());
    }
}

#[test]
fn the_restart_rail_word_fits_its_slot_like_the_other_confirm_verbs() {
    let rail = face(Role::Rail);
    assert_eq!(Verb::Restart.as_str(), "restart");
    assert!(rail.width("restart") <= crate::render::chrome::RAIL_WIDTH, "{}", rail.width("restart"));
    assert!(Verb::Restart.as_str() != Verb::Delete.as_str() && Verb::Restart.as_str() != Verb::Forget.as_str());
}

#[test]
fn a_notice_dropped_by_a_truncated_stack_does_not_ack_and_returns_next_time() {
    let mut app = App::new(240, 240);
    let depth = app.navigator_depth();
    app.handle_event(status(2, 2, 0, 2));
    assert_eq!(app.navigator_depth(), depth + 1);
    app.pop_to_root_for_test();
    assert_eq!(app.navigator_depth(), depth);
    assert!(app.poll_command().is_none(), "dropping the notice must not ack");
    // C still reports the result (it was never acked): the notice comes back.
    app.handle_event(status(2, 2, 0, 2));
    assert_eq!(app.navigator_depth(), depth + 1);
    // Now dismissed with A: one ack, and a repeated report does not re-push it.
    app.handle_input(vec![NavIntent::Select]);
    assert!(matches!(app.poll_command(), Some(Command::AckUsbClassResult)));
    assert!(app.poll_command().is_none());
    app.handle_event(status(2, 2, 0, 2));
    assert_eq!(app.navigator_depth(), depth, "acked once per reported result");
    // C clears the result; a later revert is a new one and shows again.
    app.handle_event(status(2, 2, 0, 0));
    app.handle_event(status(1, 1, 0, 2));
    assert_eq!(app.navigator_depth(), depth + 1);
}

#[test]
fn the_row_and_picker_honour_modes_supported() {
    // One mode (or none) supported: no row, so the picker cannot be reached.
    for modes in [0u8, 2, 4] {
        let mut app = App::new(240, 240);
        app.handle_event(status_modes(2, 2, 0, 0, modes));
        app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        app.handle_input(vec![NavIntent::Down; 6]);
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "Debug", "modes {modes:#04b}");
    }
    // Both supported: the row exists.
    let mut app = App::new(240, 240);
    app.handle_event(status_modes(2, 2, 0, 0, 6));
    open_usb_picker(&mut app);
    assert_eq!(app.current_screen_title(), "USB audio");
}

#[test]
fn an_unknown_active_class_is_named_neutrally() {
    use super::UsbClassStatus;
    let s = UsbClassStatus::from_wire(9, 2, 0, 0, 6, 0, 0);
    assert!(s.offered());
    assert_eq!(super::screens::usb_audio::row_value(s).as_deref(), Some("Mode 9"));
    // No notice for a class we cannot name a counterpart of.
    let mut app = App::new(240, 240);
    let depth = app.navigator_depth();
    app.handle_event(status(9, 2, 0, 2));
    assert_eq!(app.navigator_depth(), depth);
}

#[test]
fn the_restart_rail_word_stays_clear_of_the_panels_right_edge() {
    let mut app = App::new(240, 240);
    app.handle_event(status(2, 2, 0, 0));
    open_usb_picker(&mut app);
    app.handle_input(vec![NavIntent::Down, NavIntent::Select]);
    arm(&mut app);
    let fb = app.render();
    let raw = fb.as_raw_u16();
    // A's word sits in rows 50..64 of the rail. Count bright ink per column.
    let bright = |x: usize, y: usize| {
        let v = raw[y * 240 + x];
        let (r, g, b) = (u32::from(v >> 11) << 3, u32::from((v >> 5) & 0x3F) << 2, u32::from(v & 0x1F) << 3);
        r + g + b > 330
    };
    let ink: Vec<usize> = (206..240).filter(|&x| (50..64).any(|y| bright(x, y))).collect();
    assert!(ink.len() >= 20, "the word was not found: {ink:?}");
    assert!(*ink.last().unwrap() <= 237, "'restart' reaches column {} of 239", ink.last().unwrap());
}

// --- Hide USB audio (bead pico-link-dag6.6) ---

fn open_settings_row(app: &mut App, downs: usize) {
    app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    app.handle_input(vec![NavIntent::Down; downs]);
}

#[test]
fn the_hide_row_sits_under_usb_audio_and_only_with_it() {
    let mut app = App::new(240, 240);
    app.handle_event(status(2, 2, 0, 0));
    open_settings_row(&mut app, 7);
    let depth = app.navigator_depth();
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.navigator_depth(), depth + 1, "row 7 is the hide row: Off asks first");
    assert_eq!(app.current_screen_title(), "Hide USB audio");
    // Without a class report neither row exists: row 6 is Debug.
    let mut app = App::new(240, 240);
    open_settings_row(&mut app, 6);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.current_screen_title(), "Debug");
}

#[test]
fn turning_hide_on_confirms_first_and_off_does_not() {
    let mut app = App::new(240, 240);
    app.handle_event(status(2, 2, 0, 0));
    assert!(!app.model().usb_hide, "default Off");
    open_settings_row(&mut app, 7);
    let depth = app.navigator_depth();
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.navigator_depth(), depth + 1);
    assert!(app.take_usb_hide_to_save().is_none());
    app.handle_input(vec![NavIntent::Select]); // not armed yet
    assert!(app.take_usb_hide_to_save().is_none());
    arm(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.take_usb_hide_to_save(), Some(true));
    assert!(app.take_usb_hide_to_save().is_none(), "once per change");
    assert_eq!(app.navigator_depth(), depth, "back on Settings");
    // On: a press turns it Off at once, no confirm.
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.navigator_depth(), depth);
    assert_eq!(app.take_usb_hide_to_save(), Some(false));
    assert!(!app.model().usb_hide);
}

#[test]
fn keeping_the_hide_confirm_changes_nothing() {
    let mut app = App::new(240, 240);
    app.handle_event(status(2, 2, 0, 0));
    open_settings_row(&mut app, 7);
    app.handle_input(vec![NavIntent::Select]);
    app.handle_input(vec![NavIntent::Back]);
    assert!(app.take_usb_hide_to_save().is_none());
    assert!(!app.model().usb_hide);
}

#[test]
fn a_boot_load_seeds_hide_without_saving() {
    let mut app = App::new(240, 240);
    app.handle_event(Event::UsbHideLoaded { on: 1 });
    assert!(app.model().usb_hide);
    assert!(app.take_usb_hide_to_save().is_none());
}

#[test]
fn the_hide_confirm_copy_fits_three_lines_at_both_panels() {
    for (w, h) in [(240u32, 240u32), (320, 240)] {
        let chrome = crate::render::compute_chrome(Size::new(w, h));
        let fits = crate::render::confirm::text_width(chrome.content.size.width);
        let body = crate::app::screens::usb_audio::HIDE_CONFIRM_BODY;
        let lines = face(Role::Small).wrap(body, fits, 3);
        assert_eq!(lines.join(" "), body, "{w}x{h}: nothing may be cut off ({lines:?})");
        assert!(lines.len() <= 3);
        assert_eq!(face(Role::Heading).wrap("Hide USB audio?", fits, 2).len(), 1, "{w}x{h}");
    }
}

#[test]
fn the_turn_on_rail_word_fits_its_slot() {
    assert_eq!(Verb::TurnOn.as_str(), "turn on");
    let width = face(Role::Rail).width("turn on");
    assert!(width <= crate::render::chrome::RAIL_WIDTH, "{width}");
}

/// A status with the 96 kHz setting: `bits` = the GET_INFO `usb_hires` byte.
fn status_toggle(bits: u8) -> Event {
    Event::UsbClassStatus { active: 2, committed: 2, trial: 0, last_result: 0, modes_supported: 6, last_trial: 0, hires: bits }
}

const SUPPORTED: u8 = 1;
const ON: u8 = 2;
const PENDING: u8 = 8;

/// Fit pins for the 96 kHz strings (bead `pico-link-f1rf.16.4`): nothing may be
/// ellipsised, the confirm body stays <= 3 lines, and the On body's line 2 is pinned at
/// 157 of 158 px (a 1 px margin: a font or wrap change must not tip it).
#[test]
fn the_96k_strings_fit_and_the_on_body_keeps_its_one_pixel_margin() {
    use super::screens::help;
    let small = face(Role::Small);
    let heading = face(Role::Heading);
    for (panel, measure, on_lines) in [(240_u32, 158_u32, 3_usize), (320, 238, 2)] {
        let on = small.wrap(help::TOGGLE_CONFIRM_ON_BODY, measure, 8);
        assert_eq!(on.len(), on_lines, "{panel}: {on:?}");
        assert!(small.wrap(help::TOGGLE_CONFIRM_OFF_BODY, measure, 8).len() <= 2);
        let notice = small.wrap(help::TOGGLE_REVERT_BODY, measure, 8);
        assert!(notice.len() <= 3, "{panel}: {notice:?}");
        for text in [help::TOGGLE_CONFIRM_ON_BODY, help::TOGGLE_CONFIRM_OFF_BODY, help::TOGGLE_REVERT_BODY] {
            let lines = small.wrap(text, measure, 8);
            assert_eq!(lines.join(" "), text, "{panel}: nothing may be cut off");
        }
        for headline in [help::TOGGLE_CONFIRM_ON_HEADLINE, help::TOGGLE_CONFIRM_OFF_HEADLINE] {
            assert_eq!(heading.wrap(headline, measure, 2).len(), 1, "{panel}: {headline}");
        }
    }
    let lines = small.wrap(help::TOGGLE_CONFIRM_ON_BODY, 158, 8);
    let widths: Vec<u32> = lines.iter().map(|l| small.width(l)).collect();
    assert_eq!(widths[1], 157, "line 2 of the On body: {lines:?} {widths:?}");
    assert!(widths.iter().all(|w| *w <= 158));
    // The full headline does not fit one line at 240, which is why the short one stands.
    assert!(heading.width("Turn on 96 kHz audio?") > 158);
    // The row: label + longest value fits the 182 px content width.
    let body = face(Role::Body);
    assert!(body.width(help::TOGGLE_LABEL) + body.width("Trying") <= 182);
}

#[test]
fn the_96k_row_is_hidden_until_supported_and_sits_under_the_two_modes() {
    let mut app = App::new(240, 240);
    app.handle_event(status_toggle(0));
    open_usb_picker(&mut app);
    // Without the setting: two rows, Down twice lands on Compatible.
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    arm(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.poll_command(), Some(Command::SetUsbClass { class: 1 }));
    // With it: the third row is the 96 kHz row.
    let mut app = App::new(240, 240);
    app.handle_event(status_toggle(SUPPORTED));
    open_usb_picker(&mut app);
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    arm(&mut app);
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.poll_command(), Some(Command::SetUsbHires { on: true }));
}

#[test]
fn picking_the_96k_row_confirms_and_asks_for_the_opposite_or_cancels_a_pending_change() {
    for (bits, want) in [(SUPPORTED, true), (SUPPORTED | ON, false), (SUPPORTED | PENDING, false), (SUPPORTED | ON | PENDING, true)] {
        let mut app = App::new(240, 240);
        app.handle_event(status_toggle(bits));
        open_usb_picker(&mut app);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        assert_eq!(app.poll_command(), None, "nothing is sent before the confirm: {bits:#x}");
        arm(&mut app);
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), Some(Command::SetUsbHires { on: want }), "{bits:#x}");
    }
    // Cancel (Back) sends nothing.
    let mut app = App::new(240, 240);
    app.handle_event(status_toggle(SUPPORTED));
    open_usb_picker(&mut app);
    app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
    arm(&mut app);
    app.handle_input(vec![NavIntent::Back]);
    assert_eq!(app.poll_command(), None);
}

#[test]
fn the_96k_row_value_reads_on_off_or_trying() {
    use super::screens::usb_audio::toggle_value;
    use super::UsbClassStatus;
    let v = |bits| toggle_value(UsbClassStatus::from_wire(2, 2, 0, 0, 6, 0, bits));
    assert_eq!((v(SUPPORTED), v(SUPPORTED | ON), v(SUPPORTED | PENDING), v(SUPPORTED | ON | PENDING)), ("Off", "On", "Trying", "Trying"));
}

#[test]
fn the_revert_notice_names_96k_when_it_was_the_change_else_the_class() {
    let named = |active, tried, toggle| super::screens::usb_audio::UsbNotice::reverted(active, tried, toggle);
    let body = |n: &super::screens::usb_audio::UsbNotice| n.body_for_test().to_string();
    assert_eq!(body(&named(2, 0, true)), "96 kHz audio didn't work after two tries. It's off again.");
    assert_eq!(body(&named(2, 1, true)), "96 kHz audio didn't work after two tries. It's off again.");
    assert_eq!(body(&named(1, 2, false)), "Standard didn't work after two tries. Pico Link is on Compatible again.");
    assert_eq!(body(&named(1, 0, false)), "Standard didn't work after two tries. Pico Link is on Compatible again.");
    // A legacy class 3 reads as unknown, not as a mode.
    assert_eq!(super::UsbClassStatus::class_name(3), "Mode 3");
}

#[test]
fn a_ldac_96k_flag_reaches_the_model_the_library_tail_and_the_device_row() {
    let addr = [0x02, 0, 0, 0, 0, 9];
    let mut app = App::new(240, 240);
    app.handle_event(Event::PairedDeviceUpserted(super::PairedDevice { addr, name: "B".into(), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true }));
    app.handle_event(Event::LdacSeen { addr });
    app.handle_event(Event::Ldac96kSeen { addr });
    let mut buf = vec![0u8; 1536];
    let n = app.library_snapshot(&mut buf);
    assert_eq!(buf[n - 1], 0b11, "caps byte: LDAC seen + 96 kHz");
    app.handle_event(Event::PairedDeviceForgotten { addr });
    assert!(app.model().ldac_96k_seen.is_empty());
}
