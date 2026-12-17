use alloc::string::String;

use crate::audio::{AbrFloor, CushionPolicy};
use crate::power::DisplaySettings;
use crate::render::volume_toast::ToastBody;
use crate::render::Instant;

use super::events::{Command, ConnectFailureReason, ConnectStep, Event, StoreStatus, VolumeSource, VolumeState};
use super::fault::{FaultKey, FaultValue};
use super::hw_button::ButtonMap;
use super::model::{decay_peak, truncate_device_name, ConnectInitiator, ConnectOutcome, ConnectOutcomeResult, DeviceEntry, OutLevelSample, ScanOwner, OUT_LEVEL_HOLD_DURATION};
use super::radio_actions;
use super::screen_id::ScreenId;
use super::usb_class::UsbClassStatus;
use super::ui_state::{HomeFace, PENDING_TIMESTAMP, WizardPhase};
use super::{App, ConnectedCodec, DeviceAddr, LinkState, PairedDevice, StreamStatus};

impl App {
    /// Folds one inbound Bluetooth-domain [`Event`] into [`BtModel`] and
    /// refreshes the root screen (`pl_ui_push_event`'s core-side
    /// implementation). `core` never acts on these itself -- it has no
    /// Bluetooth stack -- it only updates what screens read.
    pub fn handle_event(&mut self, event: Event) {
        match event {
            Event::LinkStateChanged(state) => self.set_link_state(state),
            Event::DiscoveryStateChanged { scanning } => self.set_discovering(scanning),
            Event::ConnectAttemptStarted => self.set_connecting(true),
            Event::DeviceDiscovered(device) => {
                self.add_device(device.addr, device.name, device.rssi, device.class_of_device);
            }
            Event::DevicesCleared => self.clear_devices(),
            Event::ConnectFailed { addr, reason, seq } => self.record_connect_failure(addr, reason, seq),
            Event::ConnectStepChanged(step, seq) => self.on_connect_step_changed(step, seq),
            Event::ConnectRetrying { attempt, seq } => self.on_connect_retrying(attempt, seq),
            Event::ConnectSucceeded { addr, degraded, seq } => self.on_connect_succeeded(addr, degraded, seq),
            Event::RemoteLinkUp { addr } => self.on_remote_link_up(addr),
            Event::WizardAutoDismiss => self.on_wizard_auto_dismiss(),
            Event::CodecChanged(codec) => self.set_connected_codec(codec),
            Event::StreamStatusChanged(status) => self.on_stream_status_changed(status),
            Event::ControllerState { unresponsive } => self.model.borrow_mut().controller_unresponsive = unresponsive,
            Event::StoreLoaded { status } => self.on_store_loaded(status),
            Event::PairedDeviceUpserted(device) => self.on_paired_device_upserted(device),
            Event::PairedDeviceForgotten { addr } => self.on_paired_device_forgotten(addr),
            Event::LdacSeen { addr } => self.on_ldac_seen(addr),
            Event::Ldac96kSeen { addr } => self.on_ldac_96k_seen(addr),
            Event::PairedStoreFull => self.on_paired_store_full(),
            Event::LevelsChanged { peak_l, peak_r, rms_l, rms_r } => self.on_levels_changed(peak_l, peak_r, rms_l, rms_r),
            Event::VolumeChanged { level, muted, source } => self.on_volume_changed(level, muted, source),
            Event::BatteryChanged { percent } => self.on_battery_changed(percent),
            Event::VoiceStateChanged(state) => self.on_voice_state_changed(state),
            Event::MicLevelChanged { peak, limiting } => self.on_mic_level_changed(peak, limiting),
            Event::LdacBitrateChanged { kbps } => self.on_ldac_bitrate_changed(kbps),
            Event::FaultRaised { key, value, count } => self.on_fault_raised(key, value, count),
            Event::DisplaySettingsLoaded { mode, timeout_s, saver_bright, saver_connected, saver_speed } => {
                self.set_display_settings(DisplaySettings::from_wire(mode, timeout_s).with_extras(saver_bright, saver_connected, saver_speed));
                self.mark_model_changed();
            }
            Event::CushionPolicyLoaded { policy } => {
                self.set_cushion_policy(CushionPolicy::from_wire(policy));
            }
            Event::AbrFloorLoaded { floor } => {
                self.set_abr_floor(AbrFloor::from_wire(floor));
            }
            Event::UsbClassStatus { active, committed, trial, last_result, modes_supported, last_trial, hires } => {
                self.set_usb_class_status(UsbClassStatus::from_wire(active, committed, trial, last_result, modes_supported, last_trial, hires));
            }
            Event::PhonesChanged { window_open, confirm_gen, phones } => {
                self.set_phones(super::PhonesState::from_wire(window_open, &phones).with_confirm_gen(confirm_gen));
            }
            Event::UsbClassLoaded { committed } => {
                self.set_usb_class_committed(committed);
            }
            Event::AudioWarningsLoaded { on } => {
                self.set_audio_warnings(on == 1);
            }
            Event::UsbHideLoaded { on } => {
                self.set_usb_hide(on == 1);
            }
            Event::PhoneControlLoaded { on } => {
                self.set_phone_control(on != 0);
            }
            Event::ButtonMapLoaded { single, double, hold } => {
                self.set_button_map(ButtonMap::from_wire([single, double, hold]));
            }
            Event::ScreenBrightnessLoaded { percent } => {
                self.set_screen_brightness(crate::power::ScreenBrightness::from_wire(percent));
            }
            Event::NowPlayingSettingsLoaded { packed, view_percent, level_meter, status_bar } => {
                let settings = crate::np_settings::NowPlayingSettings::from_wire(packed).with_view_percent(view_percent);
                self.set_now_playing_settings(settings.with_level_meter(level_meter).with_status_bar(status_bar));
            }
            Event::PresetLoaded { id, blob } => self.on_preset_loaded(id, &blob),
            Event::PresetDeleted { id } => self.on_preset_deleted(id),
            Event::PresetStoreLoaded { count, status, next_id } => self.on_preset_store_loaded(count, status, next_id),
            Event::PlatformInfo(info) => self.model.borrow_mut().platform = Some(info),
        }
        self.stamp_pending_wizard_timestamp();
    }

