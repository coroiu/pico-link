use crate::audio::{AbrFloor, CushionPolicy};
use crate::power::DisplaySettings;
use crate::render::Instant;

use super::events::{ConnectFailureReason, ConnectStep};

/// The pairing wizard's own phase state, independent of [`BtModel`]:
/// `BtModel` is "what core knows about the Bluetooth link and discovered
/// devices", while this
/// is "which of the wizard's six phases is currently on screen and that
/// phase's own local data" -- e.g. the scan list itself lives in
/// `BtModel::discovered` (read live, not duplicated here), but "the user is
/// on the not-responding screen, this is attempt 3" has no other home.
///
/// Deliberately carries its own `addr`/`reason` on the phases that need
/// them (`Connecting`/`NotResponding`/`Failed`) rather than re-reading
/// `BtModel::last_connect_failure` at render time: both are populated from
/// the exact same [`Event`] data, so there is no fidelity loss, and
/// keeping the wizard screen's rendering self-contained here avoids
/// needing to hand it a live reference to the whole `BtModel` just to read
/// one field.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum WizardPhase {
    /// Phase 1: scanning (10.24s, C-timed) and/or showing whatever's
    /// accumulated in `BtModel::discovered` so far
    /// -- this phase covers both "still actively scanning" and "scan
    /// finished, results on screen, user is choosing one", since nothing
    /// about the rendered content differs between them. `started` is when
    /// the scan began -- see the frame-scoped clock ADR's "event
    /// timestamps" note: a timestamp is domain state and belongs in the
    /// model, current time is not. Widget code (`render::wizard`) has no
    /// clock of its own, so a freshly entered `Scanning` phase carries
    /// [`PENDING_TIMESTAMP`] until [`App`]'s own `now_us` backfills it --
    /// see [`WizardPhase::scanning_pending`].
    Scanning { started: Instant },
    /// Phase 3 (default): the scan ended (a C `LinkStateChanged(Idle)`
    /// event while this phase was `Scanning`) with zero devices found.
    /// Also the wizard's closed/not-yet-opened placeholder value -- see
    /// this variant's use as `#[default]`: opening the wizard always sets
    /// [`WizardPhase::scanning_pending`] explicitly (`build_devices_
    /// screen`'s `on_activate_index`), so this default is never actually
    /// rendered as "nothing found" for a fresh wizard.
    #[default]
    NothingFound,
    /// Phase 4: connecting, at the named sub-`step` currently in
    /// progress. `addr` is carried so a subsequent retry (phase 5's "keep
    /// trying") knows which device to reissue [`Command::Connect`] for.
    /// `started` is when this connect attempt began -- same
    /// pending-then-backfilled shape as `Scanning`'s own `started`, via
    /// [`WizardPhase::connecting_pending`].
    Connecting { addr: [u8; 6], step: ConnectStep, started: Instant },
    /// Phase 5: surfaced once a connect attempt has gone unanswered for
    /// ~6s (a C-timed threshold -- core never decides this itself, it
    /// only renders whatever [`Event::ConnectRetrying`] reports).
    /// `attempt` is the free liveness counter.
    NotResponding { addr: [u8; 6], attempt: u16 },
    /// Phase 6, success outcome. `degraded` selects between plain success
    /// (auto-dismisses via [`Event::WizardAutoDismiss`]) and degraded
    /// success (requires acknowledgement, never auto-dismisses).
    Succeeded { degraded: bool },
    /// Phase 6, failure outcome. `reason` selects which of the five named
    /// messages/remedies to show, and whether a retry is offered at all
    /// (`reason.retryable()`).
    Failed { addr: [u8; 6], reason: ConnectFailureReason },
    /// Phase 0 (bead `pico-link-vu67.3`): a keyless remembered device was
    /// activated on Devices. Nothing is sent yet -- the headphones only
    /// accept a pairing while in pairing mode, so the screen asks for that
    /// first and A (`Verb::Pair`) then issues the ordinary connect.
    RepairPrompt { addr: [u8; 6] },
}

