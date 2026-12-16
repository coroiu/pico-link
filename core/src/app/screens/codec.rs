//! The device page's `CODEC` picker: Automatic plus every codec both this
//! headphone and this board support (bead `pico-link-2tc2.13`).

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::render::theme::Tone;
use crate::render::wizard::build_wizard_screen_titled;
use crate::render::{Action, HelpRef, ListItemKey, Screen};

use super::super::codec_pref::{codec_name, codec_offered, effective_codec, CODEC_AUTOMATIC, CODEC_PREFERENCE};
use super::super::radio_actions::set_codec;
use super::super::{BtModel, Command, ConnectInitiator, ConnectStep, DeviceAddr, ModelHandle, PickerKind, ScreenId, WizardPhase};
use super::devices::paired_device_label;
use super::help;
use super::picker::{build_picker_view_screen_with, PickerExtras, PickerOption};

fn codec_options(model: &BtModel, addr: DeviceAddr) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let Some(device) = model.paired.iter().find(|d| d.addr == addr) else {
        return (Vec::new(), None);
    };
    let live = model.connected_codec.as_ref().filter(|_| model.connected_addr == Some(addr));
    let note = |text: &str| Some((String::from(text), Tone::Secondary));
    let option = |id: u8, label: &str, note, selectable| PickerOption {
        key: ListItemKey::from_u64(u64::from(id)),
        label: String::from(label),
        note,
        selectable,
        locked: false,
    };

    // What Automatic would give, so the choice is not a blind one.
    let automatic = effective_codec(CODEC_AUTOMATIC, device.codecs).and_then(codec_name);
    let mut options = vec![option(CODEC_AUTOMATIC, "Automatic", automatic.and_then(note), true)];
    for id in CODEC_PREFERENCE {
        let Some(name) = codec_name(id) else { continue };
        if codec_offered(device.codecs, id) {
            let in_use = live.is_some_and(|c| c.word == name);
            options.push(option(id, name, in_use.then(|| note("in use")).flatten(), true));
        } else if id == device.codec_id {
            // A stored pin the headphone no longer offers stays visible.
            options.push(option(id, name, note("not offered"), false));
        }
    }
    (options, Some(ListItemKey::from_u64(u64::from(device.codec_id))))
}

