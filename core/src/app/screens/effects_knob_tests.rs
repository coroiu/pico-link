//! The editor on a knob-only board: A edits the focused value row, the knob
//! changes it, A or B leaves edit mode.

use crate::app::test_support::open_new_effect_editor;
use crate::app::{App, Event, VoiceState, VoiceUnavailable};
use crate::input::NavIntent::{self, Back, KnobCcw, KnobCw, Select, ShortcutX, ShortcutY};

use super::*;

fn editor(knob_only: bool) -> App {
    let mut app = App::new(320, 240);
    app.set_knob_only_input(knob_only);
    app.handle_event(Event::VoiceStateChanged(VoiceState::Unavailable(VoiceUnavailable::NoHeadset)));
    open_new_effect_editor(&mut app);
    let _ = saved(&mut app);
    app
}

fn press(app: &mut App, intents: &[NavIntent]) {
    app.handle_input(intents.to_vec());
}

fn saved(app: &mut App) -> Option<Preset> {
    let mut last = None;
    while let Some(command) = app.poll_command() {
        if let Command::SavePreset { blob, .. } = command {
            last = Some(Preset::from_wire(&blob));
        }
    }
    last
}

fn a_verb(app: &App) -> Option<Verb> {
    app.navigator.current().focused_activation()
}

fn row(app: &App) -> Option<ListItemKey> {
    app.navigator.current().selected_key()
}

/// Knob detents from CROSSFEED down to `row` in the hand-made editor.
fn focus(app: &mut App, row_key: ListItemKey) {
    for _ in 0..8 {
        if row(app) == Some(row_key) {
            return;
        }
        press(app, &[KnobCw]);
    }
    panic!("row not found");
}

fn draft(app: &App) -> Preset {
    app.editor_preview.borrow().clone().expect("an open editor").1
}

#[test]
fn a_enters_edit_mode_the_knob_steps_the_value_and_a_leaves() {
    let mut app = editor(true);
    focus(&mut app, ROW_GAIN);
    assert_eq!(a_verb(&app), Some(Verb::Edit));

    press(&mut app, &[Select, KnobCw, KnobCw]);
    assert_eq!(a_verb(&app), Some(Verb::Done));
    assert_eq!(row(&app), Some(ROW_GAIN), "the knob changes the value, not the focus");
    assert_eq!(saved(&mut app).expect("a save").bands[0].gain_cdb, 200, "clockwise increases");
    press(&mut app, &[KnobCcw]);
    assert_eq!(saved(&mut app).expect("a save").bands[0].gain_cdb, 100);
    press(&mut app, &[KnobCw; 20]);
    press(&mut app, &[KnobCw]);
    let _ = saved(&mut app);
    press(&mut app, &[KnobCw]);
    assert_eq!(saved(&mut app), None, "clamped at the top");
    assert_eq!(row(&app), Some(ROW_GAIN));

    press(&mut app, &[Select]);
    assert_eq!(a_verb(&app), Some(Verb::Edit));
    press(&mut app, &[KnobCw]);
    assert_eq!(row(&app), Some(ROW_Q), "outside edit mode the knob navigates");
    assert_eq!(saved(&mut app), None);
}

#[test]
fn freq_and_q_edit_in_place_too() {
    let mut app = editor(true);
    let before = draft(&app).bands[0];
    focus(&mut app, ROW_FREQ);
    press(&mut app, &[Select, KnobCw, Select]);
    assert!(draft(&app).bands[0].freq_half_hz > before.freq_half_hz);
    focus(&mut app, ROW_Q);
    press(&mut app, &[Select, KnobCw, Select]);
    assert!(draft(&app).bands[0].q_milli > before.q_milli);
}

#[test]
fn b_leaves_edit_mode_keeping_the_change_and_only_then_the_screen() {
    let mut app = editor(true);
    let title = String::from(app.current_screen_title());
    focus(&mut app, ROW_GAIN);
    press(&mut app, &[Select, KnobCcw, Back]);
    assert_eq!(app.current_screen_title(), title);
    assert_eq!(a_verb(&app), Some(Verb::Edit));
    assert_eq!(saved(&mut app).expect("a save").bands[0].gain_cdb, -100);

    press(&mut app, &[Back]);
    assert_ne!(app.current_screen_title(), title);
}

