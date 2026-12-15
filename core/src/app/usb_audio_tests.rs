//! The on-device USB audio entry (bead `pico-link-53wk.5`).

use alloc::vec;
use embedded_graphics::prelude::Size;

use crate::input::NavIntent;
use crate::render::text::{face, Role};
use crate::render::Verb;

use super::{App, Command, Event};

fn status(active: u8, committed: u8, trial: u8, last_result: u8) -> Event {
    Event::UsbClassStatus { active, committed, trial, last_result }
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
    // Full is checked: picking it does nothing.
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
    app.handle_input(vec![NavIntent::Select]); // Full is first and unchecked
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
    let body = "Pico Link restarts. It may show up as a new sound device.";
    let lines = face(Role::Small).wrap(body, fits, 3);
    assert_eq!(lines.join(" "), body, "nothing may be cut off");
    assert_eq!(lines.len(), 3);
    for headline in ["Switch to Compatible?", "Switch to Full?"] {
        let lines = face(Role::Heading).wrap(headline, fits, 2);
        assert_eq!(lines.join(" "), headline);
    }
    assert_eq!(face(Role::Heading).wrap("Switch to Compatible?", fits, 2).len(), 2);
}

#[test]
fn the_revert_notice_fits_in_both_orders_at_240() {
    let fits = 240 - 2 * 12;
    for (headline, body) in [
        ("Back to Full", "Compatible didn't start. Pico Link went back to Full."),
        ("Back to Compatible", "Full didn't start. Pico Link went back to Compatible."),
    ] {
        assert_eq!(face(Role::Heading).wrap(headline, fits, 2).len(), 1, "{headline}");
        let lines = face(Role::Small).wrap(body, fits, 3);
        assert_eq!(lines.join(" "), body);
        assert!(lines.len() <= 2, "{body}: {}", lines.len());
    }
}

#[test]
fn the_restart_rail_word_fits_its_slot_like_the_other_confirm_verbs() {
    let rail = face(Role::Rail);
    assert_eq!(Verb::Restart.as_str(), "restart");
    assert!(rail.width("restart") <= crate::render::chrome::RAIL_WIDTH, "{}", rail.width("restart"));
    assert!(Verb::Restart.as_str() != Verb::Delete.as_str() && Verb::Restart.as_str() != Verb::Forget.as_str());
}