    /// Backfills [`WizardPhase::Scanning`]/[`WizardPhase::Connecting`]'s
    /// `started` field with the real current time (`self.now_us`) if it's
    /// still [`PENDING_TIMESTAMP`] -- see that constant's doc comment for
    /// why the widget itself can't do this. Called after every
    /// [`App::handle_input`] and [`App::handle_event`], since either path
    /// can produce a freshly entered phase (`handle_input` for a direct
    /// d-pad-driven transition, `handle_event` for the `NotResponding` ->
    /// `Connecting` retry-succeeding case in [`App::on_connect_step_
    /// changed`]). A no-op whenever the current phase isn't pending (the
    /// overwhelmingly common case), or isn't `Scanning`/`Connecting` at
    /// all.
    pub(in crate::app) fn stamp_pending_wizard_timestamp(&mut self) {
        let mut phase = self.wizard_phase.borrow_mut();
        match &mut *phase {
            WizardPhase::Scanning { started } | WizardPhase::Connecting { started, .. } if *started == PENDING_TIMESTAMP => {
                *started = Instant::from_micros(self.now_us);
            }
            _ => {}
        }
    }

    /// Phase 2 -> phase 3 transition: when a GAP inquiry ends (called only
    /// from [`App::set_discovering`] on the `scanning == false` edge, i.e.
    /// a genuine [`Event::DiscoveryStateChanged`] -- not a
    /// `LinkStateChanged(Idle)`, which could also fire on a connect
    /// failure or a disconnect and spuriously flip the wizard to
    /// `NothingFound`) while the wizard is still on
    /// [`WizardPhase::Scanning`] and nothing was found, moves it to
    /// [`WizardPhase::NothingFound`]. A no-op in every other case --
    /// devices *were* found, the wizard isn't open, or it's already past
    /// phase 2.
    fn on_scan_ended_if_applicable(&mut self) {
        let mut phase = self.wizard_phase.borrow_mut();
        if matches!(*phase, WizardPhase::Scanning { .. }) && self.model.borrow().discovered.is_empty() {
            *phase = WizardPhase::NothingFound;
            drop(phase);
            self.dirty = true;
        }
    }

    /// ADA DESIGN v2 (bead `pico-link-chc3`) seq-scoped guard shared by
    /// every connect-lifecycle fold below: `true` iff `seq` is nonzero and
    /// matches [`BtModel::attempt`]'s own `seq` -- the *only* condition
    /// under which a `ConnectStepChanged`/`ConnectRetrying`/
    /// `ConnectFailed` echo is accepted. `seq == 0` (no attempt to match
    /// against -- a remote session) and a non-matching nonzero `seq` (a
    /// stale echo of a cancelled or superseded attempt, F7) both return
    /// `false`; callers that special-case `seq == 0` (`ConnectSucceeded`)
    /// check it separately before calling this.
    fn attempt_seq_matches(&self, seq: u16) -> bool {
        seq != 0 && self.model.borrow().attempt.as_ref().is_some_and(|a| a.seq == seq)
    }

    /// Folds one [`Event::ConnectStepChanged`] into [`WizardPhase`] --
    /// only meaningful while the wizard is mid-connect (`Connecting` or
    /// already surfaced as `NotResponding`, e.g. the step name changing
    /// right as a retry succeeds); silently ignored otherwise, per
    /// [`Event::ConnectStepChanged`]'s doc comment. ADA DESIGN v2: also
    /// silently ignored if `seq` doesn't match the live attempt (see
    /// [`App::attempt_seq_matches`]) -- a stray echo of a cancelled or
    /// superseded attempt must not touch the *current* attempt's step.
    fn on_connect_step_changed(&mut self, step: ConnectStep, seq: u16) {
        if !self.attempt_seq_matches(seq) {
            return;
        }
        // Design sec 13.5: the radio-session record is folded regardless
        // of which screen (if any) is open -- update it alongside
        // `WizardPhase` below, from the same event.
        if let Some(attempt) = self.model.borrow_mut().attempt.as_mut() {
            attempt.step = Some(step);
        }
        let mut phase = self.wizard_phase.borrow_mut();
        match &*phase {
            // Already `Connecting`: this is the same connect attempt
            // continuing, so its `started` carries forward unchanged.
            WizardPhase::Connecting { addr, started, .. } => {
                *phase = WizardPhase::Connecting { addr: *addr, step, started: *started };
            }
            // Coming back from `NotResponding` (which carries no
            // `started` of its own): the original attempt's start time is
            // gone, so this re-enters as pending, same as a brand-new
            // connect -- `stamp_pending_wizard_timestamp` (called by
            // `handle_event` right after this) backfills it.
            WizardPhase::NotResponding { addr, .. } => {
                *phase = WizardPhase::connecting_pending(*addr, step);
            }
            _ => {}
        }
        drop(phase);
        self.dirty = true;
    }

