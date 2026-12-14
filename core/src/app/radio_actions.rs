//! One action function per Bluetooth-radio verb -- design
//! `.planning/design/2026-09-27-iface6-eq-management-protocol.md` sec
//! 13.5: "device call sites switch to them with no behaviour change ...
//! host ops call the same helpers. This is the 'reuse the device's flows'
//! guarantee, enforced by code shape rather than review vigilance."
//!
//! Every function here does exactly what its device-screen call site used
//! to do inline: queue the one [`Command`] C already services, and fold
//! the radio-session bookkeeping ([`BtModel::scan_owner`]/`scan_seq`/
//! `attempt`) that a future web `GET_RADIO` snapshot (design sec 13.4,
//! bead `pico-link-jyhk.27`) will read. Deliberately thin: gating (store
//! full, device busy, radio busy, ...) is a *caller* concern -- the
//! device screens already gate before calling these (e.g. `build_devices_
//! screen`'s capacity check before `start_scan`), and the future `HOST_OP`
//! handlers (bead `pico-link-jyhk.26`) will gate the same way before
//! calling the same functions, returning an `OpError` instead of pushing
//! the screen the device UI would. Neither caller's gating logic belongs
//! here, or the other caller would inherit UI-shaped or wire-shaped
//! assumptions it has no business depending on.
//!
//! Takes the shared `model`/`commands` handles explicitly (not `&App`):
//! every call site already holds its own clones of exactly these two
//! `Rc<RefCell<_>>`s (see [`crate::app::ModelHandle`]'s doc comment), and a
//! future `HOST_OP` dispatcher will too, via `App`'s own fields -- neither
//! needs (or should gain) a path to the rest of `App`.

use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::string::String;
use core::cell::RefCell;

use super::codec_pref::{codec_name, effective_codec};
use super::events::Command;
use super::hw_button::LedCue;
use super::model::{
    is_audio_sink, truncate_device_name, ConnectAttempt, ConnectInitiator, ConnectOutcome, ConnectOutcomeResult, DeviceEntry,
    ScanOwner, MAX_PAIRED_DEVICES,
};
use super::{App, DeviceAddr, ModelHandle};

/// SCAN_START (design sec 13.3, op 7). Clears the previous scan's results,
/// claims [`ScanOwner`] for `origin`, bumps [`BtModel::scan_seq`], and
/// queues [`Command::StartScan`] -- exactly what `build_devices_screen`'s
/// "Pair new headphones" row and [`crate::render::wizard`]'s `NothingFound`
/// re-scan used to do inline, plus the new bookkeeping.
///
/// Callers gate first: the device screens already refuse to call this at
/// [`super::model::MAX_PAIRED_DEVICES`] capacity or while a wizard/attempt
/// holds the radio; a future `HOST_OP` SCAN_START handler must do the same
/// (`NOT_READY`/`PAIRED_FULL`/`DEVICE_BUSY`/`RADIO_BUSY`, design sec
/// 13.3) before ever reaching here. This function does not re-check any of
/// that, nor does it check "already scanning" -- a caller that wants
/// SCAN_START's idempotent "already discovering with owner Host: no-op"
/// rule implements that check itself before calling.
///
/// The one exception: an in-flight [`ConnectInitiator::AutoReconnect`]
/// attempt is cancelled first (bead `pico-link-drqr`) -- asking to scan is
/// an explicit choice, and it wins over the unasked-for boot reconnect.
pub(crate) fn start_scan(model: &ModelHandle, commands: &Rc<RefCell<VecDeque<Command>>>, origin: ScanOwner) {
    let auto_reconnect = model.borrow().attempt.filter(|a| a.initiator == ConnectInitiator::AutoReconnect);
    if let Some(attempt) = auto_reconnect {
        cancel_connect(model, commands, attempt.addr);
    }
    {
        let mut model = model.borrow_mut();
        model.discovered.clear();
        model.scan_owner = origin;
        model.bump_scan_seq();
    }
    commands.borrow_mut().push_back(Command::StartScan);
}

/// SCAN_STOP (design sec 13.3, op 8) / the wizard's B-during-`Scanning`
/// cancel. Queues [`Command::CancelScan`] -- [`BtModel::scan_owner`] is
/// left untouched here (a cancel is a *request*; the owner clears only
/// once the inquiry genuinely ends, i.e. [`App::set_discovering`]'s
/// `scanning == false` edge, same "echo, not the request" discipline every
/// other `Command`/`Event` pair in this crate follows).
pub(crate) fn cancel_scan(commands: &Rc<RefCell<VecDeque<Command>>>) {
    commands.borrow_mut().push_back(Command::CancelScan);
}

