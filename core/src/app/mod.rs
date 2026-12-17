//! `App`: the platform-free application state the unified main loop
//! ([`crate::run::run`]) drives every frame.
//!
//! Owns the [`Navigator`] (built over the Home root screen), the live
//! [`BtModel`], and the single [`FrameBuffer565`] it renders into. Bluetooth
//! events fold into the model via [`App::handle_event`]; user input reaches
//! the navigator via [`App::handle_input`]; screens read the model to render
//! and queue [`Command`]s back out through [`App::poll_command`].

use alloc::collections::VecDeque;
use alloc::rc::Rc;
mod volume_hold;
mod volume_toast;
mod backdrop_state;
mod saver_state;
#[cfg(test)]
mod knob_tests;
#[cfg(test)]
mod knob_runthrough_tests;
#[cfg(test)]
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::time::Duration;


use crate::input::NavIntent;
use crate::audio::{AbrFloor, CushionPolicy};
use crate::dsp::{MicBoost, import_preset, EqApoError, EqApoOverride, EqApoSession, ImportError, ImportOutcome, Preset, Program, PresetStore};
use crate::render::backdrop::Compositor;
use crate::render::damage::Damage;
use crate::render::volume_toast::{ToastBody, VolumeToast};
use crate::render::ListItemKey;

/// What can go wrong dispatching one `EQ BEGIN`/`EQ <line>`/`EQ END`
/// console command against [`App`]'s session state -- a thin wrapper
/// around [`crate::dsp::EqApoError`]/[`crate::dsp::EqApoLineError`] that
/// adds the one failure mode the parser itself can't see:
/// [`Self::NotInSession`], a command arriving with no `EQ BEGIN` open (or
/// one already consumed by a prior `EQ END`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugEqCommandError {
    /// `EQ <line>` or `EQ END` arrived with no in-progress session.
    NotInSession,
    /// `EQ <line>` failed to parse -- see [`crate::dsp::EqApoLineError`]
    /// for the line number this line was within the session.
    Line(crate::dsp::EqApoLineError),
    /// `EQ END` finished a session that had no `Preamp:` line
    /// ([`EqApoError::MissingPreamp`]) or no enabled filters
    /// ([`EqApoError::NoBands`]) -- session-wide, not one line's fault.
    Finish(EqApoError),
}
use crate::power::{DisplaySettings, ScreenBrightness};
use crate::render::home::build_home_screen;
use crate::render::{FrameBuffer565, Instant, Navigator, RenderCtx};
#[cfg(test)]
use crate::render::Screen;

#[allow(dead_code)] // decode half is consumed by the import plan (pico-link-vu67.3)
mod backup;
pub(crate) mod codec_pref;
#[cfg(test)]
mod backup_fixtures;
mod events;
mod fault;
mod fold;
mod host_op;
mod hw_button;
#[allow(dead_code)] // wired by the host ops (pico-link-vu67.4)
mod import;
mod host_op_backup;
#[cfg(test)]
mod host_op_backup_tests;
mod host_op_radio;
mod inspect;
mod library;
mod model;
mod usb_class;
mod phones;
#[cfg(test)]
mod usb_audio_tests;
#[cfg(test)]
mod help_tests;
pub mod now_playing;
mod radio;
mod radio_actions;
mod reconnect;
mod screen_id;
mod screens;
mod telemetry;
#[cfg(test)]
mod now_playing_tests;
#[cfg(test)]
mod host_op_fixtures;
#[cfg(test)]
mod library_fixtures;
#[cfg(test)]
mod radio_fixtures;
#[cfg(test)]
mod telemetry_fixtures;
mod ui_state;
mod voice;
mod xfade_state;
pub use xfade_state::{XfadeArm, XfadeEnd, XfadeInfo};
#[cfg(test)]
mod mic_boost_tests;
#[cfg(test)]
mod voice_tests;
#[cfg(test)]
mod fallback_tests;

pub use saver_state::SaverStepInterval;
pub use hw_button::{
    ButtonAction, ButtonMap, Gesture, LedBase, LedCue, LED_CUE_ACK_DOUBLE, LED_CUE_ACK_HOLD, LED_CUE_ACK_SINGLE, LED_CUE_NONE,
    LED_CUE_REJECT, LED_CUE_VALUE_BASE, MEDIA_USAGE_PLAY_PAUSE, MEDIA_USAGE_SCAN_NEXT,
};
pub use events::{Command, ConnectFailureReason, ConnectStep, Event, StoreStatus, VolumeSource, VolumeState};
pub use host_op::MAX_OP_STATUS_LEN;
pub use radio::RADIO_SNAPSHOT_MAX_LEN;
pub use telemetry::HOME_SNAPSHOT_LEN;
pub use fault::{FaultEntry, FaultGlyphClass, FaultKey, FaultLog, FaultSeverity, FaultValue};
pub use model::{
    BoardId, BtModel, ConnectAttempt, ConnectInitiator, ConnectOutcome, ConnectOutcomeResult, ConnectedCodec, DeviceAddr, DeviceEntry, LinkState,
    OutLevelSample, PairedDevice, PlatformInfo, ScanOwner, StreamStatus, UsbFormat,
};
pub(crate) use model::{decay_peak, scan_list_view, signal_bar_level, truncate_device_name, MAX_SCAN_LIST_ITEMS};
pub(crate) use radio_actions::{cancel_connect, cancel_scan, connect, disconnect, forget, set_quality, start_scan};
pub use usb_class::{UsbClassStatus, UsbHires};
pub use phones::{PhoneEntry, PhonesState, FORGET_ALL, MAX_PHONES, PHONE_FLAG_CONNECTED};
pub use screen_id::{PickerKind, ScreenId, SettingsPickerKind};
pub(crate) use screens::devices::{build_devices_screen, paired_device_label};
#[cfg(test)]
pub(crate) use screens::devices::DEVICES_TITLE;
pub(crate) use screens::effects::{build_effects_list_screen, resolve_effect_name};
pub(crate) use screens::ldac_quality::LDAC_QUALITY_ADAPTIVE;
pub(crate) use screens::settings::build_settings_screen;
pub(crate) use screens::why_page::build_why_page_screen;
pub use voice::{MicLevelSample, VoiceCodec, VoiceFailure, VoiceState, VoiceUnavailable, VOICE_BACK_GUARD};
pub(crate) use voice::press_voice_button;
pub use ui_state::{AbrFloorState, CushionPolicyState, DisplaySettingsState, HomeFace, WizardPhase};

/// Floor applied to [`Widget::redraw_after`]'s returned [`Duration`]
/// before it is added to `ctx.now()` to produce [`App::next_redraw_at`]
/// (see [`App::render`]). Guards against `Some(Duration::ZERO)` (or any
/// sub-frame duration): unclamped, that would make `next_redraw_at`
/// exactly equal to (or barely past) the instant just rendered, and
/// [`App::tick`]'s due-check uses `>=`, so it would come due on the very
/// next tick with effectively no time elapsed -- forever, reinstating an
/// always-dirty screen that costs the flush-skip and contends with audio
/// over SPI. Not a live bug (no production widget returns a sub-frame
/// duration today) -- a guard against a future one.
///
/// A conservative floor, not a measured frame cadence: `run::run`'s
/// `frame_budget` is a runtime parameter chosen per platform, not a
/// compile-time constant `App` can see. `Duration::from_millis(16)`
/// (~60Hz) is comfortably below any real frame period on this hardware.
///
/// Deliberately *not* gated behind `debug_assert!`: this project's firmware
/// builds `NDEBUG`-on by default, which compiles out `debug_assert!` too --
/// a debug-only guard would protect the host test suite but not the
/// shipped firmware, exactly where this regression is costly. The clamp
/// below is unconditional in every build.
const MIN_REDRAW_DELAY: Duration = Duration::from_millis(16);
/// Shared, interior-mutable handle to the live [`BtModel`]. `App` owns the
/// one `Rc`; screens hold their own clone so they can read live state at
/// render/sync time instead of being rebuilt from a snapshot. `RefCell`,
/// not a plain `Rc<BtModel>`: `App`'s own event-folding methods need to
/// mutate through it. **Borrow rule**: never hold a live `Ref`/`RefMut`
/// across a call back into `App` (e.g. `mark_model_changed`) -- borrow,
/// read/write, drop, *then* call back in, or the `RefCell` panics at
/// runtime. Model writes happen only inside `App::handle_event`'s fold
/// methods, never during `sync`/`render`/`dispatch`, so such a panic would
/// indicate a real bug, not a false positive.
pub(crate) type ModelHandle = Rc<RefCell<BtModel>>;