    /// Folds one [`Event::ConnectRetrying`] into [`WizardPhase`] -- the
    /// phase 4 -> phase 5 transition (or a further phase-5 retry
    /// incrementing its own counter), per [`Event::ConnectRetrying`]'s
    /// doc comment.
    fn on_connect_retrying(&mut self, attempt: u16, seq: u16) {
        if !self.attempt_seq_matches(seq) {
            return;
        }
        // Same "fold regardless of screen" rule as `on_connect_step_
        // changed` above.
        if let Some(session_attempt) = self.model.borrow_mut().attempt.as_mut() {
            session_attempt.retries = attempt;
        }
        let mut phase = self.wizard_phase.borrow_mut();
        match &*phase {
            WizardPhase::Connecting { addr, .. } | WizardPhase::NotResponding { addr, .. } => {
                *phase = WizardPhase::NotResponding { addr: *addr, attempt };
            }
            _ => {}
        }
        drop(phase);
        self.dirty = true;
    }

    /// Folds one [`Event::ConnectSucceeded`] into [`WizardPhase`] -- the
    /// phase 6 success outcome, from either `Connecting` or
    /// `NotResponding`.
    ///
    /// Also queues [`Command::PersistDevice { addr }`] unconditionally --
    /// `core`'s auto-reconnect/remember-this-device policy: a connect that
    /// actually succeeded is worth remembering. `addr` comes straight off
    /// the event itself (see [`Event::ConnectSucceeded`]'s doc comment for
    /// why that, not `WizardPhase`, is the source of truth: it works
    /// identically for a wizard-driven connect and the `PL_DEBUG_REMOTE`
    /// bypass, which never touches `WizardPhase` at all).
    ///
    /// Unconditional even if [`radio_actions::cancel_connect`] already
    /// concluded `BtModel::attempt` as `Cancelled` for this `addr` -- see
    /// ADA DESIGN v2 (bead `pico-link-chc3`): C's cancel is fire-and-forget,
    /// so a `ConnectSucceeded` arriving after it means the link really did
    /// come up, and that's simply a (new) successful connection, correctly
    /// overwriting `last_outcome`. An earlier address-keyed guard here
    /// (bead `pico-link-jyhk.25`) swallowed this real success and also
    /// false-dropped a headset-initiated reconnect to the same address;
    /// removed rather than kept until `chc3`'s seq-scoped suppression
    /// lands.
    fn on_connect_succeeded(&mut self, addr: [u8; 6], degraded: bool, seq: u16) {
        // ADA DESIGN v2 (bead `pico-link-chc3`): `seq == 0` is a session
        // that genuinely APPEARED -- a headset-initiated reconnect, or the
        // `PL_DEBUG_REMOTE` bypass, neither of which ever called
        // `radio_actions::connect` to record a `BtModel::attempt`. Record
        // the connected address and persist it, exactly as a local
        // success would, but touch nothing attempt/wizard-shaped: there is
        // no attempt to conclude, and forcing the wizard to `Succeeded`
        // here would pop open a success screen the user never asked for.
        self.auto_reconnect.clear();
        if seq == 0 {
            self.commands.borrow_mut().push_back(Command::PersistDevice { addr });
            self.model.borrow_mut().connected_addr = Some(addr);
            self.mark_model_changed();
            return;
        }
        // A nonzero `seq` not matching the live attempt is a stale echo
        // (F7: the attempt it belonged to was already cancelled or
        // superseded) -- drop it entirely, same as `on_connect_step_
        // changed`/`on_connect_retrying` above.
        if !self.attempt_seq_matches(seq) {
            return;
        }
        self.commands.borrow_mut().push_back(Command::PersistDevice { addr });
        {
            let mut model = self.model.borrow_mut();
            model.connected_addr = Some(addr);
            // The attempt is over -- see `BtModel::connecting`'s doc
            // comment for why this is a terminal-outcome call site rather
            // than folded generically in `set_link_state`.
            model.connecting = false;
            // Design sec 13.5: conclude the radio-session record the same
            // way `WizardPhase` concludes below -- `attempt.take()` both
            // clears it and hands back the `seq`/`addr` this outcome
            // concludes. `attempt_seq_matches` above already proved
            // `model.attempt` is `Some` with this exact `seq`.
            let concluded_seq = model.attempt.take().map_or(seq, |a| a.seq);
            model.last_outcome = Some(ConnectOutcome {
                seq: concluded_seq,
                addr,
                result: if degraded { ConnectOutcomeResult::OkDegraded } else { ConnectOutcomeResult::Ok },
                reason: None,
            });
        }
        *self.wizard_phase.borrow_mut() = WizardPhase::Succeeded { degraded };
        self.dirty = true;
    }

    /// Folds one [`Event::StoreLoaded`] -- records `status` in [`BtModel`]
    /// and runs the auto-reconnect policy: `core` decides *whether* and
    /// *which* device to reconnect to, C only loads/stages/flushes. This
    /// event carries no address -- by the time it arrives, every
    /// `Event::PairedDeviceUpserted` C pushed ahead of it (its own boot
    /// sequence's `count` records) has already folded into
    /// [`BtModel::paired`] (see [`App::on_paired_device_upserted`]), so the
    /// target is simply the highest `mru_seq` among the **bonded** devices
    /// (a keyless one -- a restored backup -- is never paged: the headphones
    /// do not know us, and the user finds it as `Needs pairing` on Devices). Queues the
    /// exact same [`Command::Connect`] a manual paired-row activation uses.
    /// Does not touch the wizard or rebuild the root screen -- this fires
    /// once at boot, before the user has done anything, and the queued
    /// `Connect` drives the same `LinkStateChanged`/`ConnectStepChanged`/
    /// `ConnectSucceeded` event flow a manual connect would, which is what
    /// actually updates the UI as the auto-reconnect proceeds.
    fn on_store_loaded(&mut self, status: StoreStatus) {
        let auto_reconnect = {
            let mut model = self.model.borrow_mut();
            model.store_status = Some(status);
            model.paired.iter().filter(|d| d.bonded).max_by_key(|d| d.mru_seq).map(|device| (device.addr, truncate_device_name(&device.name)))
        };
        if let Some((addr, name)) = auto_reconnect {
            radio_actions::connect(&self.model, &self.commands, addr, name, ConnectInitiator::AutoReconnect);
            let now = self.now_us;
            self.auto_reconnect.begin(addr, now);
        }
        self.mark_model_changed();
    }

