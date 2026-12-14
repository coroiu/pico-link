//! Every control, on a knob-only board, with knob detents, push/A, B, X and Y
//! only -- no Up, Down, Left or Right.
//!
//! Two layers. A crawl walks every screen it can reach and, wherever a d-pad
//! board answers Left/Right, requires a knob way to change the same thing: a
//! new value row that a knob cannot reach fails here without being listed
//! anywhere. The tests below it drive each known control by name.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::dsp::{CrossfeedLevel, Preset};
use crate::input::NavIntent::{self, Back, KnobCcw, KnobCw, Left, Right, Select, ShortcutX, ShortcutY};
use crate::platform::Instant;
use crate::render::Verb;

use super::test_support::{connect_link, ready_presets, show_confirm, upsert, DGX_ADDR};
use super::model::MAX_PAIRED_DEVICES;
use super::{App, Command, ConnectFailureReason, DeviceEntry, Event, FaultKey, VoiceState};

const OTHER_ADDR: [u8; 6] = [3; 6];

/// A voice board, two paired headsets (one connected over LDAC), a
/// hand-made and an imported effect, and one fault on record.
fn fixture(knob_only: bool) -> App {
    let mut app = App::new(320, 240);
    app.set_knob_only_input(knob_only);
    ready_presets(&mut app);
    let mut hand = Preset::new("Meetings");
    hand.crossfeed = CrossfeedLevel::Medium;
    hand.bands = Preset::from_wire(&new_effect_blob()).bands;
    let mut imported = hand.clone();
    imported.name = String::from("Imported");
    imported.eq_locked = true;
    app.handle_event(Event::PresetLoaded { id: 1, blob: hand.to_wire().to_vec() });
    app.handle_event(Event::PresetLoaded { id: 2, blob: imported.to_wire().to_vec() });
    app.handle_event(upsert(DGX_ADDR, "Cans", 2));
    app.handle_event(upsert(OTHER_ADDR, "Buds", 1));
    connect_link(&mut app);
    app.handle_event(Event::ConnectSucceeded { addr: DGX_ADDR, degraded: false, seq: 0 });
    app.handle_event(Event::VoiceStateChanged(VoiceState::Off));
    app.set_audio_warnings(true);
    app.model.borrow_mut().fault_log.record(FaultKey::BufOverflow, Instant::from_micros(0), None, 1);
    drain(&mut app);
    app
}

/// The blob of a freshly created effect: the editor's own default bands.
fn new_effect_blob() -> Vec<u8> {
    let mut app = App::new(240, 240);
    super::test_support::open_new_effect_editor(&mut app);
    drain(&mut app)
        .into_iter()
        .find_map(|c| match c {
            Command::SavePreset { blob, .. } => Some(blob),
            _ => None,
        })
        .expect("a new effect is saved at once")
}

fn drain(app: &mut App) -> Vec<Command> {
    core::iter::from_fn(|| app.poll_command()).collect()
}

fn press(app: &mut App, intents: &[NavIntent]) {
    // One at a time, rendering between, as the device does.
    for &intent in intents {
        app.handle_input(vec![intent]);
        app.render();
    }
}

fn replay(knob_only: bool, path: &[NavIntent]) -> App {
    let mut app = fixture(knob_only);
    press(&mut app, path);
    drain(&mut app);
    app
}

fn screen_name(app: &App) -> String {
    let face = if app.on_home_status_face() { " (status)" } else { "" };
    format!("{}{face}", app.current_screen_title())
}

fn selected(app: &App) -> Option<usize> {
    app.navigator.current().selected_index()
}

fn verb(app: &App) -> Option<Verb> {
    app.navigator.current().focused_activation()
}

/// Everything an input could visibly or externally change.
fn observe(app: &mut App) -> (Vec<u16>, Vec<String>) {
    app.render();
    let pixels = app.framebuffer_raw().to_vec();
    (pixels, drain(app).iter().map(|c| format!("{c:?}")).collect())
}

/// Whether Left or Right does anything here on a d-pad board.
fn answers_left_right(path: &[NavIntent]) -> bool {
    [Left, Right].into_iter().any(|intent| {
        let mut app = replay(false, path);
        let before = observe(&mut app).0;
        press(&mut app, &[intent]);
        let after = observe(&mut app);
        after.0 != before || !after.1.is_empty()
    })
}

