#![cfg(test)]

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use embedded_graphics::pixelcolor::raw::{RawData, RawU16};
use embedded_graphics::pixelcolor::Rgb565;

use crate::input::NavIntent;

use super::{App, ConnectedCodec, DeviceAddr, Event, LinkState, PairedDevice, StoreStatus};

/// Home(1) -> Devices(2): one `Select` (A / centre) on the status face.
pub(in crate::app) fn open_devices(app: &mut App) {
    app.handle_input(vec![NavIntent::Select]); // Home status -> Devices
}

/// Home(1) -> Devices(2) -> Wizard(3) -- see `open_devices` above; one
/// further `Select` activates the fixed "Pair new headphones" row
/// (there being no other paired devices at this point), pushing the
/// wizard straight into `WizardPhase::Scanning`. Local copy of
/// `render::wizard`'s own test-only helper of the same name -- that
/// one is private to its module's test mod, and this crate has no
/// shared test-support module to hoist it into.
pub(in crate::app) fn open_wizard(app: &mut App) {
    open_devices(app);
    app.handle_input(vec![NavIntent::Select]); // "Pair new headphones" row -> pushes the wizard
}

/// Bead `pico-link-ryw.14`, Ada's preset-id-allocation contract:
/// `App::presets_ready` defaults `false` in real firmware (a real boot must
/// not let anything allocate a preset id before C's own high-water mark has
/// arrived, see that field's doc comment) -- so any test that creates a
/// preset (New effect, import) needs this pushed first, same as C's own
/// real boot sequence would push it. One shared helper rather than seeding
/// every individual test: every call site that needs readiness routes
/// through [`open_effects_list`] or this function directly.
/// `next_id: 1` matches [`crate::dsp::PresetStore::new`]'s own starting
/// value -- these tests want an ordinary "nothing loaded yet" boot, not the
/// high-water-mark-specific scenario `pico-link-ryw.14`'s own "not ready"
/// regression test constructs by hand.
pub(in crate::app) fn ready_presets(app: &mut App) {
    app.handle_event(Event::PresetStoreLoaded { count: 0, status: StoreStatus::FirstBoot, next_id: 1 });
}

/// Draws the confirmation on top and lets its dwell pass, so A is armed.
pub(in crate::app) fn show_confirm(app: &mut App) {
    app.render();
    let dwell = u64::try_from(crate::render::confirm::ARM_DWELL.as_micros()).expect("a short dwell");
    app.tick(app.now_us + dwell);
}

/// Home(1) -> Effects list(2): `MENU_ROW_EFFECTS` (`render::home`) is index
/// 1, one `Down` past the menu face's default Bluetooth selection; Y opens
/// the menu face. Also readies the
/// preset store (see [`ready_presets`]) -- every caller of this helper goes
/// on to either read the effects list or create/import a preset, both of
/// which need it.
pub(in crate::app) fn open_effects_list(app: &mut App) {
    ready_presets(app);
    app.handle_input(vec![NavIntent::ShortcutY]); // Home status -> menu face (Bluetooth selected)
    app.handle_input(vec![NavIntent::Down]); // move selection onto the Effects row
    app.handle_input(vec![NavIntent::Select]); // Effects row -> pushes the effects list
}

/// [`open_effects_list`] -> editor(3): with an empty [`crate::dsp::
/// PresetStore`] the effects list's sole row is "New effect"
/// (`effects.rs`'s `effects_list_rows`), so one more `Select` activates
/// it -- which, per Andreas's save-immediately ruling, also queues one
/// `Command::SavePreset { preset_id: 0, .. }` before the editor is even
/// built.
pub(in crate::app) fn open_new_effect_editor(app: &mut App) {
    open_effects_list(app);
    app.handle_input(vec![NavIntent::Select]); // "New effect" row -> auto-saves, pushes the editor
}

/// The Devices screen reads `BtModel::paired` (not `BtModel::discovered`,
/// the wizard's own scan list -- see that field's doc comment), mutated
/// only by [`Event::PairedDeviceUpserted`]/[`Event::PairedDeviceForgotten`].
/// Shorthand for building one such event in these tests.
pub(in crate::app) fn upsert(addr: [u8; 6], name: &str, mru_seq: u32) -> Event {
    Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from(name), mru_seq, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true })
}

/// Like [`upsert`] but with a real `ldac_quality`, for tests of the
/// `QUALITY` row/picker's stored-echo behaviour.
pub(in crate::app) fn upsert_with_quality(addr: [u8; 6], name: &str, mru_seq: u32, ldac_quality: u8) -> Event {
    Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from(name), mru_seq, codec_id: 0, codecs: 0, ldac_quality, preset_id: 0, bonded: true })
}

pub(in crate::app) const DGX_ADDR: DeviceAddr = [9, 8, 7, 6, 5, 4];

/// Folds the two events that take a fresh `App` from Idle to a fully
/// connected, codec-reporting link -- exactly what `firmware/src/a2dp.c`
/// fires in sequence on a real successful pairing.
pub(in crate::app) fn connect_link(app: &mut App) {
    app.handle_event(Event::LinkStateChanged(LinkState::Connected));
    app.handle_event(Event::CodecChanged(ConnectedCodec {
        addr: DGX_ADDR,
        word: String::from("LDAC"),
        nominal_bitrate_bps: 909_000,
        sample_rate_hz: 48_000,
    }));
}

pub(in crate::app) fn assert_link_still_connected(app: &App) {
    assert_eq!(app.model().link_state, LinkState::Connected, "link_state must still read Connected");
    assert_eq!(
        app.model().connected_codec.as_ref().map(|c| c.word.as_str()),
        Some("LDAC"),
        "connected_codec must survive the navigation -- this is what pico-link-1v5 keys the hero word off"
    );
}

/// Drains the command queue and asserts it was completely empty -- not
/// just absent of one variant. A test that only checks for a Disconnect
/// that cannot exist in the FFI (`pico_link_ui.h:51-76` has no such tag)
/// would prove nothing.
pub(in crate::app) fn assert_no_commands_queued(app: &mut App) {
    let mut drained = Vec::new();
    while let Some(cmd) = app.poll_command() {
        drained.push(cmd);
    }
    assert!(drained.is_empty(), "navigating to Home must not queue any command, got {drained:?}");
}

/// Renders Home (must be at depth 1, status face) and checks the label row
/// carries accent ink: the codec word of a nominal connection. The no-link
/// label is neutral ink.
pub(in crate::app) fn assert_home_hero_renders_connected(app: &mut App) {
    assert_eq!(app.navigator_depth(), 1, "hero only renders on Home's status face at the root");
    app.render();
    let accent = crate::render::text::blend565(0, app.backdrop().accent(), u8::MAX);
    let fb = app.render();
    let in_label_row = |p: embedded_graphics::Pixel<Rgb565>| (38..56).contains(&p.0.y) && p.0.x < 180;
    assert!(
        fb.pixels().any(|p| in_label_row(p) && RawU16::from(p.1).into_inner() == accent),
        "a connected codec word should paint accent ink on the label row"
    );
}