    /// Folds one [`Event::PairedDeviceUpserted`] into [`BtModel::paired`] --
    /// update-in-place if `addr` is already known (a rename, an `mru_seq`
    /// bump), append otherwise. One of exactly two writers of `paired`
    /// (the single-writer rule -- see that event's doc comment).
    fn on_paired_device_upserted(&mut self, device: PairedDevice) {
        let echo_addr = device.addr;
        {
            let mut model = self.model.borrow_mut();
            if let Some(existing) = model.paired.iter_mut().find(|d| d.addr == device.addr) {
                *existing = device;
            } else {
                model.paired.push(device);
            }
        }
        self.restore_on_device_upserted(echo_addr);
        self.mark_model_changed();
    }

    /// Folds one [`Event::PairedDeviceForgotten`] into [`BtModel::paired`] --
    /// the other of the two writers. A no-op if `addr` isn't currently
    /// known (e.g. a stray/duplicate echo).
    fn on_paired_device_forgotten(&mut self, addr: DeviceAddr) {
        {
            let mut model = self.model.borrow_mut();
            model.paired.retain(|d| d.addr != addr);
            model.ldac_seen.retain(|a| *a != addr);
            model.ldac_96k_seen.retain(|a| *a != addr);
        }
        self.mark_model_changed();
    }

    /// Folds one [`Event::LdacSeen`] into [`BtModel::ldac_seen`].
    fn on_ldac_seen(&mut self, addr: DeviceAddr) {
        if self.model.borrow().ldac_seen.contains(&addr) {
            return;
        }
        self.model.borrow_mut().ldac_seen.push(addr);
        self.mark_model_changed();
    }

    /// Folds one [`Event::Ldac96kSeen`] into [`BtModel::ldac_96k_seen`].
    fn on_ldac_96k_seen(&mut self, addr: DeviceAddr) {
        if self.model.borrow().ldac_96k_seen.contains(&addr) {
            return;
        }
        self.model.borrow_mut().ldac_96k_seen.push(addr);
        self.mark_model_changed();
    }

    /// Folds one [`Event::PairedStoreFull`] -- see that event's and
    /// [`BtModel::store_full`]'s doc comments for why this is populated
    /// ahead of any screen actually reading it.
    fn on_paired_store_full(&mut self) {
        self.model.borrow_mut().store_full = true;
        self.dirty = true;
    }

    /// Folds one [`Event::WizardAutoDismiss`] -- pops all the way back to
    /// Home, but **only** if it's currently showing a plain (non-degraded)
    /// success **and** the pairing wizard is actually the top of the
    /// [`Navigator`] stack; see that event's doc comment for why this guard
    /// exists. Bead `pico-link-vuou`: C arms the dismiss timer on *every*
    /// successful connect -- a device-page relink, a boot auto-reconnect, a
    /// web CONNECT -- not just ones the wizard started, so `WizardPhase`
    /// alone (which fold.rs writes unconditionally regardless of which
    /// screen is open) isn't enough of a guard; without the
    /// [`ScreenId::PairingWizard`] check any of those plain successes would
    /// yank the user back to Home ~2s later from wherever they were.
    /// Calls [`crate::render::Navigator::pop_to_root`] rather than
    /// [`crate::render::Navigator::pop`] so it lands on Home, not
    /// Devices -- a no-op if the wizard isn't actually the top of the
    /// stack any more (e.g. this event arrived after the user already
    /// backed out via B), same as `pop` was.
    fn on_wizard_auto_dismiss(&mut self) {
        let wizard_on_top =
            self.navigator.depth() > 0 && self.navigator.id_at(self.navigator.depth() - 1) == Some(ScreenId::PairingWizard);
        let should_pop =
            wizard_on_top && matches!(*self.wizard_phase.borrow(), WizardPhase::Succeeded { degraded: false });
        if should_pop {
            self.navigator.pop_to_root();
            *self.wizard_phase.borrow_mut() = WizardPhase::default();
            self.model.borrow_mut().discovered.clear();
            // `pop_to_root` only restores navigation depth -- it doesn't
            // touch which of Home's two faces (`HomeFace::Status` vs
            // `HomeFace::Menu`) is showing. The user reached the wizard via
            // Home's Menu face (Home -> A -> Devices -> pair), so without
            // this the auto-dismiss silently landed back on the
            // Bluetooth/Settings list instead of the hero -- which is the
            // entire point of auto-dismissing: showing the codec just paired.
            *self.home_face.borrow_mut() = HomeFace::Status;
            self.dirty = true;
        }
    }