/// The application core: a [`Navigator`] built once over the devices root
/// screen, the [`BtModel`] that screen (and any future ones) reads to
/// render itself, and the single [`FrameBuffer565`] rendered into.
pub struct App {
    /// The headless board's one button: recognizer, mapping, LED cue, pair flow.
    button: hw_button::HwButton,
    navigator: Navigator,
    framebuffer: FrameBuffer565,
    /// Whether the current screen state has changed since the last
    /// [`App::render`] call. The run loop uses this to skip
    /// `DisplaySurface::flush` on frames where nothing changed.
    dirty: bool,
    /// The live Bluetooth device/link state, folded in from [`Event`]s via
    /// [`App::handle_event`]. Screens are built by *reading* this, not by
    /// owning fragments of it themselves -- see [`BtModel`]'s doc comment.
    /// See [`ModelHandle`]'s doc comment for the borrow rule.
    model: ModelHandle,
    /// C's own clock, threaded through from [`App::tick`] (`pl_ui_tick`'s
    /// `now_us` in the FFI surface). `core` never reads a hardware timer
    /// itself (the platform seam owns that); this is purely the latest
    /// value C has told it.
    now_us: u64,
    /// The COMMITTED USB audio class C last reported (`1` UAC1, `2` UAC2; `0` =
    /// not reported). Bead `pico-link-53wk.3`; feeds backup key 9 only.
    usb_class_committed: u8,
    /// The reverted-USB-class notice is up (or was dismissed) for the current
    /// one-shot result; reset when C reports the result cleared.
    usb_notice_shown: Rc<core::cell::Cell<bool>>,
    /// The phone-pairing modal's answer (bead `pico-link-l838.22.5`): its widget sets it,
    /// `handle_input` turns it into [`App::answer_phone_request`].
    phone_ask_answer: Rc<core::cell::Cell<Option<bool>>>,
    /// When the "Phone allowed" flash is due to go, in `now_us`.
    phone_allowed_until_us: Option<u64>,
    /// Class to request once the running restore has fully landed.
    usb_class_after_restore: Option<u8>,
    /// The 96 kHz toggle to request with it (bead `pico-link-f1rf.16.8`): sent right
    /// after the class so C composes both into one trial.
    usb_hires_after_restore: Option<bool>,
    /// Auto-reconnect retry policy (bead `pico-link-sqht`), see `reconnect.rs`.
    auto_reconnect: reconnect::AutoReconnect,
    /// The next instant, if any, at which some widget on the current
    /// screen says its own appearance would differ purely from elapsed
    /// time -- recomputed by every [`App::render`] call from
    /// [`Navigator::redraw_after`], and consulted by [`App::tick`] to mark
    /// the app dirty exactly when it comes due. `None` means nothing
    /// currently on screen has a time-driven opinion, so `tick` alone will
    /// never mark this app dirty (see the frame-scoped clock ADR's "hacks
    /// to retire" section for why `tick` does not just mark dirty
    /// unconditionally).
    next_redraw_at: Option<Instant>,
    /// Queued by the devices screen's `on_activate_index` closures (see
    /// [`build_devices_screen`]), drained by [`App::poll_command`]. `Rc`+
    /// `RefCell` because the closures live inside the `Navigator`'s screen
    /// stack, with no path back to `App` itself -- this is the shared
    /// mailbox between them.
    commands: Rc<RefCell<VecDeque<Command>>>,
    /// Accumulated knob and d-pad volume change, drained by
    /// [`App::take_volume_step`].
    volume_step_percent: i16,
    volume_hold: volume_hold::VolumeHold,
    /// The volume toast's clock (invisible until the consumers land).
    volume_toast_clock: volume_toast::VolumeToastClock,
    /// The pairing wizard's phase -- shared with whatever
    /// `PairingWizardView` widget instance is currently on the navigator's
    /// stack, the same `Rc<RefCell<_>>`-mailbox shape `commands` uses
    /// above. Two-way: the widget itself mutates this directly for
    /// user-input-driven transitions (pressing A/X), and `App` mutates it
    /// directly from C events (`on_connect_step_changed` and friends) --
    /// either side's write is picked up by the widget's next `render`
    /// because it reads through the same `Rc` rather than a snapshot, so
    /// **no screen replacement is needed** for a phase transition alone --
    /// the wizard screen, once pushed, is never rebuilt or replaced; only
    /// its shared state changes underneath it (the same "long-lived, reads
    /// live state" shape every screen has followed since bead
    /// `pico-link-bgnd`'s M1-M4).
    wizard_phase: Rc<RefCell<WizardPhase>>,
    /// Which of Home's two faces is currently showing -- shared with
    /// whatever `HomeView` widget instance is currently the root screen's
    /// content, the same `Rc<RefCell<_>>`-mailbox shape [`App::wizard_phase`]
    /// uses. Required not because `HomeView` is rebuilt (it isn't -- built
    /// once at [`App::new`] and never again, see `render::home`'s module
    /// doc), but because `App` itself is a genuine *second writer*:
    /// `on_wizard_auto_dismiss` forces the face back to `Status` from a
    /// fold method, with no other path back to the live `HomeView` instance
    /// sitting inside the `Navigator`'s stack -- the same shape
    /// [`App::wizard_phase`] has for its own second-writer fold methods.
    home_face: Rc<RefCell<HomeFace>>,
    /// The screensaver dim/off + timeout setting's shared mailbox -- same
    /// `Rc<RefCell<_>>` shape as `home_face`/`wizard_phase`, for the same
    /// reason (the Settings screen and its pickers are pushed
    /// `Action::PushView` closures with no path back to `App`).
    display_settings: Rc<RefCell<DisplaySettingsState>>,
    /// `true` while the idle now-playing view owns the panel (bead
    /// `pico-link-24wp.23`); set by [`App::set_idle_view`] from
    /// `IdlePolicy::in_view`. [`App::render`] then bypasses the navigator.
    idle_view_active: bool,
    /// The last painted `(static, progress)` keys of the idle view; `None`
    /// forces a full repaint.
    idle_view_keys: Option<crate::render::idle_view::IdleKeys>,
    /// Where a frame's row-finality events go (`None`: nowhere).
    row_sink: Option<alloc::boxed::Box<dyn crate::render::finality::RowSink>>,
    /// Whether the board can hold album art (C: PSRAM up). Off keeps the
    /// idle view on the text layout and the wanted art size at none.
    np_art_capable: bool,
    /// Whether the panel takes 18-bit art next to RGB565 UI. Off (the
    /// default) composes the art into the framebuffer.
    panel_art666: bool,
    /// What lies behind the UI and what the last frame left for the blit-time
    /// compositor; see `backdrop_state.rs`.
    backdrop: backdrop_state::BackdropState,
    /// The Cover transition; see `xfade_state.rs`.
    xfade: xfade_state::XfadeState,
    /// The aurora screensaver's bookkeeping; see `saver_state.rs`.
    saver: saver_state::SaverState,
    /// The global congestion-cushion policy's shared mailbox -- bead
    /// pico-link-8pp1.4 (S3). Same `Rc<RefCell<_>>` shape as
    /// `display_settings` above, for a future Settings row/picker (S4).
    /// See [`CushionPolicyState`]'s doc comment for why it carries only
    /// one flag, not two.
    cushion_policy: Rc<RefCell<CushionPolicyState>>,
    /// The global LDAC Adaptive floor's shared mailbox -- bead
    /// pico-link-d42g.3 (F3). Same `Rc<RefCell<_>>` shape as
    /// `cushion_policy` above, for a future Settings row/picker (F4). See
    /// [`AbrFloorState`]'s doc comment for why it carries only one flag,
    /// not two.
    abr_floor: Rc<RefCell<AbrFloorState>>,
    /// The global DSP effects preset store -- bead `pico-link-ryw.5`,
    /// design sec 2.2/3.1. Populated purely by folding
    /// [`Event::PresetLoaded`]/[`Event::PresetDeleted`] (boot load AND
    /// every [`Command::SavePreset`] echo use the same incremental
    /// [`PresetStore::load`] call -- see [`App::on_preset_loaded`]'s doc
    /// comment for why this bead does not use [`PresetStore::from_loaded`]'s
    /// batch constructor the way a one-shot boot sequence could). No
    /// `save_pending`/`apply_pending` latch shape here, unlike
    /// `cushion_policy`/`abr_floor` above: [`Command::SavePreset`]/
    /// [`Command::DeletePreset`]/[`Command::AssignPreset`] are ordinary
    /// queued [`Command`]s (Andreas's "every value change in the editor
    /// saves immediately" ruling means a future editor screen pushes one
    /// per edit, not a single coalesced latch -- see [`Command::SavePreset`]'s
    /// doc comment).
    ///
    /// `Rc<RefCell<_>>`, not a plain field, as of bead `pico-link-ryw.7`:
    /// the effects list, the device page's `EFFECT` row/picker, and Home's
    /// `FX <name>` line all need to read the live store from inside a
    /// pushed screen's own `Widget::sync`, the same [`ModelHandle`] shape
    /// every other piece of live app state already uses.
    presets: Rc<RefCell<PresetStore>>,
    /// The DSP effects editor's live preview, while an editor screen is
    /// open -- bead `pico-link-ryw.7` review fix, design sec 5.1. `None`
    /// when no editor is open (rule 3: [`App::dsp_program`] resolves the
    /// connected device's assignment, unchanged). `Some((draft, bypassed))`
    /// while an editor is open: rule 1 (not bypassed) previews `draft`
    /// instantly; rule 2 (bypassed, `X`) previews Off. Deliberately
    /// The effect id is carried alongside the draft as of bead
    /// `pico-link-jyhk.18` (design section 8): it is the one path `App`
    /// has to the currently-open device editor's effect id, for the page-0
    /// telemetry append's `device_editor_open`/`device_editor_effect_id`
    /// fields -- `EditorState` itself cannot be read from here (see
    /// below), so this mailbox is already the established "second writer
    /// reaches into `App`'s state" channel and needs no new one.
    /// Deliberately NOT the editor's own currently-assigned preset id in
    /// the sense of "where a save goes" (that's still
    /// `screens::effects::EffectEditorView::editor_preset_id`, which
    /// `App` holds no field for -- see that field's own doc comment) --
    /// it is the SAME id, just also mirrored here because `App` needs to
    /// read it and has no other path to a screen buried in the
    /// `Navigator`'s stack.
    ///
    /// `Option<(u16, Preset, bool)>`, not just `(Preset, bool)`: separate
    /// from the draft this bead's `EditorState` owns inside the pushed
    /// `EffectEditorView` itself -- `EditorState` cannot be read from here
    /// (no path back to a screen buried in the `Navigator`'s stack), so the
    /// editor widget mirrors its own draft into this `App`-owned mailbox on
    /// every change, the same "second writer reaches into a live pushed
    /// screen via a shared mailbox" shape `wizard_phase`/`home_face`
    /// already use -- except here the pushed screen is the writer and
    /// `App` is the reader. Updated independently of the `SavePreset`
    /// round trip: preview must not wait on flash + the `PresetLoaded`
    /// echo (Andreas's 12:48 ruling: "applies to the stream instantly,
    /// independent of the save").
    editor_preview: Rc<RefCell<Option<(u16, Preset, bool)>>>,
    /// In-progress `EQ BEGIN` .. `EQ END` console session (bead
    /// `pico-link-ryw.11`), or `None` between sessions. Plain field, not
    /// `Rc<RefCell<_>>` like `editor_preview`: nothing in the `Navigator`'s
    /// screen stack reads or writes this -- only `ui-ffi`'s
    /// `pl_ui_debug_eq_command` reaches it, directly through `&mut App`.
    eq_import_session: Option<EqApoSession>,
    /// The effects list's one-shot "focus this row" mailbox -- bead
    /// `pico-link-ryw.12.4`, Uma's design (`ryw12-3-ux.md` sec 2): "move
    /// FOCUS to the new/updated row." Same `Rc<RefCell<_>>`-mailbox shape
    /// [`Self::editor_preview`]/[`Self::wizard_phase`] use for the same
    /// "a pushed screen buried in the `Navigator`'s stack has no other
    /// path back from `App`" reason. Set by [`Self::import_preset`] on a
    /// successful import; consumed (and cleared) by
    /// `EffectsListView::sync`'s [`crate::render::FieldList::focus_key`]
    /// call the next time the effects list screen is on top and syncs --
    /// a stale target left behind (the list screen was never open) is
    /// simply never consumed, matching Uma's "anywhere else: nothing on
    /// screen" rule.
    import_focus: Rc<RefCell<Option<ListItemKey>>>,
    /// Whether C's boot-time preset-store high-water mark has arrived yet
    /// (`Event::PresetStoreLoaded`'s `next_id`) -- bead `pico-link-ryw.14`,
    /// Ada's preset-id-allocation contract. `core` now allocates every
    /// preset id itself ([`PresetStore::create`]), so it must not create
    /// ANY preset (New effect, import) before this is `true`, or a fresh id
    /// could alias one C already holds for a deleted-then-reused slot --
    /// with an upsert contract, a collision silently OVERWRITES an existing
    /// stored preset rather than merely refusing, so this gate is not
    /// optional defence-in-depth.
    ///
    /// Starts `false`, on every build alike (no test-only/production-only
    /// split): a real boot genuinely has a window, however narrow, between
    /// [`App::new`] and C's flash read finishing, and a host test that
    /// wants to create/import a preset must push a real
    /// [`Event::PresetStoreLoaded`] first, same as C's own boot sequence
    /// would -- see `test_support::ready_presets`. `Rc<RefCell<_>>`, not a
    /// plain field: the effects list's New-effect row
    /// (`build_effects_list_screen`) reads it from inside a pushed screen,
    /// the same "second reader reaches into `App`'s state via a shared
    /// mailbox" shape [`Self::presets`] itself already uses.
    presets_ready: Rc<RefCell<bool>>,
    /// The debug DSP override a finished `EQ END` session produced, if
    /// any -- [`Self::dsp_program`] returns this AHEAD of the editor
    /// preview and the connected device's assigned preset (bead
    /// description: "returns first"). Non-persisted: cleared by `EQ OFF`
    /// ([`Self::debug_eq_off`]) or a reboot (this field simply doesn't
    /// exist across one). Survives Bluetooth connect/disconnect cycles
    /// untouched -- nothing here folds on any [`Event`].
    debug_dsp_override: Option<EqApoOverride>,
    /// The page-0 Home telemetry snapshot's monotonic `snap_seq` counter
    /// (bead `pico-link-jyhk.3`, "ADA DESIGN" comment on `pico-link-jyhk.1`,
    /// section 3/4). `Cell`, not a plain field behind `&mut self`:
    /// [`Self::telemetry_snapshot`] takes `&self` deliberately (the
    /// design's Rust contract -- "the borrow is read-only... never touches
    /// dirty, damage or idle state" -- reads as *no caller-visible
    /// mutation*, and a private, monotonically-increasing wire counter
    /// with no read-back API is the one piece of state that needs to
    /// change on every poll regardless). Starts at `0`; the wire's own
    /// `0 == not ready` convention is instead realised by C never having
    /// called this function yet (its static reply buffer is zero-
    /// initialised), so the first successful call here already returns
    /// `1`, matching the design's "before the first generation... snap_seq
    /// `0`" note.
    telemetry_snap_seq: core::cell::Cell<u32>,
    /// Per-effect-id "flash truth changed" counter -- bead `pico-link-jyhk.18`,
    /// design section 3 ("`persisted_seq`: per-id u16 in `App`, bumped when
    /// a `PresetLoaded` echo for that id is folded"). Because
    /// [`Self::presets`] only ever changes on a
    /// [`Event::PresetLoaded`]/[`Event::PresetDeleted`] echo (bead
    /// `pico-link-ryw.14`'s "the store only changes on echo" contract), a
    /// bump here means "the flash-backed truth for this id changed since
    /// the caller last saw it" -- exactly the optimistic-concurrency token
    /// [`Command::SavePreset`]/[`Command::DeletePreset`]'s future
    /// `base_seq` check (design section 6) needs. Plain field (not
    /// `Rc<RefCell<_>>`): nothing in the `Navigator`'s screen stack reads
    /// this, only [`Self::library_snapshot`] does, from inside `App`
    /// itself.
    preset_persisted_seq: alloc::collections::BTreeMap<u16, u16>,
    /// [`GET_LIBRARY`](library)'s monotonic `library_rev` counter -- bead
    /// `pico-link-jyhk.18`, design section 3 ("Rust encodes the library and
    /// compares with the last encoding; rev++ only on a byte difference").
    /// `Cell`, for the same "`&self`, no caller-visible mutation" reason
    /// [`Self::telemetry_snap_seq`] is a `Cell` -- see that field's doc
    /// comment.
    library_rev: core::cell::Cell<u16>,
    /// The last [`library::encode_library_snapshot`] output (encoded with a
    /// placeholder `library_rev` of `0`, so a genuine rev-only "no other
    /// byte changed" re-poll never falsely looks like a content change) --
    /// [`Self::library_snapshot`]'s encode-compare state. `RefCell`, not a
    /// plain field behind `&mut self`, for the same `&self`-API reason
    /// [`Self::telemetry_snap_seq`] is a `Cell`: this is genuinely mutated
    /// on every call, but that mutation is invisible to every caller except
    /// [`Self::library_snapshot`] itself.
    library_last_bytes: RefCell<Vec<u8>>,
    /// [`GET_RADIO`](radio)'s monotonic `radio_rev` counter -- design
    /// `.planning/design/2026-09-27-iface6-eq-management-protocol.md` sec
    /// 13.4 ("Rust encodes-compares, rev++ only on a byte difference"),
    /// bead `pico-link-jyhk.27`. `Cell`, for the same "`&self`, no
    /// caller-visible mutation" reason [`Self::library_rev`] is a `Cell` --
    /// see that field's doc comment.
    radio_rev: core::cell::Cell<u16>,
    /// The last [`radio::encode_radio_snapshot`] output (encoded with a
    /// placeholder `radio_rev` of `0`, same reason
    /// [`Self::library_last_bytes`]'s own doc comment gives) --
    /// [`Self::radio_snapshot`]'s encode-compare state.
    radio_last_bytes: RefCell<Vec<u8>>,
    /// The web companion's live host preview, while a `HOST_OP` `PREVIEW`
    /// is active and hasn't been ended (`PREVIEW_END`, or C's 2s lease
    /// timeout via [`Self::host_preview_end`]) -- bead `pico-link-jyhk.19`,
    /// design section 4/7. `Some((effect_id, preset, bypass))`: `effect_id`
    /// is carried for [`Self::telemetry_snapshot`]'s
    /// `host_preview_active`/informational purposes only (`0` means an
    /// unsaved draft, design section 4's `PREVIEW` body doc) -- resolution
    /// in [`Self::dsp_program`] uses `preset`/`bypass` exactly like
    /// [`Self::editor_preview`]'s own `(id, draft, bypassed)` shape, one
    /// precedence tier below it (design section 7: "debug override >
    /// device editor preview > host preview > connected device's
    /// assignment"). Plain field, not `Rc<RefCell<_>>` like
    /// [`Self::editor_preview`]: nothing in the `Navigator`'s screen stack
    /// reads or writes this -- only `ui-ffi`'s `pl_ui_host_op`/
    /// `pl_ui_host_preview_end` reach it, directly through `&mut App`, the
    /// same shape [`Self::eq_import_session`] already uses for its own
    /// FFI-only mailbox.
    host_preview: Option<(u16, Preset, bool)>,
    /// The last [`host_op::HostOpStatus`] [`Self::host_op`] produced, for
    /// [`Self::host_op_status`] (`GET_OP_STATUS`) to encode on every poll --
    /// bead `pico-link-jyhk.19`, design section 4. Starts at
    /// [`host_op::HostOpStatus::default`]'s all-zero `state == 0` ("none"),
    /// exactly matching a real boot that has never received a `HOST_OP` yet.
    host_op_status: host_op::HostOpStatus,
    /// Backup/restore session (ops 14..20), `pico-link-vu67.4`.
    restore: host_op_backup::RestoreState,
    /// The image the last `BACKUP_PREPARE` published, for C to copy.
    backup_published: host_op_backup::BackupPublished,
}