/// Whether a knob can change the focused row's value: edit mode and turn, or
/// open a list and pick another entry.
fn knob_changes_value(path: &[NavIntent]) -> bool {
    let turns: [&[NavIntent]; 3] = [&[KnobCw], &[KnobCcw], &[KnobCw, KnobCw]];
    turns.into_iter().any(|turn| {
        let mut app = replay(true, path);
        let depth = app.navigator.depth();
        let before = observe(&mut app).0;
        if !matches!(verb(&app), Some(Verb::Edit | Verb::Open)) {
            return false;
        }
        press(&mut app, &[Select]);
        press(&mut app, turn);
        press(&mut app, &[Select]);
        app.navigator.depth() == depth && observe(&mut app).0 != before
    })
}

#[test]
fn every_reachable_screen_is_fully_operable_with_a_knob() {
    let mut seen = BTreeSet::new();
    let mut queue: Vec<Vec<NavIntent>> = vec![Vec::new()];
    seen.insert(screen_name(&fixture(true)));
    let mut stepped_rows = 0;
    let mut unreachable = Vec::new();

    while let Some(screen_path) = queue.pop() {
        let here = screen_name(&replay(true, &screen_path));
        let mut focus_path = screen_path.clone();
        let mut last_focus = None;
        for row in 0..32 {
            let app = replay(true, &focus_path);
            let focus = selected(&app);
            if row > 0 && (focus.is_none() || focus == last_focus) {
                break;
            }
            last_focus = focus;

            if answers_left_right(&focus_path) {
                stepped_rows += 1;
                if !knob_changes_value(&focus_path) {
                    unreachable.push(format!("{here}, row {row}"));
                }
            }

            for button in [Select, ShortcutX, ShortcutY] {
                let mut path = focus_path.clone();
                path.push(button);
                let next = replay(true, &path);
                if seen.insert(screen_name(&next)) {
                    queue.push(path.clone());
                    // Every pushed screen can be left with B.
                    let depth = next.navigator.depth();
                    if depth > 1 {
                        let mut next = next;
                        press(&mut next, &[Back]);
                        assert_eq!(next.navigator.depth(), depth - 1, "B does not leave {}", screen_name(&replay(true, &path)));
                    }
                }
            }
            focus_path.push(KnobCw);
        }
    }

    assert!(unreachable.is_empty(), "values a knob cannot change: {unreachable:?}");
    assert!(stepped_rows >= 10, "the crawl found only {stepped_rows} Left/Right rows; it is not reaching the editors");
    for title in [
        "Meetings", "Imported", "Crossfeed", "Mic boost", "Band", "Name", "Effect", "Quality", "Buffer", "LDAC minimum", "Brightness", "Screensaver", "Disconnected", "Connected", "Starts after", "Now playing",
        "View brightness",
    ] {
        assert!(seen.contains(title), "the crawl never reached {title:?}: {seen:?}");
    }
}

// --- Each control by name ----------------------------------------------------

/// Home status -> menu face -> `row` (0 Bluetooth, 1 Effects, 2 Settings).
fn open_menu(app: &mut App, row: usize) {
    press(app, &[ShortcutY]);
    press(app, &vec![KnobCw; row]);
    press(app, &[Select]);
}

fn move_to(app: &mut App, row: usize) {
    press(app, &[KnobCcw; 16]);
    press(app, &vec![KnobCw; row]);
}

/// Opens the picker behind `row` and picks a different entry; the list under
/// it must then read differently.
fn pick_something_else(app: &mut App, row: usize) {
    move_to(app, row);
    let title = String::from(app.current_screen_title());
    let before = observe(app).0;
    let turns: [&[NavIntent]; 4] = [&[KnobCw], &[KnobCcw], &[KnobCw, KnobCw], &[KnobCcw, KnobCcw]];
    for turn in turns {
        press(app, &[Select]);
        assert_ne!(app.current_screen_title(), title, "row {row} of {title} opens no list");
        press(app, turn);
        press(app, &[Select]);
        // Pickers either close on a pick or wait for the stored echo.
        if app.current_screen_title() != title {
            press(app, &[Back]);
        }
        assert_eq!(app.current_screen_title(), title);
        if observe(app).0 != before {
            return;
        }
    }
    panic!("row {row} of {title} never changed");
}