    /// Records the Bluetooth link's coarse lifecycle state and refreshes
    /// the devices screen's scan-row sublabel to match. Also reachable
    /// directly (not just via [`App::handle_event`]) since it's a natural
    /// unit for tests and for [`App::record_connect_failure`] to reuse.
    ///
    /// Also clears [`BtModel::connected_codec`] whenever `state` isn't
    /// [`LinkState::Connected`] -- a stale codec word surviving a
    /// disconnect is worse than `NO LINK`. Deliberately keyed off the
    /// link state itself rather than a dedicated disconnect event: every
    /// path off `Connected` already flows through this one method, so
    /// this can't race with a disconnect notification C forgot to send,
    /// and it needs zero new firmware plumbing in `bt.c`.
    ///
    /// [`BtModel::link_state`] has exactly one writer: this method -- see
    /// [`App::record_connect_failure`]. See [`LinkState`]'s doc comment
    /// for why narrowing the type, not relaxing this method's
    /// clear-on-not-`Connected` rule, is what fixed the "a scan wipes the
    /// connected model" bug.
    pub fn set_link_state(&mut self, state: LinkState) {
        {
            let mut model = self.model.borrow_mut();
            model.link_state = state;
            if state == LinkState::Connected {
                self.auto_reconnect.clear();
            }
            if state != LinkState::Connected {
                model.connected_codec = None;
                // `connected_addr` follows the exact same lifecycle as
                // `connected_codec`, for the same reason -- see
                // `BtModel::connected_addr`'s doc comment.
                model.connected_addr = None;
                // `out_level` follows the exact same lifecycle for the
                // exact same reason -- see `BtModel::out_level`'s doc
                // comment.
                model.out_level = None;
                // `ldac_live_kbps` follows the exact same lifecycle for
                // the exact same reason -- see `BtModel::ldac_live_kbps`'s
                // doc comment.
                model.ldac_live_kbps = None;
                // `battery` follows the same lifecycle: a stale level
                // surviving a disconnect or device switch would show the
                // old headphones' charge on the new ones.
                model.battery = None;
                super::voice::clear_voice_on_link_down(&mut model);
                // Deliberately NOT `model.connecting = false` here --
                // `connecting` is a third, independent axis (see
                // `BtModel::connecting`'s doc comment). In the future
                // device-switch flow the old link (A) drops mid-attempt
                // (`LinkStateChanged(Idle)` for A) while the attempt at B
                // continues; clearing `connecting` on every non-`Connected`
                // link state would end the attempt's Busy glyph right when
                // it's most true. Only a terminal attempt outcome --
                // `Connected`, `ConnectSucceeded`, or `ConnectFailed` --
                // clears it, each at its own call site.
            } else {
                model.connecting = false;
            }
        }
        self.mark_model_changed();
    }

    /// Records whether the radio is running an inquiry. The SECOND,
    /// independent axis -- deliberately does NOT touch
    /// [`BtModel::link_state`] and does NOT clear any connected-model
    /// field: an inquiry does not disconnect A2DP.
    /// [`BtModel::discovering`] has exactly one writer: this method.
    pub fn set_discovering(&mut self, scanning: bool) {
        {
            let mut model = self.model.borrow_mut();
            model.discovering = scanning;
            if !scanning {
                // Design sec 13.5/13.7: the owner claim
                // (`radio_actions::start_scan`) is only ever valid while an
                // inquiry is genuinely running -- the moment it ends
                // (naturally or via `CancelScan`), nobody owns the radio
                // any more, or a stale `Host`/`Device` claim would block
                // the *other* side's next `SCAN_START` forever.
                model.scan_owner = ScanOwner::None;
            }
        }
        if !scanning {
            self.on_scan_ended_if_applicable();
        }
        self.pair_new_on_discovering(scanning);
        self.mark_model_changed();
    }

    /// Records whether a connect attempt is currently in flight. The
    /// THIRD, independent axis (bead `pico-link-0cq2`) -- deliberately does
    /// NOT touch [`BtModel::link_state`] or clear any connected-model
    /// field: an attempt targeting a second device must not disturb a link
    /// to a first that's already up. [`BtModel::connecting`] has exactly
    /// one writer: this method.
    pub fn set_connecting(&mut self, connecting: bool) {
        self.model.borrow_mut().connecting = connecting;
        self.mark_model_changed();
    }

    /// Records the live A2DP link's negotiated codec (or a renegotiation)
    /// and refreshes the Home hero widget to match. See
    /// [`ConnectedCodec`]'s doc comment for why `core` treats
    /// `word`/`nominal_bitrate_bps` as opaque, already-decided display
    /// data rather than deriving them from codec identity itself.
    pub fn set_connected_codec(&mut self, codec: ConnectedCodec) {
        {
            let mut model = self.model.borrow_mut();
            // A renegotiation away from LDAC (or a fresh connect that isn't
            // LDAC at all) must drop the previous stream's live figure --
            // `ldac_live_kbps` is only ever meaningful for the codec it was
            // measured on, and a stale reading surviving a codec change
            // would show under the wrong hero word.
            if codec.word != "LDAC" {
                model.ldac_live_kbps = None;
            }
            model.connected_codec = Some(codec);
        }
        self.mark_model_changed();
    }

    /// Folds one [`Event::StreamStatusChanged`] into [`BtModel::stream_status`].
    pub fn on_stream_status_changed(&mut self, status: StreamStatus) {
        if self.model.borrow().stream_status == Some(status) {
            return;
        }
        self.model.borrow_mut().stream_status = Some(status);
        self.mark_model_changed();
    }

    /// Folds one [`Event::VolumeChanged`] reading into [`BtModel::volume`].
    /// Calls [`App::mark_model_changed`] like every other `BtModel`-mutating
    /// fold, so a future screen can rely on that convention rather than
    /// each one deciding for itself whether a redraw is warranted.
    pub fn on_volume_changed(&mut self, level: u8, muted: bool, source: VolumeSource) {
        {
            let mut model = self.model.borrow_mut();
            let volume = VolumeState { level, muted, source };
            // A reading that shows the same percent and mute as the current
            // one is a re-send (a Mac repeats the value on play/pause, with a
            // different source): keep the old reading and source, so no
            // hero change, toast, step stamp or repaint.
            if model.volume.is_some_and(|old| old.is_same_reading(&volume)) {
                return;
            }
            if model.volume.is_some_and(|old| old.percent() != volume.percent()) {
                model.volume_stepped_at = Some(Instant::from_micros(self.now_us));
            }
            // The toast starts when the drawn body changes (percent, mute, or
            // the words' source), eligible or not; a first reading never does.
            if model.volume.is_some_and(|old| ToastBody::of(&old) != ToastBody::of(&volume)) {
                self.volume_toast_clock.note_change(Instant::from_micros(self.now_us));
            }
            model.volume = Some(volume);
        }
        self.mark_model_changed();
    }