impl App {
    /// Builds the app, rendering into a `width`x`height` framebuffer.
    /// `width`/`height` should match whatever the platform's
    /// `DisplaySurface` actually presents — the core has no way to
    /// discover this itself, so callers (each run mode's `main.rs`) pass
    /// in whatever their concrete surface is sized for.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let commands = Rc::new(RefCell::new(VecDeque::new()));
        let wizard_phase = Rc::new(RefCell::new(WizardPhase::default()));
        let home_face = Rc::new(RefCell::new(HomeFace::default()));
        let display_settings = Rc::new(RefCell::new(DisplaySettingsState::default()));
        let cushion_policy = Rc::new(RefCell::new(CushionPolicyState::default()));
        let abr_floor = Rc::new(RefCell::new(AbrFloorState::default()));
        let model: ModelHandle = Rc::new(RefCell::new(BtModel { phone_control: true, ..BtModel::default() }));
        let presets = Rc::new(RefCell::new(PresetStore::new()));
        let editor_preset_id = Rc::new(RefCell::new(None));
        let editor_preview = Rc::new(RefCell::new(None));
        let import_focus = Rc::new(RefCell::new(None));
        // Starts `false` -- see this field's own doc comment for why.
        let presets_ready = Rc::new(RefCell::new(false));
        let navigator = Navigator::new(build_home_screen(
            &model,
            &home_face,
            &commands,
            &wizard_phase,
            Instant::from_micros(0),
            &display_settings,
            &cushion_policy,
            &abr_floor,
            &presets,
            &editor_preset_id,
            &editor_preview,
            &import_focus,
            &presets_ready,
        ));
        Self {
            navigator,
            framebuffer: FrameBuffer565::new(width, height),
            dirty: true,
            model,
            now_us: 0,
            usb_class_committed: 0,
            usb_notice_shown: Rc::new(core::cell::Cell::new(false)),
            phone_ask_answer: Rc::new(core::cell::Cell::new(None)),
            phone_allowed_until_us: None,
            usb_class_after_restore: None,
            usb_hires_after_restore: None,
            saver: saver_state::SaverState::new(),
            auto_reconnect: reconnect::AutoReconnect::default(),
            next_redraw_at: None,
            commands,
            volume_step_percent: 0,
            volume_hold: volume_hold::VolumeHold::default(),
            volume_toast_clock: volume_toast::VolumeToastClock::default(),
            wizard_phase,
            home_face,
            display_settings,
            idle_view_active: false,
            idle_view_keys: None,
            row_sink: None,
            np_art_capable: false,
            panel_art666: false,
            backdrop: backdrop_state::BackdropState::new(),
            xfade: xfade_state::XfadeState::new(),
            cushion_policy,
            abr_floor,
            presets,
            editor_preview,
            eq_import_session: None,
            debug_dsp_override: None,
            import_focus,
            presets_ready,
            telemetry_snap_seq: core::cell::Cell::new(0),
            preset_persisted_seq: alloc::collections::BTreeMap::new(),
            library_rev: core::cell::Cell::new(0),
            library_last_bytes: RefCell::new(Vec::new()),
            radio_rev: core::cell::Cell::new(0),
            radio_last_bytes: RefCell::new(Vec::new()),
            host_preview: None,
            button: hw_button::HwButton::default(),
            host_op_status: host_op::HostOpStatus::default(),
            restore: host_op_backup::RestoreState::default(),
            backup_published: host_op_backup::BackupPublished::default(),
        }
        // `editor_preset_id` is not stored on `Self` -- see its local
        // binding above. `App` never reads it back after construction
        // (bead `pico-link-ryw.14` removed the one call site that used to,
        // `on_preset_loaded`'s echo-adoption block); the `Rc` stays alive
        // for the app's lifetime purely because `HomeView` (built once,
        // never rebuilt) holds its own clone in the Effects-row activation
        // closure, the same way every other per-screen mailbox here does.
    }


    /// The live screensaver dim/off + timeout setting.
    #[must_use]
    pub fn display_settings(&self) -> DisplaySettings {
        self.display_settings.borrow().current
    }

    /// Seeds the live setting (e.g. from `Event::DisplaySettingsLoaded`, or
    /// the emulator's own `DisplaySettings::load` at startup) -- sets
    /// `current` and marks it pending *application* to the live
    /// `IdlePolicy`, but deliberately does NOT mark it pending *save*:
    /// seeding is "here is what's already stored/defaulted," not a user
    /// edit, and re-saving a value that was just loaded would be a
    /// pointless (if harmless) write on every boot. No stack refresh to
    /// mark either (bead `pico-link-bgnd` M3): the Settings screen/pickers
    /// read this same `Rc<RefCell<_>>` handle live via `Widget::sync`.
    pub fn set_display_settings(&mut self, settings: DisplaySettings) {
        let mut state = self.display_settings.borrow_mut();
        state.current = settings;
        state.apply_pending = true;
    }

    /// Drains the "apply to `IdlePolicy`" latch -- `Some` at most once per
    /// change, consumed by `crate::run::Runner::step`/`ui-ffi`'s
    /// `pl_ui_tick`. `pub`, not `pub(crate)`, because `ui-ffi` is a
    /// separate crate that needs this exact seam -- see
    /// `crate::run::Runner::step`'s own doc comment for the shape both
    /// callers share (design D9).
    pub fn take_display_settings_to_apply(&mut self) -> Option<DisplaySettings> {
        let mut state = self.display_settings.borrow_mut();
        if state.apply_pending {
            state.apply_pending = false;
            Some(state.current)
        } else {
            None
        }
    }

    /// Drains the "persist" latch -- `Some` at most once per user pick,
    /// consumed by `crate::run::Runner::step`'s `Storage` adapter / `ui-
    /// ffi`'s `pl_ui_poll_command`. `pub` for the same cross-crate reason
    /// as [`App::take_display_settings_to_apply`].
    pub fn take_display_settings_to_save(&mut self) -> Option<DisplaySettings> {
        let mut state = self.display_settings.borrow_mut();
        if state.save_pending {
            state.save_pending = false;
            Some(state.current)
        } else {
            None
        }
    }

    /// The live NOW PLAYING settings group (bead `pico-link-24wp.23`).
    #[must_use]
    pub fn now_playing_settings(&self) -> crate::np_settings::NowPlayingSettings {
        self.display_settings.borrow().np
    }

    /// Seeds the NOW PLAYING settings from the boot load (never marks a
    /// save, same discipline as [`App::set_display_settings`]).
    pub fn set_now_playing_settings(&mut self, settings: crate::np_settings::NowPlayingSettings) {
        self.display_settings.borrow_mut().np = settings;
        self.mark_model_changed();
    }

    /// Test seam: what a Settings pick does (set + stage a save).
    #[doc(hidden)]
    pub fn request_now_playing_settings_for_test(&mut self, settings: crate::np_settings::NowPlayingSettings) {
        let mut state = self.display_settings.borrow_mut();
        state.np = settings;
        state.np_save_pending = true;
    }

    /// Drains the NOW PLAYING "persist" latch -- `Some` at most once per
    /// user pick, consumed by `ui-ffi`'s `pl_ui_poll_command` and the
    /// emulator's storage adapter. A user-initiated write: never deferred.
    pub fn take_now_playing_settings_to_save(&mut self) -> Option<crate::np_settings::NowPlayingSettings> {
        let mut state = self.display_settings.borrow_mut();
        if state.np_save_pending {
            state.np_save_pending = false;
            Some(state.np)
        } else {
            None
        }
    }

    /// Bead `pico-link-pq40`: whether the RAM-only Debug "Buffered frame"
    /// toggle is on. Always false unless [`Self::set_debug_buffered_available`].
    #[must_use]
    pub fn debug_buffered(&self) -> bool {
        let s = self.display_settings.borrow();
        s.debug_buffered_available && s.debug_buffered
    }

    /// Declares that the firmware can buffer frames (compiled in); until
    /// then the Debug row is inert and reads `n/a`.
    pub fn set_debug_buffered_available(&mut self, available: bool) {
        let mut s = self.display_settings.borrow_mut();
        s.debug_buffered_available = available;
        if !available {
            s.debug_buffered = false;
        }
    }

    /// The saved global screen brightness (bead `pico-link-3eic`).
    #[must_use]
    pub fn screen_brightness(&self) -> ScreenBrightness {
        self.display_settings.borrow().brightness
    }

    /// The brightness to drive the backlight with: the highlighted option
    /// while the Brightness picker is on top (live preview), otherwise the
    /// saved one. Derived from the navigator, so leaving the picker by any
    /// route ends the preview.
    #[must_use]
    pub fn effective_screen_brightness(&self) -> ScreenBrightness {
        let screen = self.navigator.current();
        if screen.id() == Some(ScreenId::SettingsPicker(SettingsPickerKind::Brightness)) {
            if let Some(percent) = screen.selected_key().and_then(|k| u8::try_from(k.as_u64()).ok()) {
                return ScreenBrightness::from_wire(percent);
            }
        }
        self.screen_brightness()
    }

    /// The level highlighted in the VIEW BRIGHT picker while it is on top.
    #[must_use]
    pub fn view_bright_preview(&self) -> Option<crate::np_settings::ViewBright> {
        let screen = self.navigator.current();
        if screen.id() != Some(ScreenId::SettingsPicker(SettingsPickerKind::ViewBright)) {
            return None;
        }
        u8::try_from(screen.selected_key()?.as_u64()).ok().and_then(crate::np_settings::ViewBright::from_percent)
    }

    /// The saver brightness highlighted in the SCREENSAVER page's Brightness
    /// picker while it is on top (`Auto` included; the consumer resolves it
    /// against the current type).
    #[must_use]
    pub fn saver_bright_preview(&self) -> Option<crate::power::SaverBright> {
        let screen = self.navigator.current();
        if screen.id() != Some(ScreenId::SettingsPicker(SettingsPickerKind::SaverBright)) {
            return None;
        }
        Some(crate::power::SaverBright::from_wire(u8::try_from(screen.selected_key()?.as_u64()).ok()?))
    }

    /// Seeds the brightness from the boot load; never marks a save.
    pub fn set_screen_brightness(&mut self, brightness: ScreenBrightness) {
        self.display_settings.borrow_mut().brightness = brightness;
        self.mark_model_changed();
    }

    /// A user change from outside the picker (web companion, restore): set
    /// and stage a save.
    pub(crate) fn request_screen_brightness(&mut self, brightness: ScreenBrightness) {
        {
            let mut state = self.display_settings.borrow_mut();
            state.brightness = brightness;
            state.brightness_save_pending = true;
        }
        self.mark_model_changed();
    }

    /// Seeds "Audio warnings" from the boot load; never marks a save.
    pub fn set_audio_warnings(&mut self, on: bool) {
        self.model.borrow_mut().audio_warnings = on;
        self.mark_model_changed();
    }

    /// A user change from outside the Settings row (restore): set and stage a
    /// save.
    pub(crate) fn request_audio_warnings(&mut self, on: bool) {
        {
            let mut model = self.model.borrow_mut();
            model.audio_warnings = on;
            model.audio_warnings_save_pending = true;
        }
        self.mark_model_changed();
    }

    /// Drains the "Audio warnings" persist latch -- `Some` at most once per
    /// change.
    pub fn take_audio_warnings_to_save(&mut self) -> Option<bool> {
        let mut model = self.model.borrow_mut();
        core::mem::take(&mut model.audio_warnings_save_pending).then_some(model.audio_warnings)
    }

    /// Seeds "Hide USB audio" from the boot load; never marks a save.
    pub fn set_usb_hide(&mut self, on: bool) {
        self.model.borrow_mut().usb_hide = on;
        self.mark_model_changed();
    }

    /// A change from outside the Settings row (HOST_OP 30, restore): set it and
    /// queue the apply-and-persist command. An unchanged value queues nothing.
    pub(crate) fn request_usb_hide(&mut self, on: bool) {
        {
            let mut model = self.model.borrow_mut();
            if model.usb_hide == on {
                return;
            }
            model.usb_hide = on;
            model.usb_hide_save_pending = true;
        }
        self.mark_model_changed();
    }

    /// Seeds "Phone control" from the boot load; never queues a command.
    pub fn set_phone_control(&mut self, on: bool) {
        self.model.borrow_mut().phone_control = on;
        self.mark_model_changed();
    }

    /// A change from outside C's boot load (HOST_OP 31, restore, the Settings
    /// row): set it and queue `Command::SetPhoneControl` (C persists and
    /// applies). An unchanged value queues nothing.
    pub(crate) fn request_phone_control(&mut self, on: bool) {
        {
            let mut model = self.model.borrow_mut();
            if model.phone_control == on {
                return;
            }
            model.phone_control = on;
        }
        self.commands.borrow_mut().push_back(Command::SetPhoneControl { on });
        self.mark_model_changed();
    }

    /// Drains the "Hide USB audio" latch -- `Some` at most once per change.
    pub fn take_usb_hide_to_save(&mut self) -> Option<bool> {
        let mut model = self.model.borrow_mut();
        core::mem::take(&mut model.usb_hide_save_pending).then_some(model.usb_hide)
    }

    /// Drains the brightness "persist" latch -- `Some` at most once per change.
    pub fn take_screen_brightness_to_save(&mut self) -> Option<ScreenBrightness> {
        let mut state = self.display_settings.borrow_mut();
        if state.brightness_save_pending {
            state.brightness_save_pending = false;
            Some(state.brightness)
        } else {
            None
        }
    }

    /// The live global congestion-cushion policy -- bead pico-link-8pp1.4
    /// (S3). For a future Settings row/picker (S4) to read.
    #[must_use]
    pub fn cushion_policy(&self) -> CushionPolicy {
        self.cushion_policy.borrow().current
    }

    /// Seeds the live policy (from `Event::CushionPolicyLoaded`, C's
    /// `PL:S:1` boot load) -- sets `current` but deliberately does NOT
    /// mark it pending *save*: seeding is "here is what's already
    /// stored/defaulted," not a user edit, same discipline
    /// [`App::set_display_settings`] uses for its own seed.
    pub fn set_cushion_policy(&mut self, policy: CushionPolicy) {
        self.cushion_policy.borrow_mut().current = policy;
    }

    /// User-initiated pick (a future Settings picker, S4): sets `current`
    /// AND marks it pending *save* -- unlike
    /// [`App::set_display_settings`]/[`App::take_display_settings_to_apply`]'s
    /// pair, there is no "apply" latch here (see [`CushionPolicyState`]'s
    /// doc comment for why).
    pub fn request_cushion_policy(&mut self, policy: CushionPolicy) {
        let mut state = self.cushion_policy.borrow_mut();
        state.current = policy;
        state.save_pending = true;
    }

    /// Drains the "persist" latch -- `Some` at most once per user pick,
    /// consumed by `ui-ffi`'s `pl_ui_poll_command` (design D9, same shape
    /// [`App::take_display_settings_to_save`] uses).
    pub fn take_cushion_policy_to_save(&mut self) -> Option<CushionPolicy> {
        let mut state = self.cushion_policy.borrow_mut();
        if state.save_pending {
            state.save_pending = false;
            Some(state.current)
        } else {
            None
        }
    }

    /// The live global LDAC Adaptive floor -- bead pico-link-d42g.3 (F3).
    /// For a future Settings row/picker (F4) to read.
    #[must_use]
    pub fn abr_floor(&self) -> AbrFloor {
        self.abr_floor.borrow().current
    }

    /// Seeds the live floor (from `Event::AbrFloorLoaded`, C's `PL:S:2`
    /// boot load) -- sets `current` but deliberately does NOT mark it
    /// pending *save*: seeding is "here is what's already
    /// stored/defaulted," not a user edit, same discipline
    /// [`App::set_cushion_policy`] uses for its own seed.
    pub fn set_abr_floor(&mut self, floor: AbrFloor) {
        self.abr_floor.borrow_mut().current = floor;
    }

    /// User-initiated pick (a future Settings picker, F4): sets `current`
    /// AND marks it pending *save* -- same "no separate apply latch" shape
    /// as [`App::request_cushion_policy`], since `core` has nothing of its
    /// own to apply this to (C applies it live via
    /// `pl_codec_ldac_set_floor`).
    pub fn request_abr_floor(&mut self, floor: AbrFloor) {
        let mut state = self.abr_floor.borrow_mut();
        state.current = floor;
        state.save_pending = true;
    }

    /// Drains the "persist" latch -- `Some` at most once per user pick,
    /// consumed by `ui-ffi`'s `pl_ui_poll_command` (design D9, same shape
    /// [`App::take_cushion_policy_to_save`] uses).
    pub fn take_abr_floor_to_save(&mut self) -> Option<AbrFloor> {
        let mut state = self.abr_floor.borrow_mut();
        if state.save_pending {
            state.save_pending = false;
            Some(state.current)
        } else {
            None
        }
    }

    /// The DSP program the connected device's assigned preset compiles to
    /// at `fs_hz` -- bead `pico-link-ryw.5`, design sec 3.1's "active-preset
    /// resolution (connected device's `preset_id`, else Off)". `ui-ffi`'s
    /// pull API (`pl_ui_take_dsp_program`) calls this once per superloop
    /// iteration and hands the result to C over the FFI boundary; `core`
    /// never submits it itself (no Bluetooth/DSP engine of its own to
    /// submit to).
    ///
    /// Resolution order: no connected device, OR a connected device whose
    /// `preset_id` is [`crate::dsp::store::NO_PRESET_ID`]/dangling, both
    /// produce [`Program::off`] (Andreas's ruling: new/unassigned devices
    /// get Off) -- `core` never distinguishes "never assigned" from
    /// "assigned to a since-deleted preset," same as
    /// [`crate::dsp::PresetStore::resolve`]'s own doc comment.
    ///
    /// Bead `pico-link-ryw.11` adds a debug override AHEAD of everything
    /// below: if `EQ END` has produced an [`EqApoOverride`] (and it
    /// hasn't since been cleared by `EQ OFF`/reboot), it wins
    /// unconditionally -- even over an open DSP effects editor's live
    /// preview. It is checked first and returned early, same "checked
    /// first, returned early" shape the editor-preview paragraph below
    /// already documents for its own precedence over the connected
    /// device's stored assignment.
    ///
    /// design sec 5.1 overrides this whole resolution while a DSP effects
    /// editor is open (bead `pico-link-ryw.7`, review fix): rule 1 (not
    /// bypassed) previews [`App::editor_preview`]'s draft; rule 2
    /// (bypassed) previews Off; only rule 3 (no editor open) falls through
    /// to the connected-device resolution below. Checked first and
    /// returned early -- the editor's preview always wins over the
    /// connected device's stored assignment while open, independent of
    /// whether the draft has been saved yet.
    ///
    /// Bead `pico-link-jyhk.19` (design section 7) inserts one more tier
    /// between the device editor's preview and the connected device's
    /// assignment -- the full order is now "debug override, then device
    /// editor preview, then host preview, then the connected device's
    /// assignment" -- [`App::host_preview`], same `(preset, bypassed)`
    /// resolution [`App::editor_preview`] uses one tier up, checked first
    /// and returned early for the same reason.
    #[must_use]
    pub fn dsp_program(&self, fs_hz: u32) -> Program {
        if let Some(over) = self.debug_dsp_override.as_ref() {
            return over.to_program(fs_hz);
        }
        if let Some((_id, draft, bypassed)) = self.editor_preview.borrow().as_ref() {
            return if *bypassed { Program::off(fs_hz) } else { Program::from_preset(draft, fs_hz) };
        }
        if let Some((_id, draft, bypassed)) = self.host_preview.as_ref() {
            return if *bypassed { Program::off(fs_hz) } else { Program::from_preset(draft, fs_hz) };
        }
        let model = self.model.borrow();
        let presets = self.presets.borrow();
        let preset = model
            .connected_addr
            .and_then(|addr| model.paired.iter().find(|d| d.addr == addr))
            .and_then(|device| presets.resolve(device.preset_id));
        match preset {
            Some(preset) => Program::from_preset(preset, fs_hz),
            None => Program::off(fs_hz),
        }
    }

    /// The mic boost in force, resolved in [`Self::dsp_program`]'s order
    /// (editor preview, host preview, the connected device's assignment)
    /// except that bypass is ignored: X-bypass compares playback only. The
    /// debug override yields Off.
    #[must_use]
    pub fn mic_boost(&self) -> MicBoost {
        if self.debug_dsp_override.is_some() {
            return MicBoost::Off;
        }
        if let Some((_id, draft, _bypassed)) = self.editor_preview.borrow().as_ref() {
            return draft.mic_boost;
        }
        if let Some((_id, draft, _bypassed)) = self.host_preview.as_ref() {
            return draft.mic_boost;
        }
        let model = self.model.borrow();
        let presets = self.presets.borrow();
        model
            .connected_addr
            .and_then(|addr| model.paired.iter().find(|d| d.addr == addr))
            .and_then(|device| presets.resolve(device.preset_id))
            .map_or(MicBoost::Off, |preset| preset.mic_boost)
    }

    /// Encodes the page-0 Home telemetry snapshot for the web companion's
    /// `GET_TELEMETRY` poll (bead `pico-link-jyhk.3`, "ADA DESIGN" comment
    /// on `pico-link-jyhk.1`, sections 3-4; wire layout owned by
    /// [`telemetry::encode_home_snapshot`]). `page` selects which payload
    /// to build; only [`telemetry::TELEMETRY_PAGE_HOME`] (`0`) exists
    /// today (the design's "F3 diagnostics becomes page 1" note is a
    /// future payload, not yet built).
    ///
    /// Writes into `buf` and returns the number of bytes written -- always
    /// [`telemetry::HOME_SNAPSHOT_LEN`] on a successful page-0 encode.
    /// Returns `0` (and never partially writes `buf`) if `page` is
    /// unsupported or `buf` is too small to hold the whole snapshot; the
    /// caller (`ui-ffi`'s `pl_ui_telemetry`) treats `0` as "don't publish
    /// this poll," matching the design's C-side "not ready" handling.
    ///
    /// Takes `&self`, not `&mut self`: the design's Rust contract requires
    /// "the borrow is read-only... never touches dirty, damage or idle
    /// state." [`Self::telemetry_snap_seq`] is the one piece of state this
    /// call advances regardless, via a `Cell` -- see that field's doc
    /// comment for why an internal wire counter with no read-back API
    /// doesn't count as caller-visible mutation.
    #[must_use]
    pub fn telemetry_snapshot(&self, page: u8, buf: &mut [u8]) -> usize {
        if page != telemetry::TELEMETRY_PAGE_HOME {
            return 0;
        }
        if buf.len() < telemetry::HOME_SNAPSHOT_LEN {
            return 0;
        }

        // `0` is reserved for "not ready" (this field's doc comment); skip
        // it on the vanishingly unlikely `u32` wraparound rather than let
        // one poll in 2^32 read back as not-ready.
        let mut seq = self.telemetry_snap_seq.get().wrapping_add(1);
        if seq == 0 {
            seq = 1;
        }
        self.telemetry_snap_seq.set(seq);

        // Design section 8: "library generation ... BEFORE the telemetry
        // step so page 0 carries the fresh rev" -- `current_library_rev`
        // does that refresh itself (it's the same encode-compare
        // `Self::library_snapshot` runs), so this call alone satisfies the
        // ordering rule regardless of whether a `GET_LIBRARY` request has
        // arrived this poll.
        let library_rev = self.current_library_rev();
        // Design sec 13.4's own append-ordering rule, mirroring
        // `current_library_rev`'s comment just above: refresh the radio
        // rev before building page 0 so it always carries a fresh value.
        let radio_rev = self.current_radio_rev();
        let editor = self.editor_preview.borrow();
        let extras = telemetry::HomeSnapshotExtras {
            library_rev,
            radio_rev,
            // Bead `pico-link-jyhk.19` (Task 2, HOST_OP/PREVIEW).
            host_preview_active: self.host_preview.is_some(),
            device_editor_open: editor.is_some(),
            device_editor_effect_id: editor.as_ref().map_or(0, |(id, _, _)| *id),
            presets_ready: *self.presets_ready.borrow(),
            // `BtModel` has no fallback concept yet (design section 8:
            // "the byte ships as 0 and must be sourced from `BtModel` when
            // that exists, never from C statics").
            codec_fallback_reason: 0,
        };
        drop(editor);

        let now = Instant::from_micros(self.now_us);
        let model = self.model.borrow();
        let presets = self.presets.borrow();
        let bytes = telemetry::encode_home_snapshot(&model, &presets, now, seq, &extras);
        buf[..bytes.len()].copy_from_slice(&bytes);
        bytes.len()
    }

    /// Encodes the `GET_LIBRARY` snapshot (bead `pico-link-jyhk.18`, "ADA
    /// DESIGN" comment on `pico-link-jyhk.17`, section 3; wire layout owned
    /// by [`library::encode_library_snapshot`]) into `buf`. Returns the
    /// number of bytes written, or `0` (never a partial write) if `buf` is
    /// too small to hold the whole snapshot -- the same "`0` means don't
    /// publish this poll" contract [`Self::telemetry_snapshot`] uses.
    ///
    /// Takes `&self`, same "read-only from the caller's point of view"
    /// contract [`Self::telemetry_snapshot`] documents:
    /// [`Self::library_rev`]/[`Self::library_last_bytes`] are the internal
    /// state this call advances, via the same `Cell`/`RefCell`-behind-`&self`
    /// shape [`Self::telemetry_snap_seq`] already uses.
    #[must_use]
    pub fn library_snapshot(&self, buf: &mut [u8]) -> usize {
        let mut bytes = self.library_body_at_rev_0();

        let rev = self.refresh_library_rev(&bytes);
        bytes[library::OFF_LIBRARY_REV..library::OFF_LIBRARY_REV + 2].copy_from_slice(&rev.to_le_bytes());

        if bytes.len() > buf.len() {
            return 0;
        }
        buf[..bytes.len()].copy_from_slice(&bytes);
        bytes.len()
    }

    /// Encodes the device-state export image (`pico-link-vu67.2`, design
    /// `2026-12-06-device-state-export-import.md` sec 4/5.1) from the live
    /// model. Read-only. `None` (NOT_READY) until both the device store
    /// ([`Event::StoreLoaded`]) and the preset store
    /// ([`Event::PresetStoreLoaded`]) have folded, because an export from a
    /// half-loaded model would silently omit devices or effects.
    #[must_use]
    pub fn export_backup(&self) -> Option<alloc::vec::Vec<u8>> {
        let model = self.model.borrow();
        let presets = self.presets.borrow();
        if model.store_status.is_none() || !*self.presets_ready.borrow() {
            return None;
        }
        Some(backup::encode_backup(&backup::BackupSource {
            platform: model.platform,
            display: self.display_settings.borrow().current,
            cushion: self.cushion_policy.borrow().current,
            abr_floor: self.abr_floor.borrow().current,
            np: self.display_settings.borrow().np,
            brightness: self.screen_brightness(),
            audio_warnings: self.model.borrow().audio_warnings,
            usb_hide: self.model.borrow().usb_hide,
            phone_control: self.model.borrow().phone_control,
            button_map: self.button_map(),
            usb_class: self.usb_class_committed,
            usb_hires: model.usb_class.hires.on,
            presets: &presets,
            paired: &model.paired,
        }))
    }

    /// Encodes the library at the placeholder `library_rev` of `0` (so a
    /// change to the rev field itself can never look like a content
    /// change), runs it through [`Self::refresh_library_rev`], and returns
    /// the up-to-date rev -- the read used by [`Self::telemetry_snapshot`]'s
    /// page-0 append (design section 8), which needs the fresh rev but not
    /// the library body itself.
    fn current_library_rev(&self) -> u16 {
        self.refresh_library_rev(&self.library_body_at_rev_0())
    }

    /// The `GET_LIBRARY` bytes at placeholder rev 0, including the global
    /// brightness byte and both tails, so a change to any of them bumps
    /// `library_rev`.
    fn library_body_at_rev_0(&self) -> Vec<u8> {
        let presets = self.presets.borrow();
        let model = self.model.borrow();
        let presets_ready = *self.presets_ready.borrow();
        let mut bytes = library::encode_library_snapshot(&presets, &model.paired, model.connected_addr, presets_ready, &self.preset_persisted_seq, 0);
        bytes[library::OFF_BRIGHTNESS] = self.screen_brightness().to_wire();
        library::append_button_map(&mut bytes, self.button_map().to_wire());
        library::append_settings_tail(&mut bytes, self.cushion_policy(), self.abr_floor(), &model.paired, &model.ldac_seen, &model.ldac_96k_seen);
        if let Some(phones) = &model.phones {
            phones::append_phones_tail(&mut bytes, phones);
        }
        bytes
    }

    /// The encode-compare half of [`Self::library_snapshot`]'s rev logic
    /// (design section 3: "rev++ only on a byte difference"). `body_at_rev_0`
    /// must be [`library::encode_library_snapshot`]'s output encoded with
    /// `library_rev` `0` -- comparing at a fixed placeholder rev means a
    /// caller can run this as often as it likes (e.g. once per
    /// [`Self::telemetry_snapshot`] poll AND once per actual
    /// [`Self::library_snapshot`] call) without a rev-only difference ever
    /// looking like real content changed.
    fn refresh_library_rev(&self, body_at_rev_0: &[u8]) -> u16 {
        let mut last = self.library_last_bytes.borrow_mut();
        if last.as_slice() != body_at_rev_0 {
            // `0` is not reserved for "not ready" the way
            // `telemetry_snap_seq` is (`GET_LIBRARY` is always a full,
            // meaningful read, never a "not ready yet" poll) -- but
            // `.max(1)` keeps the counter off `0` regardless, so a future
            // wire consumer can safely treat `0` as "never yet encoded"
            // without this module promising it either way.
            let next = self.library_rev.get().wrapping_add(1).max(1);
            self.library_rev.set(next);
            *last = body_at_rev_0.to_vec();
        }
        self.library_rev.get()
    }

    /// Whether the pairing wizard is currently the top of the
    /// [`Navigator`]'s stack -- design sec 13.5's "device wizard open is a
    /// navigator query" ([`ScreenId::PairingWizard`], `render::wizard`'s
    /// `build_wizard_screen`). Used by [`Self::radio_snapshot`]'s
    /// `device_wizard_open` flag (design sec 13.7: "device wizard open ...
    /// every radio op returns `DEVICE_BUSY`") -- same `id_at(depth - 1)`
    /// shape [`Self::prune_stack`] already uses to read the stack's top id.
    #[must_use]
    fn device_wizard_open(&self) -> bool {
        let depth = self.navigator.depth();
        depth > 0 && self.navigator.id_at(depth - 1) == Some(ScreenId::PairingWizard)
    }

    /// Encodes the `GET_RADIO` snapshot (design sec 13.4, bead
    /// `pico-link-jyhk.27`; wire layout owned by
    /// [`radio::encode_radio_snapshot`]) into `buf`. Returns the number of
    /// bytes written, or `0` (never a partial write) if `buf` is too small
    /// to hold the whole snapshot -- the same "`0` means don't publish this
    /// poll" contract [`Self::library_snapshot`]/[`Self::telemetry_snapshot`]
    /// use.
    ///
    /// Takes `&self`, same "read-only from the caller's point of view"
    /// contract those two methods document: [`Self::radio_rev`]/
    /// [`Self::radio_last_bytes`] are the internal state this call
    /// advances, via the same `Cell`/`RefCell`-behind-`&self` shape.
    #[must_use]
    pub fn radio_snapshot(&self, buf: &mut [u8]) -> usize {
        let model = self.model.borrow();
        let device_wizard_open = self.device_wizard_open();
        let mut bytes = radio::encode_radio_snapshot(&model, device_wizard_open, 0);
        drop(model);

        let rev = self.refresh_radio_rev(&bytes);
        bytes[radio::OFF_RADIO_REV..radio::OFF_RADIO_REV + 2].copy_from_slice(&rev.to_le_bytes());

        if bytes.len() > buf.len() {
            return 0;
        }
        buf[..bytes.len()].copy_from_slice(&bytes);
        bytes.len()
    }

    /// Encodes the radio snapshot at the placeholder `radio_rev` of `0`,
    /// runs it through [`Self::refresh_radio_rev`], and returns the
    /// up-to-date rev -- the read [`Self::telemetry_snapshot`]'s page-0
    /// append uses (design sec 13.4: "Telemetry page 0 appends `radio_rev`
    /// ... the page polls at 30 Hz already, so it sees any change within
    /// ~33 ms"), same shape [`Self::current_library_rev`] uses for its own
    /// append.
    fn current_radio_rev(&self) -> u16 {
        let model = self.model.borrow();
        let device_wizard_open = self.device_wizard_open();
        let bytes = radio::encode_radio_snapshot(&model, device_wizard_open, 0);
        drop(model);
        self.refresh_radio_rev(&bytes)
    }

    /// The encode-compare half of [`Self::radio_snapshot`]'s rev logic --
    /// same shape and same "compare at a fixed placeholder rev" reasoning
    /// as [`Self::refresh_library_rev`]'s doc comment.
    fn refresh_radio_rev(&self, body_at_rev_0: &[u8]) -> u16 {
        let mut last = self.radio_last_bytes.borrow_mut();
        if last.as_slice() != body_at_rev_0 {
            let next = self.radio_rev.get().wrapping_add(1).max(1);
            self.radio_rev.set(next);
            *last = body_at_rev_0.to_vec();
        }
        self.radio_rev.get()
    }

    /// `EQ BEGIN`: starts a fresh [`EqApoSession`], discarding any
    /// in-progress (never-`END`ed) one. Does NOT touch
    /// [`Self::debug_dsp_override`] -- the previously loaded override (if
    /// any) keeps playing until this new session successfully reaches
    /// `EQ END` (or `EQ OFF` clears it explicitly).
    pub fn debug_eq_begin(&mut self) {
        self.eq_import_session = Some(EqApoSession::new());
    }

    /// `EQ <line>`: feeds one Equalizer APO text line into the
    /// in-progress session. [`DebugEqCommandError::NotInSession`] if `EQ
    /// BEGIN` hasn't been called (or was already consumed by `EQ END`).
    pub fn debug_eq_line(&mut self, line: &str) -> Result<(), DebugEqCommandError> {
        let session = self.eq_import_session.as_mut().ok_or(DebugEqCommandError::NotInSession)?;
        session.feed_line(line).map_err(DebugEqCommandError::Line)
    }

    /// `EQ END`: finishes the in-progress session and, on success,
    /// installs its [`EqApoOverride`] as [`Self::debug_dsp_override`] --
    /// the next [`Self::dsp_program`] call picks it up immediately.
    /// [`DebugEqCommandError::NotInSession`] if `EQ BEGIN` hasn't been
    /// called. Leaves the previous override in place on failure (a
    /// malformed `EQ END` must not silently kill whatever was already
    /// playing).
    pub fn debug_eq_end(&mut self) -> Result<(), DebugEqCommandError> {
        let session = self.eq_import_session.take().ok_or(DebugEqCommandError::NotInSession)?;
        let doc = session.finish().map_err(DebugEqCommandError::Finish)?;
        self.debug_dsp_override = Some(EqApoOverride::from_parsed(doc));
        Ok(())
    }

    /// `EQ OFF`: drops any in-progress session and clears
    /// [`Self::debug_dsp_override`] -- [`Self::dsp_program`] falls back to
    /// whatever it would have resolved to otherwise (the open editor's
    /// preview, or the connected device's assigned preset). The only
    /// other way the override clears is a reboot.
    pub fn debug_eq_off(&mut self) {
        self.eq_import_session = None;
        self.debug_dsp_override = None;
    }

    /// The active override's band count and explicit preamp, for a debug
    /// status line (`EQ STATUS`/the post-`EQ END` log line) -- `None` if
    /// no override is currently active.
    #[must_use]
    pub fn debug_eq_override_info(&self) -> Option<(u8, f32)> {
        self.debug_dsp_override.as_ref().map(|over| (over.band_count(), over.preamp_db()))
    }

    /// Imports a whole Equalizer APO / `AutoEQ` document over the ITF-6
    /// config transport (bead `pico-link-ryw.12.4`, `crate::dsp::import`)
    /// -- distinct from [`Self::debug_eq_begin`]/[`Self::debug_eq_line`]/
    /// [`Self::debug_eq_end`]'s line-at-a-time debug console session: this
    /// is one whole-document call. `host_name` is the host-resolved
    /// fallback name (used only when `text` has no `Name:` line) -- see
    /// [`crate::dsp::import`]'s module doc for the full replace/suffix/
    /// reject duplicate-name policy this defers to.
    ///
    /// On success, queues exactly one [`Command::SavePreset`] IMMEDIATELY
    /// -- Andreas's ruling (`pico-link-ryw.12.2`'s review comment,
    /// restated on this bead): there is no on-device confirm, so
    /// `crate::dsp::import::import`'s in-memory-only mutation must be
    /// followed by a save in the SAME call, not deferred to a later user
    /// press. Also arms [`Self::import_focus`] with the resulting row's
    /// key, but ONLY while the effects list screen is currently on top of
    /// the navigator's stack (Uma's design, `ryw12-3-ux.md` sec 2:
    /// "Effects list on top: ... move FOCUS to the new/updated row.
    /// Anywhere else: nothing on screen") -- `EffectsListView::sync`
    /// consumes it the next time that screen syncs.
    ///
    /// # Errors
    ///
    /// Returns the first [`ImportError`] encountered, without touching
    /// [`Self::presets`] or queuing any [`Command`] -- see
    /// [`crate::dsp::import::import`]'s own doc comment for the exact
    /// "never partially mutates on an error path" guarantee this forwards.
    pub fn import_preset(&mut self, text: &str, host_name: &str) -> Result<(u16, ImportOutcome), ImportError> {
        // Bead `pico-link-ryw.14`, Ada's preset-id-allocation contract:
        // refuse to allocate before C's boot-time high-water mark has
        // arrived -- see `App::presets_ready`'s doc comment.
        if !*self.presets_ready.borrow() {
            return Err(ImportError::NotReady);
        }
        let outcome = {
            let mut presets = self.presets.borrow_mut();
            import_preset(&mut presets, text, host_name)
        }?;
        let (id, _) = outcome;

        let blob = self.presets.borrow().get(id).map(Preset::to_wire);
        if let Some(blob) = blob {
            self.commands.borrow_mut().push_back(Command::SavePreset { preset_id: id, blob: blob.to_vec() });
        }

        let effects_list_on_top = self.navigator.depth() > 0
            && self.navigator.id_at(self.navigator.depth() - 1) == Some(ScreenId::EffectsList);
        if effects_list_on_top {
            *self.import_focus.borrow_mut() = Some(screens::effects::effect_row_key(id));
        }

        self.mark_model_changed();
        Ok(outcome)
    }

    /// Drops any screen on the [`Navigator`]'s stack (and everything above
    /// it) whose subject has vanished from the model -- e.g. a
    /// [`ScreenId::DevicePage`]/[`ScreenId::Picker`]`(LdacQuality, _)` for a
    /// device that was just forgotten. Called by [`Self::mark_model_changed`]
    /// after every `BtModel`-mutating fold, since a device can vanish via
    /// *any* such event, not only the one the user is looking at. Screens
    /// that never call [`Screen::with_id`] (the wizard, `ConfirmView`s) are
    /// skipped: [`Navigator::id_at`] returns `None` for those. Every other
    /// identified screen kind (`Home`, `Devices`, `WhyPage`, `Settings`,
    /// `SettingsPicker`) has no subject that can vanish, so this is a no-op
    /// for them -- see [`ScreenId`]'s doc comment for the full "identity/
    /// liveness tag, not a rebuild trigger" rule.
    fn prune_stack(&mut self) {
        let mut truncate_at: Option<usize> = None;
        for index in 0..self.navigator.depth() {
            let gone = match self.navigator.id_at(index) {
                Some(
                    ScreenId::DevicePage(addr)
                    | ScreenId::Picker(PickerKind::LdacQuality | PickerKind::Effect | PickerKind::Codec, addr),
                ) => !self.model.borrow().paired.iter().any(|d| d.addr == addr),
                _ => false,
            };
            if gone {
                truncate_at = Some(index);
                break;
            }
        }
        if let Some(index) = truncate_at {
            self.navigator.truncate_to(index.saturating_sub(1));
        }
    }

    /// Every `BtModel`-mutating fold method calls this exactly once, in
    /// place of the old `refresh_stack` rebuild -- runs [`Self::prune_stack`]
    /// (a forgotten device's page/picker must still unwind cleanly) and
    /// marks the app dirty so the next [`Self::render`] picks up the
    /// change. No screen is rebuilt or replaced here: every identified
    /// screen kind reads the live model itself via `Widget::sync` on the
    /// next render/input dispatch (see [`Navigator::sync_top`]).
    fn mark_model_changed(&mut self) {
        self.prune_stack();
        self.dirty = true;
    }

    /// Pops the oldest queued user command, if any
    /// (`pl_ui_poll_command`'s core-side implementation). `core` never acts
    /// on these itself -- see [`Command`]'s doc comment.
    pub fn poll_command(&mut self) -> Option<Command> {
        self.commands.borrow_mut().pop_front()
    }

    /// Records C's latest clock reading (`pl_ui_tick`'s core-side
    /// implementation). Marks the app dirty exactly when `now_us` reaches
    /// or passes [`App::next_redraw_at`] -- a widget declares when it would
    /// next look different, rather than this unconditionally marking dirty
    /// on every tick. Deliberately does **not** clear `next_redraw_at`
    /// here: the next [`App::render`] recomputes it from scratch, and
    /// until then it stays accurate for any repeated `tick` call in the
    /// same frame.
    pub fn tick(&mut self, now_us: u64) {
        self.now_us = now_us;
        self.repeat_held_volume();
        self.poll_auto_reconnect();
        self.restore_tick(now_us);
        self.expire_phone_allowed();
        if let Some(due) = self.next_redraw_at {
            if Instant::from_micros(now_us) >= due {
                self.dirty = true;
            }
        }
    }

    /// Dispatches every polled `NavIntent` to the navigator, in order.
    /// A no-op (including leaving `dirty` untouched) if `intents` is empty.
    pub fn handle_input(&mut self, intents: Vec<NavIntent>) {
        if intents.is_empty() {
            return;
        }
        // A press ends a running Cover transition before it is acted on.
        self.xfade_finish(XfadeEnd::Input);
        let ctx = RenderCtx::at(Instant::from_micros(self.now_us));
        for intent in intents {
            // Sync before EACH dispatch, not once before the loop: a single
            // intent can pop the stack, exposing a screen underneath that
            // was not synced yet this frame -- see `Navigator::sync_top`'s
            // doc comment.
            self.navigator.sync_top(&ctx);
            let was_on_status = self.on_home_status_face();
            if was_on_status && self.apply_volume_intent(intent) {
                continue;
            }
            self.volume_hold.cancel();
            let intent = match intent {
                NavIntent::KnobCw => NavIntent::Down,
                NavIntent::KnobCcw => NavIntent::Up,
                other => other,
            };
            self.navigator.dispatch(intent);
            // Arms the voice button's back-mash guard (`VOICE_BACK_GUARD`).
            if intent == NavIntent::Back && !was_on_status && self.on_home_status_face() {
                self.model.borrow_mut().back_to_status_at = Some(ctx.now());
            }
        }
        // The Settings screen/its pickers pick up a same-frame change to
        // `display_settings` themselves via `Widget::sync` (bead
        // `pico-link-bgnd` M3) -- there used to be a `refresh_pending` latch
        // forcing a `refresh_stack` call here; it's gone, because nothing
        // needs to force a rebuild any more.
        self.stamp_pending_wizard_timestamp();
        self.drain_phone_answer();
        self.dirty = true;
    }

    /// The input path for a batch that woke the display. Everything in it is
    /// dropped (the wake contract), except knob detents and d-pad Up/Down over
    /// Home's status face, which change the volume at once: the first detent
    /// or press is never lost.
    pub fn handle_wake_input(&mut self, intents: &[NavIntent]) {
        self.handle_wake_input_from(intents, false);
    }

    /// [`App::handle_wake_input`] with the panel's state at wake time.
    /// `panel_content_valid` (from
    /// `IdlePolicy::panel_content_valid_on_wake`, read before the wake) is
    /// true when the panel was only dimmed: its GRAM still holds the last
    /// frame we rendered, so the wake renders through the normal damage diff
    /// (nothing changed -> no rows) instead of repainting all 240/320 rows.
    /// False (blanked, or unknown) keeps the full repaint.
    pub fn handle_wake_input_from(&mut self, intents: &[NavIntent], panel_content_valid: bool) {
        if !intents.is_empty() {
            self.xfade_finish(XfadeEnd::Input);
        }
        if self.on_home_status_face() {
            for &intent in intents {
                self.apply_volume_intent(intent);
            }
        }
        self.navigator.wake_top(Instant::from_micros(self.now_us));
        if panel_content_valid {
            // Still render once (flag only): damage keys decide the rows.
            self.dirty = true;
        } else {
            self.mark_dirty();
        }
    }

    /// In the idle view (bar On or Off, D3), a batch made only of volume
    /// intents (knob, Up/Down) is applied in place and returns `true`: the
    /// caller must not wake the display. Anything else returns `false`,
    /// applies nothing, and the caller wakes as usual. Call before
    /// [`crate::run::IdlePolicy::on_input`], only while the policy is in view.
    pub fn view_volume_input(&mut self, intents: &[NavIntent]) -> bool {
        let volume_only = !intents.is_empty()
            && intents.iter().all(|i| matches!(i, NavIntent::KnobCw | NavIntent::KnobCcw | NavIntent::Up | NavIntent::Down));
        if !(volume_only && self.volume_in_view()) {
            // Whatever else arrived ends a hold, as on Home.
            self.volume_hold.cancel();
            return false;
        }
        for &intent in intents {
            self.apply_volume_intent(intent);
        }
        true
    }

    /// Whether a reported volume change must leave the idle view up: any
    /// reading from any source (D4, D4b). The view is lit at its own level,
    /// so the mute/zero floor has nothing to raise, and a headphone dial turn
    /// is shown by the bar or the toast in place. Without this the report
    /// that follows a knob step, or a mute, would wake the display to Home.
    #[must_use]
    pub fn volume_keeps_idle_view(&self) -> bool {
        self.volume_in_view()
    }

    /// The idle view is up: volume input is live in it whether or not its
    /// STATUS BAR is on (D3). Eligibility for the toast is a different
    /// question, see [`App::volume_on_screen`].
    fn volume_in_view(&self) -> bool {
        self.idle_view_active
    }

    /// Applies `intent` as a volume step if it is one; the caller checks that
    /// volume input is live (Home's status face, or the idle view with its
    /// bar). A d-pad press also arms hold-to-repeat.
    fn apply_volume_intent(&mut self, intent: NavIntent) -> bool {
        let step = match intent {
            NavIntent::KnobCw | NavIntent::Up => 1,
            NavIntent::KnobCcw | NavIntent::Down => -1,
            _ => return false,
        };
        if matches!(intent, NavIntent::Up | NavIntent::Down) {
            self.volume_hold.press(step);
        }
        self.volume_step_percent = self.volume_step_percent.saturating_add(step);
        true
    }

    /// The device has a knob and no Left/Right, so value rows are edited
    /// modally. A board fact: set once, before the first screen is pushed
    /// (an already open screen keeps what it was built with).
    pub fn set_knob_only_input(&mut self, knob_only: bool) {
        self.model.borrow_mut().knob_only_input = knob_only;
    }

    /// Which d-pad directions are physically held right now. Call every
    /// iteration, after [`App::handle_input`] and before [`App::tick`]. A
    /// platform that never calls it gets single steps only.
    pub fn set_vertical_held(&mut self, up: bool, down: bool) {
        self.volume_hold.set_held(up, down);
    }

    fn repeat_held_volume(&mut self) {
        if !(self.on_home_status_face() || self.volume_in_view()) {
            self.volume_hold.cancel();
        } else if let Some(step) = self.volume_hold.tick(self.now_us) {
            self.volume_step_percent = self.volume_step_percent.saturating_add(step);
        }
    }

    /// The knob's and d-pad's volume change since the last call, in percent
    /// points (positive is louder), or `None` if there is none. The platform
    /// owns the canonical volume, so it applies the step and reports the result
    /// back as [`Event::VolumeChanged`]. A latch rather than a queued
    /// [`Command`] so a fast spin collapses into one step.
    pub fn take_volume_step(&mut self) -> Option<i16> {
        let step = core::mem::take(&mut self.volume_step_percent);
        (step != 0).then_some(step)
    }

    /// The volume number is already on screen at rest: Home's status face, or
    /// the idle view with its STATUS BAR on. Deliberately not
    /// [`App::volume_in_view`], whose meaning is the input policy's.
    fn volume_on_screen(&self) -> bool {
        // In the idle view the navigator's Home face underneath is not what is
        // drawn, so the view's own bar decides.
        if self.idle_view_active {
            self.now_playing_settings().status_bar
        } else {
            self.on_home_status_face()
        }
    }

    /// The toast to draw at `now`, if one is live and the volume is not
    /// already on screen. The updater is a separate FFI object that never
    /// renders the `App`, so it needs no case here.
    fn volume_toast(&self, now: Instant) -> Option<VolumeToast> {
        // The aurora has no navigator frame to carry a toast.
        if self.volume_on_screen() || self.saver.active() {
            return None;
        }
        let volume = self.model.borrow().volume?;
        let phase = self.volume_toast_clock.phase(now)?;
        Some(VolumeToast { phase, body: ToastBody::of(&volume) })
    }

    /// When the live toast next changes phase; folded into `next_redraw_at`.
    fn volume_toast_due(&self, now: Instant) -> Option<Duration> {
        self.volume_toast(now)?;
        self.volume_toast_clock.next_boundary(now)
    }

    /// The reading to show in a navigator screen's status line: only while
    /// the output is silenced (muted, or exactly 0%).
    fn silenced_chrome(&self) -> Option<crate::render::VolumeChrome> {
        let v = self.model.borrow().volume?;
        (v.muted || v.percent() == 0).then_some(crate::render::VolumeChrome { percent: v.percent(), muted: v.muted })
    }

    fn on_home_status_face(&self) -> bool {
        self.navigator.depth() == 1 && *self.home_face.borrow() == HomeFace::Status
    }

    /// Whether [`App::render`] would draw something different from the
    /// last time it was called.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Forces the next [`App::render`] to redraw, without any actual
    /// screen-state change. Platform-free: this is plumbing for the
    /// idle-screensaver run loop to force a repaint on wake (the
    /// framebuffer's *content* never changed while the display was off,
    /// but the display itself needs a fresh flush once it's powered back
    /// on).
    ///
    /// Also forces the *whole framebuffer* damaged on that next render
    /// (`Navigator::force_full_damage`): the panel was off, so nothing on
    /// it can be trusted to already show the current screen's pixels, and a
    /// plain damage diff (which only compares *this app's* last painted
    /// state, not what's physically on the blanked panel) would otherwise see
    /// nothing dirty and skip repainting entirely.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.idle_view_keys = None;
        self.navigator.force_full_damage();
    }

    /// Renders the current screen into the app's framebuffer and clears
    /// the dirty flag, returning the freshly rendered framebuffer (plus
    /// the frame damage rect the damage pass actually painted -- see
    /// [`RenderOutput`]) for the caller to hand to a `DisplaySurface::flush`.
    ///
    /// Also recomputes [`App::next_redraw_at`] from
    /// [`Navigator::redraw_after`] at this frame's `ctx` -- so a widget's
    /// "I'll look different again in N" answer is always relative to the
    /// instant that was actually just rendered, not a stale one. The
    /// returned duration is floored at [`MIN_REDRAW_DELAY`] before being
    /// added to `ctx.now()` -- see that constant's doc comment for why.
    ///
    /// # Panics
    ///
    /// Never, in practice: `Navigator::render`'s `Result` is over
    /// `Infallible`'s uninhabited error type (the core `DrawTarget` can
    /// never fail to draw). The `expect` exists only because
    /// `Result::expect` is how that's asserted at the call site.
    pub fn render(&mut self) -> RenderOutput<'_> {
        self.render_with_art(None)
    }

    /// Installs the consumer of row-finality events (`None`: the default,
    /// nobody listens and every frame renders exactly as before).
    pub fn set_row_sink(&mut self, sink: Option<alloc::boxed::Box<dyn crate::render::finality::RowSink>>) {
        self.row_sink = sink;
    }

    /// The closing `release(height)` of a frame that painted something.
    fn close_frame(&self, sink: &mut Option<alloc::boxed::Box<dyn crate::render::finality::RowSink>>, damage: &Damage) {
        if damage.rects().is_empty() {
            return;
        }
        #[cfg(test)]
        crate::render::finality::probe::watch_close(self.framebuffer.as_raw_u16());
        if let Some(sink) = sink.as_mut() {
            sink.release(u16::try_from(self.framebuffer.height()).unwrap_or(u16::MAX));
        }
    }

    fn render_navigator(&mut self, art: Option<crate::render::idle_view::IdleArt<'_>>) -> RenderOutput<'_> {
        self.xfade_leave();
        self.update_backdrop(art.as_ref(), false);
        let now = Instant::from_micros(self.now_us);
        let ctx = RenderCtx::at(now).with_mic_live(self.mic_live()).with_volume_toast(self.volume_toast(now)).with_silenced(self.silenced_chrome());
        self.navigator.sync_top(&ctx);
        // R4 (row finality): what the compositor resolves is decided before
        // the frame renders, so a consumer has its compose description at `open`.
        #[cfg(any(test, feature = "chase"))]
        self.finish_navigator_frame();
        let resolve = self.navigator_resolve();
        let compositor = Compositor { backdrop: self.backdrop.current(), art: None, resolve };
        let mut sink = self.row_sink.take();
        #[cfg(any(test, feature = "chase"))]
        let damage = {
            use crate::render::finality::{ComposeFrame, NullSink, RowSink, WithCompose};
            let keyed = self.panel_art666 && self.backdrop.has_field();
            let raw = self.framebuffer.as_raw_u16();
            let compose = keyed.then(|| ComposeFrame {
                compositor: Compositor { backdrop: self.backdrop.current(), art: None, resolve: crate::render::backdrop::Resolve::Keys },
                fb: raw.as_ptr(),
                fb_len: raw.len(),
                width: self.framebuffer.width(),
            });
            let mut with;
            let sink_dyn: &mut dyn RowSink = match (sink.as_deref_mut(), compose.as_ref()) {
                (Some(inner), Some(compose)) => {
                    with = WithCompose { inner, compose };
                    &mut with
                }
                (Some(inner), None) => inner,
                (None, _) => &mut NullSink,
            };
            self.navigator.render_over_sink(&ctx, &compositor, sink_dyn, &mut self.framebuffer).expect("core DrawTarget is Infallible")
        };
        #[cfg(not(any(test, feature = "chase")))]
        let damage = self
            .navigator
            .render_over_sink(&ctx, &compositor, sink.as_deref_mut().unwrap_or(&mut crate::render::finality::NullSink), &mut self.framebuffer)
            .expect("core DrawTarget is Infallible");
        self.close_frame(&mut sink, &damage);
        self.row_sink = sink;
        #[cfg(not(any(test, feature = "chase")))]
        self.finish_navigator_frame();
        let toast_due = self.volume_toast_due(now);
        self.next_redraw_at = [self.navigator.redraw_after(&ctx), toast_due]
            .into_iter()
            .flatten()
            .min()
            .map(|duration| ctx.now() + duration.max(MIN_REDRAW_DELAY));
        self.dirty = false;
        RenderOutput { framebuffer: &self.framebuffer, damage }
    }
}