/// CONNECT (design sec 13.3, op 9) / every device-driven "connect to this
/// address" site (the devices screen's paired-row switch, the wizard's
/// scan-row pick and its phase 5/6 retry, the device page's relink, and
/// [`App::on_store_loaded`]'s auto-reconnect). Records a fresh
/// [`ConnectAttempt`] in [`BtModel::attempt`] -- `seq`/`addr`/`initiator`
/// are known here, before C has echoed anything back, which is exactly why
/// this (not a folded [`Event`]) is where `attempt` starts existing -- and
/// queues [`Command::Connect`].
///
/// Callers gate first (paired-device-full, device/radio busy, resolving
/// `addr` against `paired`/the scan list rather than trusting a caller-
/// supplied name -- design sec 13.3's CONNECT semantics), same division of
/// responsibility as [`start_scan`]'s doc comment describes.
///
/// Last choice wins: replacing an in-flight attempt needs no
/// `CancelConnect` from here. The old attempt's echoes are dropped by seq,
/// and C preempts its radio work when this `Connect` arrives (and, for the
/// same address, adopts it under the new seq).
pub(crate) fn connect(model: &ModelHandle, commands: &Rc<RefCell<VecDeque<Command>>>, addr: DeviceAddr, name: String, initiator: ConnectInitiator) {
    let seq = {
        let mut model = model.borrow_mut();
        let seq = model.bump_attempt_seq();
        model.attempt = Some(ConnectAttempt { seq, addr, initiator, step: None, retries: 0 });
        model.repair_attempt = model.paired.iter().any(|d| d.addr == addr && !d.bonded);
        seq
    };
    commands.borrow_mut().push_back(Command::Connect { addr, name, seq });
}

/// Design sec 13.3's `CANCEL_CONNECT` semantics / the wizard's B-during-
/// `Connecting`/`NotResponding` cancel (mirrors [`cancel_scan`]'s doc
/// comment shape). Unlike `cancel_scan`, this concludes
/// [`BtModel::attempt`] *immediately*, rather than waiting for a C echo:
/// `Command::CancelConnect` is fire-and-forget (firmware `bt.c`'s
/// `PL_COMMAND_TAG_CANCEL_CONNECT` handler, branch `bd-pico-link-chc3`, only
/// pushes `LinkStateChanged(Idle)` back, which [`App::set_link_state`]
/// doesn't treat as an attempt-concluding signal -- it's a *third*,
/// independent axis, see that method's doc comment) -- so if `core` waited
/// for a C echo to conclude the attempt, a cancelled attempt would sit in
/// `BtModel::attempt` forever and a `GET_RADIO` snapshot would report a
/// phantom in-flight connect indefinitely.
///
/// Records the conclusion in [`BtModel::last_outcome`]
/// ([`ConnectOutcomeResult::Cancelled`]). A late [`Event::ConnectSucceeded`]
/// for the attempt just cancelled is genuinely a stray echo of *this*
/// `seq` and is dropped by `fold.rs`'s seq-scoped guard (ADA DESIGN v2, bead
/// `pico-link-chc3`) -- distinct from a headset-initiated reconnect to the
/// same address, which always arrives as `seq == 0` and is never suppressed.
/// The address-keyed `cancelled_attempt` marker this function used to write
/// before `chc3` was removed for exactly that ambiguity: it could not tell
/// the two apart.
///
/// `Command::CancelConnect` carries the cancelled attempt's `seq` (`0` if
/// there was no attempt in flight -- see [`Event::ConnectFailed::seq`]'s
/// doc comment for why `0` is always a safe no-op on the C side). A no-op
/// on `BtModel::attempt`/`last_outcome` if there is no attempt in flight
/// (e.g. a stray B press after the attempt already concluded on its own)
/// -- `Command::CancelConnect` is still queued regardless, since C's own
/// state is the one source of truth for whether there's anything left to
/// cancel.
pub(crate) fn cancel_connect(model: &ModelHandle, commands: &Rc<RefCell<VecDeque<Command>>>, addr: DeviceAddr) {
    let seq = {
        let mut model = model.borrow_mut();
        if let Some(attempt) = model.attempt.take() {
            // `LinkStateChanged(Idle)`, C's only echo, deliberately leaves
            // this flag alone.
            model.connecting = false;
            model.last_outcome =
                Some(ConnectOutcome { seq: attempt.seq, addr: attempt.addr, result: ConnectOutcomeResult::Cancelled, reason: None });
            attempt.seq
        } else {
            0
        }
    };
    commands.borrow_mut().push_back(Command::CancelConnect { addr, seq });
}