    /// Folds one [`Event::BatteryChanged`] reading into [`BtModel::battery`].
    /// A value above 100 is not a percentage and is treated as unknown.
    /// Marks the model changed only when the value actually differs, so a
    /// source that re-reports the same level every few seconds costs no
    /// repaint.
    pub fn on_battery_changed(&mut self, percent: Option<u8>) {
        let percent = percent.filter(|p| *p <= 100);
        {
            let mut model = self.model.borrow_mut();
            if model.battery == percent {
                return;
            }
            model.battery = percent;
        }
        self.mark_model_changed();
    }

    /// Folds one [`Event::LdacBitrateChanged`] reading into
    /// [`BtModel::ldac_live_kbps`] -- see that field's doc comment for the
    /// "never snapped to the ladder" rule. Marks the app dirty so Home's
    /// bitrate line and the device page's `QUALITY` row (its Adaptive
    /// trailing note) both pick up the new figure the same frame it
    /// arrives, via their own live `Widget::sync` reads.
    pub fn on_ldac_bitrate_changed(&mut self, kbps: u32) {
        self.model.borrow_mut().ldac_live_kbps = Some(kbps);
        self.mark_model_changed();
    }

    /// Folds one [`Event::FaultRaised`] reading into
    /// [`BtModel::fault_log`]. Uses `self.now_us` (the FFI seam's own
    /// stored clock, see [`App::tick`]'s doc comment) rather than taking a
    /// clock parameter -- the same convention [`App::on_levels_changed`]'s
    /// peak-hold already uses. Calls [`App::mark_model_changed`] like every
    /// other `BtModel`-mutating fold, so a future screen can rely on that
    /// convention rather than each one deciding for itself whether a
    /// redraw is warranted.
    pub fn on_fault_raised(&mut self, key: FaultKey, value: Option<FaultValue>, count: u16) {
        let now = Instant::from_micros(self.now_us);
        self.model.borrow_mut().fault_log.record(key, now, value, count);
        self.mark_model_changed();
    }

    /// Runs `f` against the live [`NowPlaying`](crate::app::now_playing::NowPlaying)
    /// model with the app clock's `now`, then marks the model changed so
    /// Home's track block re-projects (bead `pico-link-24wp.4`). The single
    /// mutation seam the iface-6 feed and the golden fixtures share.
    pub fn with_now_playing<R>(&mut self, f: impl FnOnce(&mut crate::app::now_playing::NowPlaying, Instant) -> R) -> R {
        let now = Instant::from_micros(self.now_us);
        let r = f(&mut self.model.borrow_mut().now_playing, now);
        self.mark_model_changed();
        r
    }

    #[cfg(test)]
    pub(crate) fn model_now_playing_for_test(&self) -> crate::app::now_playing::NowPlaying {
        self.model.borrow().now_playing.clone()
    }

    /// Mirrors the host helper's model (owned by the FFI layer, fed by the
    /// iface-7 `NP_PUT` path) into the app's own now-playing model -- the one
    /// Home and the idle view read. A no-op (no dirty) when nothing differs.
    pub fn sync_now_playing_from(&mut self, src: &crate::app::now_playing::NowPlaying) {
        // Lease refreshes (`last_seen`) change no pixel: store them (the
        // lease must stay alive) but only mark dirty when a drawn field moved.
        let changed = !self.model.borrow().now_playing.drawn_eq(src);
        if *src != self.model.borrow().now_playing {
            self.model.borrow_mut().now_playing = src.clone();
        }
        if changed {
            self.mark_model_changed();
        }
    }