impl App {
    /// Tells the app whether the idle now-playing view owns the panel
    /// (`IdlePolicy::in_view`, applied by `pl_ui_tick`). Entering forces a
    /// full paint; leaving forces the navigator's full repaint, since the
    /// framebuffer no longer holds its pixels.
    pub fn set_idle_view(&mut self, active: bool) {
        if active == self.idle_view_active {
            return;
        }
        self.idle_view_active = active;
        self.idle_view_keys = None;
        self.backdrop.leave_view();
        self.dirty = true;
        if !active {
            self.navigator.force_full_damage();
        }
    }

    /// The framebuffer as raw RGB565, without rendering (test/inspection aid).
    #[doc(hidden)]
    #[must_use]
    pub fn framebuffer_raw(&self) -> &[u16] {
        self.framebuffer.as_raw_u16()
    }

    /// Tells the app whether album art can be held (C: PSRAM is up).
    pub fn set_np_art_capable(&mut self, capable: bool) {
        if capable != self.np_art_capable {
            self.np_art_capable = capable;
            self.idle_view_keys = None;
            self.dirty = true;
        }
    }

    fn idle_layout(&self) -> crate::render::idle_view::IdleLayout {
        use crate::render::idle_view::IdleLayout;
        let s = self.now_playing_settings();
        // The art layouts are designed for a 240-row panel (Cover's band rows,
        // Split's 160px tile); anything smaller stays text.
        if !s.album_art || !self.np_art_capable || self.framebuffer.width() < 240 || self.framebuffer.height() < 240 {
            IdleLayout::Text
        } else if s.style == crate::np_settings::ViewStyle::Split {
            IdleLayout::Split
        } else {
            IdleLayout::Cover
        }
    }