/// Built once per push; the picker re-reads the model every frame. Picking a
/// codec that changes the live stream reconnects through the wizard's
/// progress screen; anything else only stores the choice.
pub(in crate::app) fn build_codec_picker_screen(
    model: &ModelHandle,
    addr: DeviceAddr,
    commands: &Rc<RefCell<VecDeque<Command>>>,
    wizard_phase: &Rc<RefCell<WizardPhase>>,
) -> Screen {
    let model_for_projection = Rc::clone(model);
    let projection = move || codec_options(&model_for_projection.borrow(), addr);
    let model = Rc::clone(model);
    let commands = Rc::clone(commands);
    let wizard_phase = Rc::clone(wizard_phase);
    let on_pick = move |key: ListItemKey| {
        let Ok(codec_id) = u8::try_from(key.as_u64()) else { return Action::None };
        let title = {
            let model = model.borrow();
            match model.paired.iter().find(|d| d.addr == addr) {
                Some(device) if device.codec_id != codec_id => paired_device_label(device),
                _ => return Action::None,
            }
        };
        if !set_codec(&model, &commands, addr, codec_id, ConnectInitiator::Device) {
            // The check follows the `PairedDeviceUpserted` echo.
            return Action::None;
        }
        *wizard_phase.borrow_mut() = WizardPhase::connecting_pending(addr, ConnectStep::Disconnecting);
        let phase = Rc::clone(&wizard_phase);
        let model = Rc::clone(&model);
        let commands = Rc::clone(&commands);
        Action::PushView(Box::new(move || build_wizard_screen_titled(title, phase, model, commands)))
    };
    let extras = PickerExtras { help: Some(|_| Some(HelpRef::page(&help::CODEC))), footer: None, help_dyn: None };
    build_picker_view_screen_with(ScreenId::Picker(PickerKind::Codec, addr), "Codec", None, extras, projection, on_pick)
}

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use alloc::vec;

    use crate::app::test_support::{open_devices, upsert};
    use crate::app::{App, Command, ConnectedCodec, Event, PairedDevice};
    use crate::input::NavIntent::{self, KnobCcw, KnobCw, Select};

    const ADDR: [u8; 6] = [9; 6];
    /// SBC, LDAC, aptX, aptX HD.
    const ALL: u8 = 0b1_1110;

    fn cans(codec_id: u8, codecs: u8) -> Event {
        Event::PairedDeviceUpserted(PairedDevice { addr: ADDR, name: String::from("Cans"), mru_seq: 1, codec_id, codecs, ldac_quality: 0, preset_id: 0, bonded: true })
    }

    fn press(app: &mut App, intents: &[NavIntent]) {
        for &intent in intents {
            app.handle_input(vec![intent]);
            app.render();
        }
    }

    /// The connected headphone's codec picker, driven with the knob alone.
    fn open_picker(codec_id: u8, codecs: u8, word: &str) -> App {
        let mut app = App::new(320, 240);
        app.set_knob_only_input(true);
        app.handle_event(upsert(ADDR, "Cans", 1));
        app.handle_event(cans(codec_id, codecs));
        app.handle_event(Event::ConnectSucceeded { addr: ADDR, degraded: false, seq: 0 });
        app.handle_event(Event::CodecChanged(ConnectedCodec { addr: ADDR, word: String::from(word), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
        while app.poll_command().is_some() {}
        open_devices(&mut app);
        press(&mut app, &[Select, Select]); // device page, then CODEC (row 0)
        assert_eq!(app.current_screen_title(), "Codec");
        app
    }

    #[test]
    fn picking_another_codec_on_the_connected_headphone_reconnects_through_the_progress_screen() {
        let mut app = open_picker(0, ALL, "LDAC");
        press(&mut app, &[KnobCw, KnobCw, Select]); // Automatic, LDAC, aptX HD
        let Some(Command::SetDeviceCodec { addr, codec_id, seq }) = app.poll_command() else { panic!("no codec command") };
        assert_eq!((addr, codec_id), (ADDR, 4));
        assert_ne!(seq, 0);
        assert_eq!(app.current_screen_title(), "Cans", "the wizard's progress screen");
        app.handle_event(cans(4, ALL));
        app.handle_event(Event::ConnectSucceeded { addr: ADDR, degraded: false, seq });
        app.handle_event(Event::WizardAutoDismiss);
        assert_eq!(app.navigator_depth(), 1);
    }

    #[test]
    fn a_pick_that_keeps_the_live_codec_only_stores_it_and_automatic_stays_selectable() {
        let mut app = open_picker(0, ALL, "LDAC");
        press(&mut app, &[KnobCw, Select]); // pin LDAC, already live
        assert_eq!(app.poll_command(), Some(Command::SetDeviceCodec { addr: ADDR, codec_id: 2, seq: 0 }));
        assert_eq!(app.current_screen_title(), "Codec");
        app.handle_event(cans(2, ALL));
        app.render();
        press(&mut app, &[KnobCcw, Select]);
        assert_eq!(app.poll_command(), Some(Command::SetDeviceCodec { addr: ADDR, codec_id: 0, seq: 0 }));
    }

    #[test]
    fn only_offered_codecs_are_listed_and_a_missing_pin_cannot_be_picked() {
        // SBC and LDAC offered, aptX pinned earlier: Automatic, LDAC, aptX (dim), SBC.
        let mut app = open_picker(3, 0b110, "LDAC");
        press(&mut app, &[KnobCw, KnobCw, Select]);
        assert_eq!(app.poll_command(), None);
        press(&mut app, &[KnobCw, Select]); // SBC
        assert!(matches!(app.poll_command(), Some(Command::SetDeviceCodec { codec_id: 1, .. })));
    }
}