    /// Folds one [`Event::LevelsChanged`] reading into
    /// [`BtModel::out_level`] and refreshes the Home hero widget's meter.
    /// Also updates the per-channel peak-hold cap:
    /// a channel's hold value tracks the highest peak seen, and only
    /// drops back down once [`OUT_LEVEL_HOLD_DURATION`] has passed since
    /// it was last set to a new maximum -- the conventional VU-meter
    /// "peak stays pinned briefly, then releases" behaviour, decided once
    /// here (at fold time, using `self.now_us`) rather than re-computed
    /// every render frame (see [`OutLevelSample`]'s doc comment for why
    /// render-time decay isn't an option for a `&self`-rendered widget).
    // `l`/`r` channel-suffixed bindings are the domain vocabulary this
    // whole feature uses (matches `OutLevelSample`'s own field names) --
    // clippy::similar_names' false positive on stereo L/R naming.
    #[allow(clippy::similar_names)]
    pub fn on_levels_changed(&mut self, peak_l: u8, peak_r: u8, rms_l: u8, rms_r: u8) {
        let now = Instant::from_micros(self.now_us);
        let prev_out_level = self.model.borrow().out_level;
        let (prev_hold_l, prev_hold_l_at, prev_hold_r, prev_hold_r_at) = match prev_out_level {
            Some(sample) => (sample.hold_l, sample.hold_l_at, sample.hold_r, sample.hold_r_at),
            None => (0, now, 0, now),
        };
        let (hold_l, hold_l_at) = if peak_l >= prev_hold_l || now.saturating_duration_since(prev_hold_l_at) >= OUT_LEVEL_HOLD_DURATION {
            (peak_l, now)
        } else {
            (prev_hold_l, prev_hold_l_at)
        };
        let (hold_r, hold_r_at) = if peak_r >= prev_hold_r || now.saturating_duration_since(prev_hold_r_at) >= OUT_LEVEL_HOLD_DURATION {
            (peak_r, now)
        } else {
            (prev_hold_r, prev_hold_r_at)
        };
        // Release-ballistic attack anchor -- anchors on peak, not rms,
        // since the bar itself draws peak, so the ballistic must decay the
        // same quantity it draws or the displayed bar and its decay drift
        // apart: decay the previous anchor to "now" and compare against
        // the fresh peak sample. If the fresh sample is at or above that
        // decayed value, this is a rise -- attack is instantaneous, so the
        // anchor jumps straight to the new sample. Otherwise the anchor is
        // left exactly as it was, so the render-time decay in
        // `crate::render::hero` continues gliding down from the same
        // point instead of re-anchoring (and thus flattening the release
        // curve) on every quieter sample.
        let (prev_anchor_l, prev_anchor_l_at, prev_anchor_r, prev_anchor_r_at) = match prev_out_level {
            Some(sample) => (sample.attack_peak_l, sample.attack_peak_l_at, sample.attack_peak_r, sample.attack_peak_r_at),
            None => (0, now, 0, now),
        };
        let decayed_l = decay_peak(prev_anchor_l, now.saturating_duration_since(prev_anchor_l_at));
        let (attack_peak_l, attack_peak_l_at) =
            if peak_l >= decayed_l { (peak_l, now) } else { (prev_anchor_l, prev_anchor_l_at) };
        let decayed_r = decay_peak(prev_anchor_r, now.saturating_duration_since(prev_anchor_r_at));
        let (attack_peak_r, attack_peak_r_at) =
            if peak_r >= decayed_r { (peak_r, now) } else { (prev_anchor_r, prev_anchor_r_at) };
        self.model.borrow_mut().out_level = Some(OutLevelSample {
            peak_l,
            peak_r,
            rms_l,
            rms_r,
            hold_l,
            hold_r,
            hold_l_at,
            hold_r_at,
            received_at: now,
            attack_peak_l,
            attack_peak_r,
            attack_peak_l_at,
            attack_peak_r_at,
        });
        self.mark_model_changed();
    }

    /// Adds (or, if `addr` is already known, updates the name/rssi of) one
    /// discovered device and refreshes the devices screen. Update-in-place
    /// rather than appending a duplicate row: BTstack's inquiry reports the
    /// same device repeatedly as its RSSI/name resolve.
    pub fn add_device(&mut self, addr: [u8; 6], name: String, rssi: i8, class_of_device: u32) {
        {
            let mut model = self.model.borrow_mut();
            if let Some(existing) = model.discovered.iter_mut().find(|d| d.addr == addr) {
                existing.name = name;
                existing.rssi = rssi;
                existing.class_of_device = class_of_device;
            } else {
                model.discovered.push(DeviceEntry { addr, name, rssi, class_of_device });
            }
        }
        self.mark_model_changed();
    }

    /// Clears the discovered-device list, e.g. at the start of a fresh
    /// scan.
    pub fn clear_devices(&mut self) {
        self.model.borrow_mut().discovered.clear();
        self.mark_model_changed();
    }

    /// Records a failed connect attempt with its [`ConnectFailureReason`]
    /// and ends the attempt (`connecting -> false`) -- but, as of bead
    /// `pico-link-0cq2`, deliberately does NOT touch [`BtModel::link_state`]
    /// any more. It used to unconditionally force the link back to
    /// [`LinkState::Idle`], which was the bug: a failed attempt at device B
    /// while device A's link was already up wiped A's connected model out
    /// from under it, even though the radio never touched A. `link_state`
    /// is now written only by genuine firmware link reports
    /// ([`App::set_link_state`], via [`Event::LinkStateChanged`]) -- a
    /// future screen deciding whether to offer a retry reads
    /// `reason.retryable()` off `BtModel::last_connect_failure`, not the
    /// link state.
    ///
    /// ADA DESIGN v2 (bead `pico-link-chc3`): `seq` gates `BtModel::attempt`/
    /// `last_outcome`/the wizard exactly as [`App::on_connect_step_
    /// changed`]'s does -- `seq == 0` (no core attempt to fail; C logs it,
    /// `core` has no failure to attribute) and a non-matching nonzero `seq`
    /// (a stale echo, F7) are both no-ops on those three; `last_connect_
    /// failure` is set unconditionally regardless of `seq`, since it is
    /// deliberately not attempt-scoped (see its own doc comment: "a future
    /// screen deciding whether to offer a retry").
    pub fn record_connect_failure(&mut self, addr: [u8; 6], reason: ConnectFailureReason, seq: u16) {
        self.model.borrow_mut().last_connect_failure = Some((addr, reason));
        // ADA DESIGN v2 (bead `pico-link-chc3`), mirroring `on_connect_
        // succeeded`'s `seq == 0` early return: a remote-initiated or
        // `PL_DEBUG_REMOTE`-bypass failure never called
        // `radio_actions::connect` to record a `BtModel::attempt`, so there
        // is no attempt to conclude and no wizard screen to flip to
        // `Failed` on the user's behalf -- doing so anyway (the bug this
        // comment replaces) could force `wizard_phase` to `Failed` even
        // with no attempt in flight and no wizard open. `last_connect_
        // failure` above is the one deliberately non-attempt-scoped
        // exception (see its own doc comment).
        if seq == 0 {
            self.mark_model_changed();
            return;
        }
        if !self.attempt_seq_matches(seq) {
            self.mark_model_changed();
            return;
        }
        let auto_attempt = self.model.borrow().attempt.is_some_and(|a| a.initiator == ConnectInitiator::AutoReconnect);
        {
            let mut model = self.model.borrow_mut();
            // Design sec 13.5: conclude the radio-session record --
            // `attempt_seq_matches` above already proved `model.attempt`
            // is `Some` with this exact `seq` when `seq != 0`; `seq == 0`
            // falls back to `0` (there was nothing to conclude).
            let concluded = model.attempt.take();
            model.failed_step = concluded.and_then(|a| a.step);
            let concluded_seq = concluded.map_or(seq, |a| a.seq);
            model.last_outcome = Some(ConnectOutcome { seq: concluded_seq, addr, result: ConnectOutcomeResult::Failed, reason: Some(reason) });
        }
        self.set_connecting(false);
        if auto_attempt {
            let outcome_seq = self.model.borrow().last_outcome.map_or(0, |o| o.seq);
            self.auto_reconnect_attempt_failed(addr, reason, outcome_seq);
        }
        // Phase 4/5 -> phase 6 (failure outcome). Unconditional (not
        // gated on the wizard currently being open/mid-connect): a stray
        // `ConnectFailed` with the wizard closed or already past this
        // attempt just sets a phase nothing is currently rendering, which
        // is harmless and gets overwritten the next time the wizard opens
        // (`build_devices_screen`'s "Pair new headphones" row activation
        // resets it to `WizardPhase::scanning_pending`).
        *self.wizard_phase.borrow_mut() = WizardPhase::Failed { addr, reason };
        self.mark_model_changed();
    }