/// Sentinel `started` value a widget-driven `WizardPhase` transition uses
/// when it has no clock to stamp itself with. `render::wizard`'s
/// `PairingWizardView` enters `Scanning`/`Connecting` directly from
/// `on_focus`/`on_intent` (a d-pad press, not a Bluetooth [`Event`]), and
/// neither of those gets a [`crate::render::RenderCtx`] -- deliberately:
/// `Widget::render` is the only place time enters a widget, precisely so
/// `render` stays a pure function of state/area/time (see the frame-scoped
/// clock ADR) and mutating a timestamp from inside `render` would violate
/// that. So the widget stamps `PENDING_TIMESTAMP` instead, and [`App`]
/// (which does have `now_us`) backfills the real value immediately after
/// dispatch -- see [`App::stamp_pending_wizard_timestamp`], called from
/// both [`App::handle_input`] and [`App::handle_event`] since either path
/// can produce a freshly entered phase.
///
/// `u64::MAX` rather than `0`: a genuinely-zero real timestamp (`now_us`
/// before the very first tick, which every test in this module starts
/// from) must never be confused with "not yet stamped".
pub(in crate::app) const PENDING_TIMESTAMP: Instant = Instant::from_micros(u64::MAX);

impl WizardPhase {
    /// Constructs a fresh `Scanning` phase with a not-yet-stamped
    /// `started` -- see [`PENDING_TIMESTAMP`]'s doc comment.
    pub(crate) fn scanning_pending() -> Self {
        Self::Scanning { started: PENDING_TIMESTAMP }
    }

    /// Constructs a fresh `Connecting` phase with a not-yet-stamped
    /// `started` -- see [`PENDING_TIMESTAMP`]'s doc comment.
    pub(crate) fn connecting_pending(addr: [u8; 6], step: ConnectStep) -> Self {
        Self::Connecting { addr, step, started: PENDING_TIMESTAMP }
    }
}

/// Home's two faces. A **face**, not a pushed screen: Home is
/// [`crate::render::Navigator`] depth 1 on both faces, never depth 2,
/// which is what keeps `B, B` a reliable escape from anywhere in the app
/// (see [`build_home_screen`]'s module-level doc comment for the full
/// argument). Lives in an `Rc<RefCell<_>>` shared with the `HomeView`
/// widget instance the same way [`WizardPhase`] does -- see
/// [`App::home_face`]'s doc comment for why that indirection is required
/// (`App` itself is a second writer -- see that doc comment's "genuine
/// two-writer state" reasoning).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeFace {
    /// The hero/status display.
    #[default]
    Status,
    /// The two-row Bluetooth/Settings menu.
    Menu,
}