#[test]
fn every_settings_row_changes() {
    let mut app = fixture(true);
    open_menu(&mut app, 2);
    for row in 0..3 {
        pick_something_else(&mut app, row);
    }
    // SCREENSAVER (row 3) is a page of pickers: Type and Starts after always;
    // the default Type (Black) hides Brightness and Show aurora.
    move_to(&mut app, 3);
    press(&mut app, &[Select]);
    assert_eq!(app.current_screen_title(), "Screensaver");
    for row in 0..2 {
        pick_something_else(&mut app, row);
    }
    press(&mut app, &[Back]);
    assert_eq!(app.current_screen_title(), "Settings");
    move_to(&mut app, 4);
    press(&mut app, &[Select]);
    assert_eq!(app.current_screen_title(), "Now playing");
    // HOME ROW, IDLE VIEW, VIEW STYLE, ALBUM ART, LEVEL METER, STATUS BAR
    // cycle on a press.
    for row in [0, 1, 2, 4, 5, 6] {
        move_to(&mut app, row);
        let before = observe(&mut app).0;
        press(&mut app, &[Select]);
        assert_ne!(observe(&mut app).0, before, "NOW PLAYING row {row}");
    }
    pick_something_else(&mut app, 3);
}

#[test]
fn device_page_quality_effect_link_and_forget() {
    let mut app = fixture(true);
    press(&mut app, &[Select, Select]); // Home -> Devices -> the connected (pinned-first) row's page
    assert_eq!(app.current_screen_title(), "Cans");

    for (row, title, wanted) in [(1, "Quality", "SetDeviceLdacQuality"), (2, "Effect", "AssignPreset")] {
        move_to(&mut app, row);
        press(&mut app, &[Select]);
        assert_eq!(app.current_screen_title(), title);
        drain(&mut app);
        press(&mut app, &[KnobCw, Select]);
        let sent = format!("{:?}", drain(&mut app));
        assert!(sent.contains(wanted), "{title} sent {sent}");
        press(&mut app, &[Back]);
    }

    press(&mut app, &[ShortcutX]);
    assert!(!drain(&mut app).is_empty(), "X drops the link");

    move_to(&mut app, 8); // last row: Forget this device
    press(&mut app, &[Select]);
    assert_eq!(app.navigator.depth(), 4, "forget asks first");
    assert!(!format!("{:?}", drain(&mut app)).contains("ForgetDevice"), "one press must not forget");
    show_confirm(&mut app);
    press(&mut app, &[Select]);
    let sent = format!("{:?}", drain(&mut app));
    assert!(sent.contains("Forget"), "{sent}");
}

#[test]
fn disconnected_device_page_from_the_devices_list() {
    let mut app = fixture(true);
    app.handle_event(Event::LdacSeen { addr: OTHER_ADDR });
    open_menu(&mut app, 0);
    move_to(&mut app, 1);
    press(&mut app, &[ShortcutY]);
    assert_eq!(app.current_screen_title(), "Buds");

    for (row, title, wanted) in [(1, "Quality", "SetDeviceLdacQuality"), (2, "Effect", "AssignPreset")] {
        move_to(&mut app, row);
        press(&mut app, &[Select]);
        assert_eq!(app.current_screen_title(), title);
        drain(&mut app);
        press(&mut app, &[KnobCw, Select]);
        let sent = format!("{:?}", drain(&mut app));
        assert!(sent.contains(wanted), "{title} sent {sent}");
        press(&mut app, &[Back]);
    }

    press(&mut app, &[ShortcutX]);
    let sent = format!("{:?}", drain(&mut app));
    assert!(sent.contains("Connect {"), "X links: {sent}");
    press(&mut app, &[Back]); // cancels, leaving the wizard
    assert_eq!(app.current_screen_title(), "Buds");
    drain(&mut app);

    move_to(&mut app, 8); // last row: Forget this device
    press(&mut app, &[Select]);
    drain(&mut app);
    show_confirm(&mut app);
    press(&mut app, &[Select]);
    assert!(format!("{:?}", drain(&mut app)).contains("ForgetDevice"));
    press(&mut app, &[Back]);
    assert_eq!(app.current_screen_title(), "Headphones");
}