/// DISCONNECT (design sec 13.3, op 10) / the device page's X on the
/// connected device. `Command::Disconnect` carries no address (see that
/// variant's doc comment) -- a caller-side `addr == connected_addr` check
/// is the intent guard, not anything this function enforces.
pub(crate) fn disconnect(commands: &Rc<RefCell<VecDeque<Command>>>) {
    commands.borrow_mut().push_back(Command::Disconnect);
}

/// FORGET (design sec 13.3, op 11) / the devices screen's X-then-confirm
/// and pick-one-to-forget flows. `core` does not remove `addr` from
/// [`BtModel::paired`] here -- see [`Command::ForgetDevice`]'s doc comment
/// for the single-writer rule this preserves.
pub(crate) fn forget(commands: &Rc<RefCell<VecDeque<Command>>>, addr: DeviceAddr) {
    commands.borrow_mut().push_back(Command::ForgetDevice { addr });
}

/// Whether storing `codec_id` for `addr` changes the codec of its live
/// stream, so that applying it needs a reconnect.
pub(crate) fn codec_change_needs_reconnect(model: &ModelHandle, addr: DeviceAddr, codec_id: u8) -> bool {
    let model = model.borrow();
    if model.connected_addr != Some(addr) {
        return false;
    }
    let target = model.paired.iter().find(|d| d.addr == addr).and_then(|d| effective_codec(codec_id, d.codecs)).and_then(codec_name);
    target.is_some_and(|name| model.connected_codec.as_ref().is_some_and(|c| c.word != name))
}

/// SET_DEVICE_CODEC (op 23) / the `CODEC` picker's `A`. Returns `true` when
/// it started a reconnect, recorded in [`BtModel::attempt`] like
/// [`connect`]. Callers gate on radio busy first.
pub(crate) fn set_codec(
    model: &ModelHandle,
    commands: &Rc<RefCell<VecDeque<Command>>>,
    addr: DeviceAddr,
    codec_id: u8,
    initiator: ConnectInitiator,
) -> bool {
    let seq = if codec_change_needs_reconnect(model, addr, codec_id) {
        let mut model = model.borrow_mut();
        let seq = model.bump_attempt_seq();
        model.attempt = Some(ConnectAttempt { seq, addr, initiator, step: None, retries: 0 });
        model.repair_attempt = false;
        seq
    } else {
        0
    };
    commands.borrow_mut().push_back(Command::SetDeviceCodec { addr, codec_id, seq });
    seq != 0
}

/// SET_DEVICE_QUALITY (design sec 13.3, op 12) / the `QUALITY` picker's
/// `A` handler. Applies live, no confirm -- see [`Command::
/// SetDeviceLdacQuality`]'s doc comment.
pub(crate) fn set_quality(commands: &Rc<RefCell<VecDeque<Command>>>, addr: DeviceAddr, ldac_quality: u8) {
    commands.borrow_mut().push_back(Command::SetDeviceLdacQuality { addr, ldac_quality });
}

/// Auto-pick ignores anything weaker, to avoid grabbing a neighbour's headset.
pub(crate) const PAIR_NEW_RSSI_FLOOR_DBM: i8 = -70;
/// A scan that has not ended by now never will (the inquiry runs 29.4 s, after
/// up to 3 s of suspending the audio).
pub(crate) const PAIR_NEW_SCAN_TIMEOUT_US: u64 = 40_000_000;
/// Nobody picks in the button flow, so it ends the search itself once there is
/// a candidate and the neighbours have had this long to answer.
pub(crate) const PAIR_NEW_PICK_AFTER_US: u64 = 10_000_000;

/// The hardware button's "pair new headphones" flow: scan, pick, connect.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PairNew {
    #[default]
    Idle,
    /// `running` once C reports the inquiry started, so an unrelated earlier
    /// "not discovering" report cannot end it.
    Scanning { scan_seq: u16, started_us: u64, running: bool, ending: bool },
    Connecting { seq: u16, addr: DeviceAddr },
}

impl PairNew {
    pub(crate) fn active(self) -> bool {
        self != PairNew::Idle
    }
}

/// The strongest audio device in range other than the connected one. An
/// unknown class is not audio here (unlike the pick list, nobody is looking),
/// and an RSSI of 0 means the controller reported none.
pub(crate) fn pick_new_headphones(discovered: &[DeviceEntry], connected: Option<DeviceAddr>) -> Option<&DeviceEntry> {
    discovered
        .iter()
        .filter(|d| d.class_of_device != 0 && is_audio_sink(d.class_of_device))
        .filter(|d| d.rssi != 0 && d.rssi >= PAIR_NEW_RSSI_FLOOR_DBM && Some(d.addr) != connected)
        // `max_by_key` returns the last of equals; reversed, the first seen wins.
        .rev()
        .max_by_key(|d| d.rssi)
}