    /// The panel accepts 18-bit (RGB666) rows mixed with RGB565 UI. When set,
    /// a frame with art or a field ground leaves key pixels in the framebuffer
    /// and [`Self::composed_rows`] must go through [`Self::compose_rows666`].
    pub fn set_panel_art666(&mut self, capable: bool) {
        // A 565 panel cannot show the aurora without banding (`sube.19`).
        {
            let mut st = self.display_settings.borrow_mut();
            if st.aurora_blocked != !capable {
                st.aurora_blocked = !capable;
                st.apply_pending = true; // re-arm so the idle policy re-derives its types
            }
        }
        if capable != self.panel_art666 {
            self.panel_art666 = capable;
            self.saver.forget_frame();
            self.idle_view_keys = None;
            self.backdrop.forget_frame();
            self.navigator.force_full_damage();
            self.dirty = true;
        }
    }

    /// Whether Aurora is unavailable (the panel was declared RGB565). A
    /// stored Aurora must then run as Dim; see [`DisplaySettings::without_aurora`].
    #[must_use]
    pub fn aurora_blocked(&self) -> bool {
        self.display_settings.borrow().aurora_blocked
    }

    /// What [`Self::set_panel_art666`] last said.
    #[must_use]
    pub fn panel_art666(&self) -> bool {
        self.panel_art666
    }