#[test]
fn devices_forget_by_x_and_pairing_wizard() {
    let mut app = fixture(true);
    open_menu(&mut app, 0);
    press(&mut app, &[ShortcutX]);
    assert_eq!(app.navigator.depth(), 3, "forget confirm");
    drain(&mut app);
    show_confirm(&mut app);
    press(&mut app, &[Select]);
    assert!(format!("{:?}", drain(&mut app)).contains("Forget"));

    move_to(&mut app, 8); // last row: Pair new headphones
    press(&mut app, &[Select]);
    for byte in [7, 8] {
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [byte; 6], name: format!("New {byte}"), rssi: -40, class_of_device: 0x24_04_04 }));
    }
    app.render();
    drain(&mut app);
    press(&mut app, &[KnobCw, Select]);
    let sent = format!("{:?}", drain(&mut app));
    assert!(sent.contains("Connect"), "{sent}");
}

#[test]
fn effects_list_new_assign_and_delete() {
    let mut app = fixture(true);
    open_menu(&mut app, 1);
    drain(&mut app);
    press(&mut app, &[ShortcutY]);
    assert!(format!("{:?}", drain(&mut app)).contains("AssignPreset"), "Y uses the effect");

    move_to(&mut app, 1);
    press(&mut app, &[ShortcutX]);
    assert_eq!(app.navigator.depth(), 3, "delete asks first");
    drain(&mut app);
    show_confirm(&mut app);
    press(&mut app, &[Select]);
    assert!(format!("{:?}", drain(&mut app)).contains("DeletePreset"));

    move_to(&mut app, 8); // last row: New effect
    press(&mut app, &[Select]);
    assert!(format!("{:?}", drain(&mut app)).contains("SavePreset"));
}

#[test]
fn home_volume_voice_why_page_and_menu() {
    let mut app = fixture(true);
    press(&mut app, &[KnobCw, KnobCw]);
    assert_eq!(app.take_volume_step(), Some(2));
    press(&mut app, &[Back]);
    assert!(format!("{:?}", drain(&mut app)).contains("SetVoiceMode"));
    press(&mut app, &[ShortcutX]);
    assert_eq!(app.navigator.depth(), 2, "why page");
    press(&mut app, &[Back]);
    for (row, title) in [(0, "Headphones"), (1, "Effects"), (2, "Settings")] {
        open_menu(&mut app, row);
        assert_eq!(app.navigator.depth(), 2, "menu row {title}");
        press(&mut app, &[Back, Back]);
        assert!(app.on_home_status_face());
    }
}

#[test]
fn forget_picker_when_the_list_is_full() {
    let mut app = fixture(true);
    for i in 10..10 + u8::try_from(MAX_PAIRED_DEVICES).expect("small") {
        app.handle_event(upsert([i; 6], "Cans", u32::from(i)));
    }
    open_menu(&mut app, 0);
    press(&mut app, &[KnobCw; 16]); // Pair new headphones
    press(&mut app, &[Select]);
    assert_eq!(app.navigator.depth(), 3, "at the cap: choose one to forget");
    press(&mut app, &[KnobCw, Select]);
    assert_eq!(app.navigator.depth(), 4, "then confirm");
    drain(&mut app);
    show_confirm(&mut app);
    press(&mut app, &[Select]);
    assert!(format!("{:?}", drain(&mut app)).contains("Forget"));
}

#[test]
fn wizard_rescan_and_retry() {
    let mut app = App::new(320, 240);
    app.set_knob_only_input(true);
    open_menu(&mut app, 0);
    press(&mut app, &[Select]); // Pair new headphones
    app.handle_event(Event::DiscoveryStateChanged { scanning: false });
    app.render();
    drain(&mut app);
    press(&mut app, &[Select]);
    assert!(format!("{:?}", drain(&mut app)).contains("Scan"), "nothing found: A scans again");

    let seq = app.seed_connect_attempt_for_test([4; 6]);
    app.handle_event(Event::ConnectFailed { addr: [4; 6], reason: ConnectFailureReason::Timeout, seq });
    app.render();
    drain(&mut app);
    press(&mut app, &[ShortcutX]);
    assert!(format!("{:?}", drain(&mut app)).contains("Connect"), "failed: X retries");
}