    /// Folds one [`Event::PresetLoaded`] into [`App::presets`] -- bead
    /// `pico-link-ryw.5`, design sec 2.2/3.2. Uses
    /// [`crate::dsp::PresetStore::load`]'s incremental insert (explicit
    /// `id`, never reallocated) rather than
    /// [`crate::dsp::PresetStore::from_loaded`]'s batch constructor: this
    /// same event fires one-at-a-time both during C's boot push (ahead of
    /// [`Event::PresetStoreLoaded`]) and as a live
    /// [`Command::SavePreset`] echo well after boot, and both need "insert
    /// this one id now," not "rebuild the whole store and lose every
    /// other already-loaded preset." `blob` is decoded with
    /// [`crate::dsp::preset::Preset::from_wire`]'s per-field-fallback
    /// discipline -- a corrupt or short blob degrades that one preset
    /// rather than dropping the whole load.
    fn on_preset_loaded(&mut self, id: u16, blob: &[u8]) {
        let preset = crate::dsp::preset::Preset::from_wire(blob);
        self.presets.borrow_mut().load(id, preset);
        // Bead `pico-link-ryw.14` (Ada's preset-id-allocation contract):
        // `core` allocates every preset id itself before queuing a
        // `SavePreset`, so `editor_preset_id` is never `Some(0)`/pending any
        // more -- this echo needs no adoption step, it's simply the truth
        // echo confirming (or, on a refused save, correcting) what flash
        // now holds for `id`.
        //
        // Bead `pico-link-jyhk.18` (design section 3): this echo is also
        // "flash truth changed" for `id`, so it doubles as the
        // optimistic-concurrency token a future `SAVE`'s `base_seq` check
        // reads -- see `App::preset_persisted_seq`'s doc comment.
        let seq = self.preset_persisted_seq.entry(id).or_insert(0);
        *seq = seq.wrapping_add(1);
        self.restore_on_preset_loaded(id);
        self.mark_model_changed();
    }

    /// Folds one [`Event::PresetDeleted`] into [`App::presets`] -- the
    /// [`Command::DeletePreset`] echo, a real deletion C's flash store
    /// performed. Per design sec 2.4, this deliberately does NOT touch
    /// any [`PairedDevice::preset_id`] that referenced `id` -- a dangling
    /// reference resolves to Off by construction (see
    /// [`crate::dsp::PresetStore::resolve`]'s doc comment), so no
    /// up-to-8-device rewrite belongs here.
    fn on_preset_deleted(&mut self, id: u16) {
        self.presets.borrow_mut().delete(id);
        // The id is never reallocated (see `PresetStore::delete`'s doc
        // comment), so its `persisted_seq` entry is simply dead weight from
        // here on -- drop it rather than let it accumulate forever for an
        // id nothing will ever look up again.
        self.preset_persisted_seq.remove(&id);
        self.restore_on_preset_deleted(id);
        self.mark_model_changed();
    }

    /// Folds one [`Event::PresetStoreLoaded`] -- the terminator of C's
    /// boot-time `count` x [`Event::PresetLoaded`] push sequence, same
    /// shape [`App::on_store_loaded`] is for the paired-device store.
    /// Unlike that method, there is no reconnect-style policy decision to
    /// make here -- every loaded preset already folded into
    /// [`App::presets`] via [`Self::on_preset_loaded`] by the time this
    /// arrives.
    ///
    /// Bead `pico-link-ryw.14` (Ada's preset-id-allocation contract): also
    /// raises [`PresetStore`]'s allocator past C's own high-water mark
    /// (`next_id`, the id C's flash allocator would hand out next) via
    /// [`PresetStore::raise_next_id`], and flips [`App::presets_ready`] --
    /// until this arrives, no creation path (New effect, import) is allowed
    /// to allocate an id, because it could alias one C already holds. See
    /// [`App::presets_ready`]'s doc comment. `count`/`status` themselves
    /// are not yet read by anything else (no preset-store-health screen
    /// exists), same "not yet read" status [`Event::StoreLoaded`]'s own
    /// `count` field once had.
    fn on_preset_store_loaded(&mut self, count: u16, status: StoreStatus, next_id: u16) {
        let _ = (count, status);
        self.presets.borrow_mut().raise_next_id(next_id);
        *self.presets_ready.borrow_mut() = true;
        self.mark_model_changed();
    }
}