    /// The one art size the active view wants (Cover: the whole panel; Split:
    /// its tile), or `None` for no art (ALBUM ART Off, or not art-capable).
    /// The FFI feeds this to `NowPlaying::set_art_wanted` every tick.
    #[must_use]
    pub fn idle_art_wanted(&self) -> Option<crate::app::now_playing::ArtWanted> {
        use crate::app::now_playing::ArtWanted;
        use crate::render::idle_view::IdleLayout;
        let (w, h) = (u16::try_from(self.framebuffer.width()).ok()?, u16::try_from(self.framebuffer.height()).ok()?);
        match self.idle_layout() {
            IdleLayout::Text => None,
            IdleLayout::Cover => Some(ArtWanted { w, h }),
            IdleLayout::Split => {
                let np = self.now_playing_settings();
                let tile = crate::render::idle_art::SplitGeometry::of(u32::from(w), np.status_bar).tile.size;
                Some(ArtWanted { w: u16::try_from(tile.width).ok()?, h: u16::try_from(tile.height).ok()? })
            }
        }
    }

    /// The art layouts' level meter right now and, while it is drawn, when it
    /// next needs a look without a new sample (the release ballistic, and
    /// going stale). Absent, never frozen: stale, paused, muted and volume 0
    /// draw nothing.
    fn idle_level_meter(&self, now: Instant, playing: bool) -> (crate::render::idle_view::LevelMeter, Option<Duration>) {
        use crate::render::hero::{OUT_LEVEL_REFRESH_INTERVAL, OUT_LEVEL_STALE_AFTER};
        use crate::render::idle_view::{IdleLayout, LevelMeter};
        use crate::render::meter::MeterRow;
        if !self.now_playing_settings().level_meter || self.idle_layout() == IdleLayout::Text {
            return (LevelMeter::Off, None);
        }
        let model = self.model.borrow();
        let silenced = model.volume.is_some_and(|v| v.muted || v.level == 0);
        let Some(level) = model.out_level.filter(|_| playing && !silenced) else { return (LevelMeter::Hidden, None) };
        let age = now.saturating_duration_since(level.received_at);
        if age >= OUT_LEVEL_STALE_AFTER {
            return (LevelMeter::Hidden, None);
        }
        let channel = |anchor: u8, anchor_at: Instant, hold: u8| MeterRow::from_levels(decay_peak(anchor, now.saturating_duration_since(anchor_at)), hold);
        let meter = LevelMeter::Live([
            channel(level.attack_peak_l, level.attack_peak_l_at, level.hold_l),
            channel(level.attack_peak_r, level.attack_peak_r_at, level.hold_r),
        ]);
        (meter, Some(OUT_LEVEL_REFRESH_INTERVAL.min(OUT_LEVEL_STALE_AFTER.saturating_sub(age))))
    }