#[test]
fn a_short_value_row_opens_a_picker_on_the_current_value() {
    for knob_only in [true, false] {
        let mut app = editor(knob_only);
        let title = String::from(app.current_screen_title());
        assert_eq!(a_verb(&app), Some(Verb::Open));
        press(&mut app, &[Select]);
        assert_eq!(app.current_screen_title(), "Crossfeed");
        assert_eq!(row(&app), Some(ListItemKey::from_u64(u64::from(CrossfeedLevel::Medium.to_wire()))));

        // B changes nothing; picking the current value saves nothing.
        press(&mut app, &[NavIntent::Down, Back]);
        assert_eq!(app.current_screen_title(), title);
        press(&mut app, &[ShortcutX, Select, Select]);
        assert_eq!(saved(&mut app), None);
        assert!(app.editor_preview.borrow().as_ref().expect("open").2, "still bypassed");

        press(&mut app, &[Select, NavIntent::Down, Select]);
        assert_eq!(app.current_screen_title(), title);
        assert_eq!(saved(&mut app).expect("a save").crossfeed, CrossfeedLevel::Strong);
        assert!(!app.editor_preview.borrow().as_ref().expect("open").2, "a change ends bypass");
        assert_eq!(draft(&app).crossfeed, CrossfeedLevel::Strong);
        assert_eq!(row(&app), Some(ROW_CROSSFEED));
    }
}

#[test]
fn mic_boost_band_and_name_pickers_apply() {
    let mut app = editor(true);
    focus(&mut app, ROW_MIC_BOOST);
    press(&mut app, &[Select, KnobCw, KnobCw, Select]);
    assert_eq!(saved(&mut app).expect("a save").mic_boost, MicBoost::Db6);
    assert_eq!(app.mic_boost(), MicBoost::Db6);

    focus_up(&mut app, ROW_BAND);
    press(&mut app, &[Select, KnobCw, KnobCw, Select]);
    assert_eq!(saved(&mut app), None, "the band cursor is not saved");
    assert_eq!(a_verb(&app), Some(Verb::Open));
    focus(&mut app, ROW_GAIN);
    press(&mut app, &[Select, KnobCw, Select]);
    assert_eq!(saved(&mut app).expect("a save").bands[2].gain_cdb, 100);

    focus(&mut app, ROW_NAME);
    press(&mut app, &[Select]);
    assert_eq!(app.current_screen_title(), "Name");
    press(&mut app, &[KnobCw, Select]);
    assert_eq!(saved(&mut app).expect("a rename").name, "Relaxed");
    assert_eq!(draft(&app).name, "Relaxed");
}

fn focus_up(app: &mut App, row_key: ListItemKey) {
    for _ in 0..8 {
        if row(app) == Some(row_key) {
            return;
        }
        press(app, &[KnobCcw]);
    }
    panic!("row not found");
}

#[test]
fn x_and_y_stay_live_in_edit_mode() {
    let mut app = editor(true);
    focus(&mut app, ROW_GAIN);
    press(&mut app, &[Select, KnobCw, ShortcutY]);
    assert_eq!(saved(&mut app).expect("a reset").bands[0].gain_cdb, 0);
    assert_eq!(a_verb(&app), Some(Verb::Done));
    press(&mut app, &[ShortcutX]);
    assert_eq!(a_verb(&app), Some(Verb::Done));
}

#[test]
fn edit_mode_is_visible() {
    let mut app = editor(true);
    focus(&mut app, ROW_GAIN);
    app.render();
    let focused = app.framebuffer_raw().to_vec();
    press(&mut app, &[Select]);
    app.render();
    assert_ne!(app.framebuffer_raw(), &focused[..]);
    press(&mut app, &[Select]);
    app.render();
    assert_eq!(app.framebuffer_raw(), &focused[..]);
}

#[test]
fn locked_read_only_rows_stay_inert() {
    let mut app = App::new(320, 240);
    app.set_knob_only_input(true);
    crate::app::test_support::ready_presets(&mut app);
    let stored = Preset { eq_locked: true, ..new_effect_preset("Imported") };
    app.handle_event(Event::PresetLoaded { id: 1, blob: stored.to_wire().to_vec() });
    press(&mut app, &[ShortcutY, KnobCw, Select, Select]);
    assert_eq!(app.current_screen_title(), "Imported");
    assert_eq!(a_verb(&app), Some(Verb::Open), "CROSSFEED");
    press(&mut app, &[KnobCw]);
    assert_eq!(a_verb(&app), None, "PREAMP");
    press(&mut app, &[Select, KnobCw]);
    assert_eq!(row(&app), Some(locked_band_row_key(0)));
    assert_eq!(a_verb(&app), None);
}

#[test]
fn with_a_dpad_left_right_step_and_a_is_inert_on_long_ladders() {
    let mut app = editor(false);
    press(&mut app, &[NavIntent::Down, NavIntent::Down]);
    assert_eq!(row(&app), Some(ROW_FREQ));
    assert_eq!(a_verb(&app), None);
    press(&mut app, &[Select, NavIntent::Down]);
    assert_eq!(row(&app), Some(ROW_GAIN));
    assert_eq!(saved(&mut app), None);
    press(&mut app, &[NavIntent::Up, NavIntent::Up, NavIntent::Up, NavIntent::Right]);
    assert_eq!(saved(&mut app).expect("a save").crossfeed, CrossfeedLevel::Strong);
}