/// The mailbox `App` shares with the Settings screen and its two pickers --
/// the same `Rc<RefCell<_>>` shape `home_face`/`wizard_phase` use, since
/// `Action::PushView`'s builder closures are `FnOnce` with no path back to
/// a live `&mut App`.
///
/// Two independent flags, deliberately NOT folded into one "dirty" bit:
/// `apply_pending` (core's own `IdlePolicy` needs the new value applied
/// next `Runner::step`/`pl_ui_tick`) and `save_pending` (the value needs
/// persisting) fire together on a user pick but NOT on
/// [`App::set_display_settings`]'s initial seed from a loaded/default
/// value (seeding must never re-save what was just loaded).
///
/// There used to be a third, purely presentational `refresh_pending` latch
/// forcing a rebuild of the Settings screen/its open picker on the same
/// frame as a pick -- bead `pico-link-bgnd` M3 deleted
/// it: the Settings screen and its pickers are now long-lived views that
/// read this same `Rc<RefCell<_>>` handle directly via `Widget::sync` every
/// frame, so a pick is visible on the very next sync with nothing needing
/// to force a rebuild.
#[derive(Default)]
pub struct DisplaySettingsState {
    pub(in crate::app) current: DisplaySettings,
    pub(in crate::app) apply_pending: bool,
    pub(in crate::app) save_pending: bool,
    /// Bead `pico-link-sube.19`: the panel is RGB565 (no 18-bit path), where
    /// the aurora bands badly. Aurora is then not offered and a stored Aurora
    /// is shown and run as Dim; `current` is never rewritten, so a backup
    /// restored onto a 666 board keeps Aurora. Set from the panel caps.
    pub(in crate::app) aurora_blocked: bool,
    /// The NOW PLAYING group (bead `pico-link-24wp.23`) rides this same
    /// mailbox because it already reaches Home and the Settings screen;
    /// it has its own save latch (its own flash record) and no apply latch
    /// (`pl_ui_tick` re-reads it every frame).
    pub(crate) np: crate::np_settings::NowPlayingSettings,
    pub(in crate::app) np_save_pending: bool,
    /// Global screen brightness (bead `pico-link-3eic`): its own flash record
    /// and save latch, no apply latch (`pl_ui_tick` re-reads it every frame).
    pub(crate) brightness: crate::power::ScreenBrightness,
    pub(in crate::app) brightness_save_pending: bool,
    /// Bead `pico-link-pq40`: RAM-only Debug toggles. Never saved, never on
    /// the wire; reset on boot. `available` is set by C at init when the
    /// firmware was built with the capability.
    pub(crate) debug_buffered: bool,
    pub(crate) debug_buffered_available: bool,
    /// Bead `pico-link-u4vc.8`: the Debug "Cover transition" toggle, same
    /// rules. `available` is set when the slot region is installed.
    pub(crate) debug_xfade: bool,
    pub(crate) debug_xfade_available: bool,
}

/// Bead pico-link-8pp1.4 (S3). The same `Rc<RefCell<_>>` mailbox shape as
/// [`DisplaySettingsState`] above, for the same reason (a future Settings
/// row/picker, S4, is an `Action::PushView` closure with no path back to a
/// live `&mut App`) -- but with only ONE flag, not two: unlike the
/// screensaver setting, `core` has nothing of its own to "apply" a cushion
/// policy to (it neither implements nor runs the resync trim -- see
/// `crate::audio`'s module doc). `save_pending` is set together with
/// `current` on a user pick ([`App::request_cushion_policy`]), but NOT on
/// [`App::set_cushion_policy`]'s initial seed from a loaded/default value
/// (seeding must never re-save what was just loaded) -- same discipline as
/// `DisplaySettingsState::apply_pending`/`save_pending` above.
#[derive(Default)]
pub struct CushionPolicyState {
    pub(in crate::app) current: CushionPolicy,
    pub(in crate::app) save_pending: bool,
}

/// Bead pico-link-d42g.3 (F3), design `.planning/design/2026-09-25-
/// adaptive-floor.md` sec 2/4. Same `Rc<RefCell<_>>` mailbox shape as
/// [`CushionPolicyState`] above, for the same reason (a future Settings row/
/// picker, F4, is an `Action::PushView` closure with no path back to a live
/// `&mut App`) and the same single-flag shape: `core` has nothing of its
/// own to "apply" a floor to -- C applies it live via
/// `pl_codec_ldac_set_floor` on every `PL_COMMAND_TAG_SET_ABR_FLOOR`.
/// `save_pending` is set together with `current` on a user pick
/// ([`super::App::request_abr_floor`]), but NOT on
/// [`super::App::set_abr_floor`]'s initial seed from a loaded/default value
/// (seeding must never re-save what was just loaded).
#[derive(Default)]
pub struct AbrFloorState {
    pub(in crate::app) current: AbrFloor,
    pub(in crate::app) save_pending: bool,
}

impl DisplaySettingsState {
    /// `current` as the user sees and the saver runs it: Aurora reads as Dim
    /// on a panel that cannot do it (storage untouched).
    pub(in crate::app) fn shown(&self) -> DisplaySettings {
        if self.aurora_blocked {
            self.current.without_aurora()
        } else {
            self.current
        }
    }
}