    /// What the idle view should draw right now, or `None` if the model has
    /// nothing to show.
    fn idle_view_content(&self, now: Instant) -> Option<crate::render::idle_view::IdleViewContent> {
        let model = self.model.borrow();
        let np = &model.now_playing;
        let (title, artist) = np.lines();
        let title = title?;
        let playing = np.play_state() == crate::app::now_playing::PlayState::Playing;
        Some(crate::render::idle_view::IdleViewContent {
            layout: self.idle_layout(),
            track_id: np.track_id().unwrap_or(0),
            title: alloc::string::String::from(title),
            artist: artist.map(alloc::string::String::from),
            playing,
            muted: model.volume.is_some_and(|v| v.muted),
            progress: np.position_ms(now).zip(np.duration_ms()).filter(|&(_, dur)| dur > 0),
            art666: self.panel_art666,
            meter: self.idle_level_meter(now, playing).0,
            bar: self.now_playing_settings().status_bar.then(|| idle_bar_of(&model)),
            codec: idle_codec_of(&model),
            toast: self.volume_toast(now),
            mic_live: model.voice.mic_live(),
        })
    }

    /// [`App::render`] with the displayed album image, which the idle view
    /// draws and the backdrop is built from. The caller (the FFI) must pass
    /// `Some` only while core's own ready-art state still names that image: a
    /// stale slice is the caller's bug, and the renderer cannot detect it.
    pub fn render_with_art(&mut self, art: Option<crate::render::idle_view::IdleArt<'_>>) -> RenderOutput<'_> {
        if self.saver.active() {
            return self.render_saver();
        }
        if self.idle_view_active {
            return self.render_idle_view(art);
        }
        self.render_navigator(art)
    }

    fn render_idle_view(&mut self, art: Option<crate::render::idle_view::IdleArt<'_>>) -> RenderOutput<'_> {
        let now = Instant::from_micros(self.now_us);
        let content = self.idle_view_content(now);
        let (w, h) = (self.framebuffer.width(), self.framebuffer.height());
        let placement = content.as_ref().and_then(|c| c.art_layer(w, h, art.as_ref())).map(|l| l.placement());
        // With a flat ground (tests) only Split builds a field from its image.
        let split = content.as_ref().is_some_and(|c| c.field_source(w, h, art.as_ref()).is_some());
        self.update_backdrop(art.as_ref(), split);
        self.backdrop.set_idle_frame(content.is_some() && self.panel_art666, placement);
        // Before painting: a transition ended here repaints this frame whole.
        self.xfade_evaluate(art.as_ref());
        let damage = if let Some(content) = &content {
            let (keys, damage) = content
                .render_bands(&mut self.framebuffer, art.as_ref(), self.backdrop.backdrop(), self.idle_view_keys)
                .expect("core DrawTarget is Infallible");
            self.idle_view_keys = Some(keys);
            // Album frames paint the bar and toast last: nothing is final early.
            if !damage.rects().is_empty() {
                let mut sink = self.row_sink.take();
                if let Some(sink) = sink.as_deref_mut() {
                    sink.open(&crate::render::finality::FrameOpen {
                        damage: &damage,
                        #[cfg(any(test, feature = "chase"))]
                        compose: None,
                    });
                }
                self.close_frame(&mut sink, &damage);
                self.row_sink = sink;
            }
            damage
        } else {
            Damage::none()
        };
        let meter_due = content.as_ref().and_then(|c| self.idle_level_meter(now, c.playing).1);
        let toast_due = self.volume_toast_due(now);
        let progress_due = content.and_then(|c| c.next_change_in_ms()).map(|ms| Duration::from_millis(u64::from(ms)));
        self.next_redraw_at = [progress_due, meter_due, toast_due].into_iter().flatten().min().map(|due| now + due.max(MIN_REDRAW_DELAY));
        self.dirty = false;
        RenderOutput { framebuffer: &self.framebuffer, damage }
    }
}

/// The live codec as the idle views show it.
fn idle_codec_of(model: &model::BtModel) -> Option<crate::render::idle_view::IdleCodec> {
    use crate::render::idle_view::IdleCodec;
    // In voice mode the link is mSBC/CVSD whatever A2DP last negotiated.
    match model.voice {
        VoiceState::On(codec) => Some(IdleCodec { word: alloc::string::String::from(codec.word()), kbps: None }),
        _ => model.connected_codec.as_ref().map(|c| {
            let live = (c.word == "LDAC").then_some(model.ldac_live_kbps).flatten();
            let kbps = Some(live.unwrap_or(c.nominal_bitrate_bps / 1000)).filter(|&k| k > 0);
            IdleCodec { word: c.word.clone(), kbps }
        }),
    }
}

/// The idle views' status bar as the model stands: Home's elements, with the
/// codec readout where Home has the device name.
fn idle_bar_of(model: &model::BtModel) -> crate::render::idle_bar::IdleBar {
    use crate::render::widget::{BatteryChrome, VolumeChrome};
    crate::render::idle_bar::IdleBar {
        readout: idle_codec_of(model).map(|c| c.readout()),
        volume: model.volume.map(|v| VolumeChrome { percent: v.percent(), muted: v.muted }),
        battery: model.battery.map(BatteryChrome::from_percent),
        link: Some(crate::render::home::resolve_link_glyph(model.link_state, model.connecting, model.discovering)),
        mic_live: model.voice.mic_live(),
    }
}

/// The result of one [`App::render`] call: the framebuffer that was drawn
/// into, plus what the damage pass actually painted this frame -- empty on a
/// frame that changed nothing on screen.
///
/// `Deref`s to [`FrameBuffer565`] so every existing call site that only
/// ever wanted the framebuffer itself (`.pixel(..)`, `.pixels()`,
/// `.size()`, a `DisplaySurface::flush(&output)`) keeps compiling
/// unchanged -- only a caller that actually needs the damage (the FFI seam)
/// reads [`Self::damage`] directly.
pub struct RenderOutput<'a> {
    framebuffer: &'a FrameBuffer565,
    pub damage: Damage,
}

impl core::ops::Deref for RenderOutput<'_> {
    type Target = FrameBuffer565;

    fn deref(&self) -> &FrameBuffer565 {
        self.framebuffer
    }
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod invariants;

#[cfg(test)]
mod idle_meter_tests;

#[cfg(test)]
mod idle_bar_tests;
#[cfg(test)]
mod volume_toast_tests;
#[cfg(test)]
mod xfade_tests;

#[cfg(test)]
mod tests;