impl App {
    /// Starts the flow. `false` if the radio or the device screen is busy.
    pub(crate) fn start_pair_new(&mut self, now_us: u64) -> bool {
        {
            let model = self.model.borrow();
            let busy = model.attempt.is_some_and(|a| a.initiator != ConnectInitiator::AutoReconnect);
            if model.store_status.is_none() || model.discovering || busy {
                return false;
            }
        }
        if self.wizard_open() {
            return false;
        }
        self.auto_reconnect.clear();
        start_scan(&self.model, &self.commands, ScanOwner::Device);
        let scan_seq = self.model.borrow().scan_seq;
        self.button.pair_new = PairNew::Scanning { scan_seq, started_us: now_us, running: false, ending: false };
        self.mark_model_changed();
        true
    }

    /// Cancels a running flow; `false` if there was none.
    pub(crate) fn cancel_pair_new(&mut self) -> bool {
        match core::mem::take(&mut self.button.pair_new) {
            PairNew::Idle => return false,
            PairNew::Scanning { .. } => cancel_scan(&self.commands),
            PairNew::Connecting { addr, .. } => cancel_connect(&self.model, &self.commands, addr),
        }
        self.mark_model_changed();
        true
    }

    fn has_pair_candidate(&self) -> bool {
        let model = self.model.borrow();
        pick_new_headphones(&model.discovered, model.connected_addr).is_some_and(|d| model.paired.len() < MAX_PAIRED_DEVICES || model.paired.iter().any(|p| p.addr == d.addr))
    }

    /// Every discovery report, from [`App::set_discovering`].
    pub(crate) fn pair_new_on_discovering(&mut self, scanning: bool) {
        let PairNew::Scanning { scan_seq, started_us, running, ending } = self.button.pair_new else {
            return;
        };
        if scanning {
            self.button.pair_new = PairNew::Scanning { scan_seq, started_us, running: true, ending };
            return;
        }
        if !running {
            return;
        }
        self.button.pair_new = PairNew::Idle;
        let pick = {
            let model = self.model.borrow();
            // Someone else scanned or connected meanwhile: theirs stands.
            if model.scan_seq != scan_seq || model.attempt.is_some() {
                return;
            }
            pick_new_headphones(&model.discovered, model.connected_addr)
                .filter(|d| model.paired.len() < MAX_PAIRED_DEVICES || model.paired.iter().any(|p| p.addr == d.addr))
                .map(|d| {
                    let known = model.paired.iter().find(|p| p.addr == d.addr).map(|p| &p.name);
                    let name = if d.name.is_empty() { known.unwrap_or(&d.name) } else { &d.name };
                    (d.addr, truncate_device_name(name))
                })
        };
        let Some((addr, name)) = pick else {
            self.button.cue = Some(LedCue::Reject);
            return;
        };
        connect(&self.model, &self.commands, addr, name, ConnectInitiator::Device);
        if let Some(attempt) = self.model.borrow().attempt {
            self.button.pair_new = PairNew::Connecting { seq: attempt.seq, addr };
        }
    }

    /// Ends a flow that concluded, was superseded, or never got going.
    pub(crate) fn poll_pair_new(&mut self, now_us: u64) {
        match self.button.pair_new {
            PairNew::Idle => {}
            PairNew::Scanning { scan_seq, started_us, running, ending } => {
                let elapsed = now_us.saturating_sub(started_us);
                if self.model.borrow().scan_seq != scan_seq {
                    self.button.pair_new = PairNew::Idle;
                } else if elapsed >= PAIR_NEW_SCAN_TIMEOUT_US {
                    self.cancel_pair_new();
                    self.button.cue = Some(LedCue::Reject);
                } else if running && !ending && elapsed >= PAIR_NEW_PICK_AFTER_US && self.has_pair_candidate() {
                    // The end of the scan does the pick.
                    cancel_scan(&self.commands);
                    self.button.pair_new = PairNew::Scanning { scan_seq, started_us, running, ending: true };
                }
            }
            PairNew::Connecting { seq, .. } => {
                let (in_flight, failed) = {
                    let model = self.model.borrow();
                    (
                        model.attempt.is_some_and(|a| a.seq == seq),
                        model.last_outcome.is_some_and(|o| o.seq == seq && o.result == ConnectOutcomeResult::Failed),
                    )
                };
                if !in_flight {
                    self.button.pair_new = PairNew::Idle;
                    if failed {
                        self.button.cue = Some(LedCue::Reject);
                    }
                }
            }
        }
    }
}
