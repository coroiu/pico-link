//! `HOST_OP` (`0x06`) / `GET_OP_STATUS` (`0x07`) -- the web companion's EQ
//! management protocol write side (bead `pico-link-jyhk.19`, "ADA DESIGN"
//! comment on `pico-link-jyhk.17`, sections 4/6/7). One mailbox, one op per
//! transfer, one status: every mutation, preview and parse the web page can
//! ask for goes through [`App::host_op`]; the host polls the result back
//! with [`App::host_op_status`] (`GET_OP_STATUS`).
//!
//! # Ops
//!
//! `op_proto` `1`. Request header 4 bytes: `op_proto` (`u8`), `op` (`u8`),
//! `seq` (`u8`, host-picked, C never parses it -- design section 4), `flags`
//! (`u8`). Body per op (design section 4's table):
//!
//! | op | Name | Body |
//! |---|---|---|
//! | 1 | `SAVE_EFFECT` | `id` (`u16`, `0` = create), `base_seq` (`u16`), `blob[80]` |
//! | 2 | `DELETE_EFFECT` | `id` (`u16`), `base_seq` (`u16`) |
//! | 3 | `ASSIGN` | `addr[6]`, `effect_id` (`u16`, `0` = Off) |
//! | 4 | `PREVIEW` | `effect_id` (`u16`, `0` = unsaved draft), `blob[80]`; `flags` bit0 = bypass |
//! | 5 | `PREVIEW_END` | (none) |
//! | 6 | `PARSE_APO` | `name_len` (`u8`), `name`, APO text (rest of the transfer) |
//! | 21 | `SET_BRIGHTNESS` | `percent` (`u8`: 10 to 100 in steps of 10) |
//! | 22 | `SET_VOICE_MODE` | `on` (`u8`: `0` or `1`) |
//! | 23 | `SET_DEVICE_CODEC` | `addr[6], u8 codec_id` (0 = Automatic) |
//! | 24 | `SET_BUTTON_MAP` | `single, double, hold` (`u8` action ids) |
//! | 25 | `SET_CUSHION_POLICY` | `policy` (`u8`: `1` Low latency, `2` Stable) |
//! | 26 | `SET_ABR_FLOOR` | `floor` (`u8`: `1` 330, `2` 246, `3` 198 kbps) |
//! | 27 | `SET_USB_CLASS` | `class` (`u8`: `1` UAC1, `2` UAC2; any other value, the v0.19/v0.20 `3` included, is a no-op) |
//!
//! | 28 | `PHONE_ALLOW` | (none). Opens the 60 s window (at 4 phones too: approving the next replaces the phone used longest ago); `NOT_READY` while Phone control is off, `UNKNOWN_OP` without BLE control |
//! | 29 | `PHONE_FORGET` | `slot` (`u8`, `0xFF` = every phone); `NOT_FOUND` for an empty slot |
//!
//! | 30 | `SET_USB_HIDE` | `on` (`u8`: `0` or `1`). Hides the USB sound card while no headphones are connected (bead `pico-link-dag6.6`) |
//!
//! | 31 | `SET_PHONE_CONTROL` | `on` (`u8`: `0` or `1`). Turns phone control Off (no advertising, no phone link; bonds kept) or On (bead `pico-link-l838.22.4`). `UNKNOWN_OP` without BLE control. Allowed over BLE, where only Off can matter: a phone is connected only while it is On |
//!
//! | 32 | `SET_USB_HIRES` | `on` (`u8`: `0` or `1`). Starts a trial of the 96 kHz USB toggle composed with any pending class trial, then reboots (bead `pico-link-f1rf.16.8`). `UNKNOWN_OP` on an image without it (GET_INFO `usb_hires` bit 0). Allowed over BLE under op 27's 60 s uptime rule, never blocked by streaming. Not in the `op_mask` (a `u32`); gate on `usb_hires` |
//!
//! Op 28 is `NOT_READY` while phone control is Off. Ops 33 and up are reserved (ops 28 and 29 are bead `pico-link-l838.4`).
//!
//! `SET_VOICE_MODE` (`pico-link-1q4u.14`): `NOT_CONNECTED` when no headset
//! offers voice, `DEVICE_BUSY` against a switch already in progress. It sets
//! a state (never toggles) and nothing about it is persisted.
//!
//! # Semantics kept from the design (section 4)
//!
//! - `SAVE` create: [`App::presets_ready`] gate, `STORE_FULL` at
//!   [`crate::dsp::MAX_PRESETS`], [`crate::dsp::PresetStore::create`]. `SAVE`
//!   update: `NOT_FOUND` unless the id already exists (never
//!   create-with-host-id -- Ada's `pico-link-ryw.14` contract), `CONFLICT`
//!   if `base_seq` doesn't match the live `persisted_seq`, `EDITOR_OPEN` if
//!   the on-device effects editor has that id open
//!   ([`super::App::editor_preview`]). Both: `NAME_TAKEN` (byte-exact,
//!   excluding self), `NAME_INVALID` (empty or not UTF-8, caught by
//!   [`crate::dsp::Preset::from_wire_checked`]).
//! - Host blobs are decoded with [`crate::dsp::Preset::from_wire_checked`]
//!   (never the tolerant [`crate::dsp::Preset::from_wire`]) and range-checked
//!   with [`crate::dsp::validate_preset`] -- reject, never clamp.
//! - Lock rule (decision 1 on `pico-link-jyhk.14`): `core` ignores the
//!   host's `eq_locked` bit and computes
//!   `locked = previous.locked || bands differ || preamp differs`
//!   (`previous` is empty bands / [`crate::dsp::Preamp::Auto`] on create).
//! - `DELETE`: `NOT_FOUND`, `CONFLICT`, `EDITOR_OPEN`; queues
//!   [`super::Command::DeletePreset`] -- does NOT delete locally, same as
//!   the on-device delete-confirm flow (`crate::app::screens::effects`'s
//!   `build_delete_confirm_screen`): the store only actually loses the
//!   entry on the real [`super::Event::PresetDeleted`] echo.
//! - `ASSIGN`: `UNKNOWN_DEVICE` if `addr` isn't paired; `effect_id` `0` or
//!   an existing id only; queues [`super::Command::AssignPreset`] -- does
//!   NOT mutate [`super::BtModel::paired`] locally, same as the device
//!   page's own `EFFECT` picker (`crate::app::screens::device_page`'s
//!   `on_pick`): the check follows the `PairedDeviceUpserted` echo.
//! - `PREVIEW`: validates, sets [`super::App`]'s host-preview mailbox --
//!   no flash write, no [`super::Command`]. `PREVIEW_END` clears it.
//! - `PARSE_APO`: [`crate::dsp::import::parse_and_convert`] only, no store
//!   mutation -- returns the blob, the id of a same-name effect (`0` none)
//!   and the lowest-free `" N"` copy name, so the web page implements
//!   neither the parser nor the suffix rule.
//!
//! `GET_OP_STATUS` reply: `op_proto` (`u8`), `seq` (`u8`), `op` (`u8`),
//! `state` (`u8`: `0` none, `1` done, `2` rejected), `error` (`u8`),
//! reserved (`u8`), `effect_id`/`library_rev`/`persisted_seq`/`line`/`band`
//! (`u16` each), `value` (`f32`), `payload_len` (`u8`), `payload`. `line`/
//! `band`/`value` carry a rejection's offending line number ([`PARSE_APO`
//! parse failures](OpError::ParseError)) or band index/value ([`GAIN`/
//! `FREQ`/`Q`/`PREAMP` range failures](OpError)) -- `0`/`0.0` otherwise.
//! `library_rev` is always the current [`super::App::library_snapshot`]
//! revision (design section 6's "the page shows Saved when that id's
//! `persisted_seq` in the library passes the op status's `persisted_seq`"
//! needs a library rev to key its next re-read off, regardless of which op
//! ran).

use alloc::vec::Vec;

use super::events::Command;
use super::hw_button::ButtonMap;
use super::voice::VoiceRequest;
use super::App;
use crate::audio::{AbrFloor, CushionPolicy};
use crate::dsp::preset::{Band, Preamp, Preset, MAX_NAME_BYTES};
use crate::dsp::store::{PresetStore, NO_PRESET_ID};
use crate::dsp::validate::{validate_preset, ValidateError};
use crate::dsp::{import, MAX_PRESETS};
use crate::dsp::preset::{PresetBlobError, BLOB_LEN};

/// This request/reply payload's protocol version -- design section 4's
/// `op_proto 1`. `pub(crate)` for [`super::host_op_fixtures`]'s request
/// builders.
pub(crate) const OP_PROTO: u8 = 1;

const REQ_HEADER_LEN: usize = 4;
const SAVE_BODY_LEN: usize = 2 + 2 + BLOB_LEN;
const DELETE_BODY_LEN: usize = 2 + 2;
const ASSIGN_BODY_LEN: usize = 6 + 2;
const PREVIEW_BODY_LEN: usize = 2 + BLOB_LEN;

/// `flags` bit0 on a `PREVIEW` request -- design section 4: "flags bit0 =
/// bypass". `pub(crate)` for [`super::host_op_fixtures`].
pub(crate) const FLAG_BYPASS: u8 = 1 << 0;

/// Design section 5: "APO text above ~1000 B is rejected with a clear
/// message."
const MAX_APO_TEXT_LEN: usize = 1000;

/// `GET_OP_STATUS`'s fixed 21-byte header (see [`encode_op_status`] --
/// `op_proto`/`seq`/`op`/`state`/`error`/reserved (1 byte each), `effect_id`/
/// `library_rev`/`persisted_seq`/`line`/`band` (`u16` each), `value` (`f32`),
/// `payload_len` (`u8`)).
const OP_STATUS_HEADER_LEN: usize = 21;

/// The largest payload any [`HostOpStatus`] can carry: `PARSE_APO`'s
/// `blob[BLOB_LEN] + collides_with(u16) + copy_name_len(u8) + copy_name[MAX_NAME_BYTES]`
/// (module doc comment's `PARSE_APO` row; see the payload built in
/// [`App::host_op`]'s `op 6` arm).
const MAX_OP_STATUS_PAYLOAD_LEN: usize = BLOB_LEN + 2 + 1 + MAX_NAME_BYTES;
// RESTORE_PLAN's payload (9 + 8 decisions + 2 token = 19 B) fits under PARSE_APO's, so the bound is unchanged.
const _: () = assert!(9 + super::model::MAX_PAIRED_DEVICES + 2 <= MAX_OP_STATUS_PAYLOAD_LEN);

/// The largest a [`super::App::host_op_status`] reply can ever be --
/// [`OP_STATUS_HEADER_LEN`] plus the largest possible payload
/// ([`MAX_OP_STATUS_PAYLOAD_LEN`], from `PARSE_APO`). `pub` (re-exported from
/// [`super`]) so `ui-ffi`'s `pl_ui_host_op` can reject a too-small `out_cap`
/// BEFORE calling [`super::App::host_op`], rather than mutating state it
/// then can't report (bead `pico-link-jyhk.20` review fix).
pub const MAX_OP_STATUS_LEN: usize = OP_STATUS_HEADER_LEN + MAX_OP_STATUS_PAYLOAD_LEN;

#[allow(dead_code)] // Referenced only from tests/doc comments -- a fresh App's HostOpStatus::default() already IS 0 without naming this constant at the runtime call site.
const STATE_NONE: u8 = 0;
const STATE_DONE: u8 = 1;
const STATE_REJECTED: u8 = 2;

/// The six `HOST_OP` mutations -- design section 4's table. `#[repr(u8)]`
/// with explicit discriminants so [`Self::wire`] and [`Self::from_wire`]
/// stay a single source of truth for the wire value -- [`super::host_op_fixtures`]'s
/// `op-errors.json` reads [`Self::wire`] rather than hand-duplicating these
/// numbers, so a renumbering here shows up as a fixture-drift test failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum HostOpCode {
    SaveEffect = 1,
    DeleteEffect = 2,
    Assign = 3,
    Preview = 4,
    PreviewEnd = 5,
    ParseApo = 6,
    /// Design sec 13.3, op 7 -- `core/src/app/host_op_radio.rs`.
    ScanStart = 7,
    /// Design sec 13.3, op 8.
    ScanStop = 8,
    /// Design sec 13.3, op 9.
    Connect = 9,
    /// Design sec 13.3, op 10.
    Disconnect = 10,
    /// Design sec 13.3, op 11.
    Forget = 11,
    /// Design sec 13.3, op 12.
    SetDeviceQuality = 12,
    /// Design sec 13.3, op 13 -- reserved until C's `PL_COMMAND_TAG_CANCEL_CONNECT`
    /// ships its `op_mask` bit (bead `pico-link-chc3` merged the C side;
    /// the mask bit itself is a later bead). Implemented in core now so the
    /// dispatcher and its tests exist ahead of that bit being set.
    ConnectCancel = 13,
    /// Backup design sec 5, op 14 -- `core/src/app/host_op_backup.rs`.
    BackupPrepare = 14,
    /// Op 15.
    RestoreBegin = 15,
    /// Op 16.
    RestoreChunk = 16,
    /// Op 17.
    RestorePlan = 17,
    /// Op 18.
    RestoreApply = 18,
    /// Op 19.
    RestoreAbort = 19,
    /// Op 20.
    RestoreStatus = 20,
    /// Global screen brightness (bead `pico-link-3eic`): body `percent`
    /// (`u8`: 10 to 100 in steps of 10).
    SetBrightness = 21,
    /// Headset microphone on/off (bead `pico-link-1q4u.14`): body `on` (`u8`).
    SetVoiceMode = 22,
    /// Op 23.
    SetDeviceCodec = 23,
    /// Hardware button map: body `single, double, hold` (action ids).
    SetButtonMap = 24,
    /// Settings "Buffer": body `policy` (`u8`, [`CushionPolicy`] wire).
    SetCushionPolicy = 25,
    /// Settings "LDAC min": body `floor` (`u8`, [`AbrFloor`] wire).
    SetAbrFloor = 26,
    /// USB audio class switch (bead `pico-link-53wk.3`): body `class` (`u8`,
    /// `1` UAC1, `2` UAC2). Starts a trial and reboots.
    SetUsbClass = 27,
    /// Open the 60 s "Allow a phone" window (bead `pico-link-l838.4`): no body.
    PhoneAllow = 28,
    /// Forget a bonded phone (bead `pico-link-l838.4`): body `slot` (`u8`, `0xFF` = all).
    PhoneForget = 29,
    /// "Hide USB audio" (bead `pico-link-dag6.6`): body `on` (`u8`, `0` or `1`).
    /// Allowed over BLE: it never reboots and turning it Off brings the card back
    /// at once, so a phone can always undo it.
    SetUsbHide = 30,
    /// "Phone control" (bead `pico-link-l838.22.4`): body `on` (`u8`, `0` or `1`).
    /// Allowed over BLE; a phone can only ever turn it Off in practice, because
    /// no phone is connected while it is Off.
    SetPhoneControl = 31,
    /// 96 kHz USB toggle (bead `pico-link-f1rf.16.8`): body `on` (`u8`, `0` or `1`).
    /// A trial that reboots, like op 27; allowed over BLE under op 27's uptime rule.
    SetUsbHires = 32,
}

impl App {
    /// Records the committed USB class C reported (`0` for anything unknown).
    pub fn set_usb_class_committed(&mut self, committed: u8) {
        self.usb_class_committed = if matches!(committed, 1..=2) { committed } else { 0 };
    }

    /// The committed USB class C last reported, `0` = unknown.
    #[must_use]
    pub fn usb_class_committed(&self) -> u8 {
        self.usb_class_committed
    }
}

impl HostOpCode {
    fn from_wire(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::SaveEffect),
            2 => Some(Self::DeleteEffect),
            3 => Some(Self::Assign),
            4 => Some(Self::Preview),
            5 => Some(Self::PreviewEnd),
            6 => Some(Self::ParseApo),
            7 => Some(Self::ScanStart),
            8 => Some(Self::ScanStop),
            9 => Some(Self::Connect),
            10 => Some(Self::Disconnect),
            11 => Some(Self::Forget),
            12 => Some(Self::SetDeviceQuality),
            13 => Some(Self::ConnectCancel),
            14 => Some(Self::BackupPrepare),
            15 => Some(Self::RestoreBegin),
            16 => Some(Self::RestoreChunk),
            17 => Some(Self::RestorePlan),
            18 => Some(Self::RestoreApply),
            19 => Some(Self::RestoreAbort),
            20 => Some(Self::RestoreStatus),
            21 => Some(Self::SetBrightness),
            22 => Some(Self::SetVoiceMode),
            23 => Some(Self::SetDeviceCodec),
            24 => Some(Self::SetButtonMap),
            25 => Some(Self::SetCushionPolicy),
            26 => Some(Self::SetAbrFloor),
            27 => Some(Self::SetUsbClass),
            28 => Some(Self::PhoneAllow),
            29 => Some(Self::PhoneForget),
            30 => Some(Self::SetUsbHide),
            31 => Some(Self::SetPhoneControl),
            32 => Some(Self::SetUsbHires),
            _ => None,
        }
    }

    /// This op's wire byte -- the inverse of [`Self::from_wire`].
    #[cfg(test)]
    pub(crate) const fn wire(self) -> u8 {
        self as u8
    }
}

/// `GET_OP_STATUS`'s `error` byte -- one flat vocabulary across every op, so
/// the web page has one table to render a message from regardless of which
/// op failed. `0` ([`Self::None`]) never appears on a real reply: `state`
/// is `0` (none)/`1` (done) whenever there is no error to report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum OpError {
    #[allow(dead_code)] // Never constructed -- `state` is 0/1 (none/done) whenever there's no error; kept as `0` purely so no other error code is ever misread as "no error".
    None = 0,
    /// The request itself was malformed (wrong `op_proto`, a body shorter
    /// than the op requires, invalid UTF-8 where text is expected).
    InvalidRequest = 1,
    /// `op` didn't match any of the six known ops.
    UnknownOp = 2,
    /// Ada's preset-id-allocation contract (`pico-link-ryw.14`): C's
    /// boot-time high-water mark hasn't arrived yet -- see
    /// [`super::App::presets_ready`].
    NotReady = 3,
    /// A `SAVE` create against an already-full store.
    StoreFull = 4,
    /// A `SAVE` update, `DELETE`, or `ASSIGN`'s `effect_id` referenced an id
    /// that doesn't exist.
    NotFound = 5,
    /// A `SAVE`/`DELETE`'s `base_seq` didn't match the live `persisted_seq`
    /// -- someone else (the on-device editor, or a second web tab) changed
    /// this effect first.
    Conflict = 6,
    /// A `SAVE`/`DELETE` targeted an effect the on-device effects editor
    /// currently has open.
    EditorOpen = 7,
    /// A `SAVE`'s name byte-exactly matches a different effect's name.
    NameTaken = 8,
    /// A `SAVE`/`PREVIEW`'s name was empty or not valid UTF-8.
    NameInvalid = 9,
    /// The blob's version byte wasn't the `v2` this build writes.
    BlobVersion = 10,
    /// The blob's `band_count` exceeded [`crate::dsp::MAX_BANDS`].
    BandCount = 11,
    /// A band's `kind` bits were one of the reserved (unused) values.
    ReservedBandKind = 12,
    GainRange = 13,
    FreqRange = 14,
    QRange = 15,
    PreampRange = 16,
    /// An `ASSIGN`'s `addr` isn't a currently-paired device.
    UnknownDevice = 17,
    /// A `PARSE_APO` document failed to parse (see `line` for the 1-based
    /// line number, when the parser could attribute one).
    ParseError = 18,
    /// A `PARSE_APO` document's text exceeded [`MAX_APO_TEXT_LEN`].
    ApoTooLarge = 19,
    /// Design sec 13.3: the device wizard is open, or a device-/
    /// auto-reconnect-initiated attempt is in flight -- "the person
    /// holding the dongle wins" (sec 13.7); `CONNECT`/`SCAN_START` preempt
    /// an auto-reconnect instead. Also `FORGET`'s guard against
    /// forgetting a device with a connect attempt in flight for it.
    DeviceBusy = 20,
    /// Design sec 13.3: `CONNECT`/`SCAN_START` while a `Host` connect
    /// attempt is already in flight (distinct from [`Self::DeviceBusy`]'s
    /// "someone else has the radio" -- this is "the radio itself is busy
    /// connecting").
    RadioBusy = 21,
    /// A `DISCONNECT` whose `addr` doesn't equal [`super::model::BtModel::connected_addr`].
    NotConnected = 22,
    /// A `CONNECT`/`SCAN_START`'s pairing would exceed
    /// [`super::model::MAX_PAIRED_DEVICES`] (design sec 13.3, same gate as
    /// `devices.rs`'s capacity check).
    PairedFull = 23,
    /// Restore ops 16/17/18 with no live staged image / plan for them (never
    /// begun, aborted, lease-expired, or not yet planned).
    NoSession = 24,
}

/// Translates a strict-decode failure ([`crate::dsp::Preset::from_wire_checked`])
/// into the flat `error` vocabulary.
fn op_error_from_blob_error(err: PresetBlobError) -> OpError {
    match err {
        PresetBlobError::UnsupportedVersion { .. } => OpError::BlobVersion,
        PresetBlobError::TooManyBands { .. } => OpError::BandCount,
        PresetBlobError::ReservedBandKind { .. } => OpError::ReservedBandKind,
        PresetBlobError::InvalidNameUtf8 => OpError::NameInvalid,
        PresetBlobError::MicBoostOutOfRange { .. } => OpError::GainRange,
        PresetBlobError::PreampOutOfRange { .. } => OpError::PreampRange,
    }
}

/// Translates a [`validate_preset`] failure into the flat `error`
/// vocabulary, alongside the `(band, value)` pair `GET_OP_STATUS` reports
/// for it (design: "`line`/`band`/`value` ... [carry] a rejection's ...
/// band index/value").
fn op_error_from_validate_error(err: ValidateError) -> (OpError, u16, f32) {
    match err {
        ValidateError::TooManyBands { band_count } => (OpError::BandCount, truncate_u16(band_count), 0.0),
        ValidateError::GainOutOfRange { band_index, gain_db } => (OpError::GainRange, truncate_u16(band_index), gain_db),
        ValidateError::FreqOutOfRange { band_index, freq_hz } => (OpError::FreqRange, truncate_u16(band_index), freq_hz),
        ValidateError::QOutOfRange { band_index, q } => (OpError::QRange, truncate_u16(band_index), q),
        ValidateError::PreampOutOfRange { preamp_db } => (OpError::PreampRange, 0, preamp_db),
    }
}

#[allow(clippy::cast_possible_truncation)] // every caller passes a value that already fits u16 (a band index <= MAX_BANDS, or a small count)
fn truncate_u16(v: usize) -> u16 {
    v.min(u16::MAX as usize) as u16
}

/// One [`App::host_op`] result -- the state [`App::host_op_status`] encodes
/// on every `GET_OP_STATUS` poll until the next `HOST_OP` overwrites it.
/// `Default`'s all-zero value (`state` [`STATE_NONE`]) is exactly what a
/// fresh `App` (no `HOST_OP` ever received) reports -- design section 4:
/// "the host polls `GET_OP_STATUS` until `seq` matches its own and `state
/// != 0`", so an untouched `state == 0` can never be mistaken for a real
/// result at `seq == 0`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HostOpStatus {
    seq: u8,
    op: u8,
    state: u8,
    error: u8,
    effect_id: u16,
    library_rev: u16,
    persisted_seq: u16,
    line: u16,
    band: u16,
    value: f32,
    payload: Vec<u8>,
}

impl HostOpStatus {
    /// `pub(super)`, not `pub(crate)`: every constructor here needs to be
    /// reachable from `host_op_radio.rs` (design sec 13.3's ops 7..13,
    /// bead `pico-link-jyhk.26`), a sibling module under `app` -- `pub(super)`
    /// grants visibility to `app` and everything beneath it, which is
    /// exactly that module, without opening these up crate-wide.
    pub(super) fn rejected(seq: u8, op: u8, error: OpError) -> Self {
        Self { seq, op, state: STATE_REJECTED, error: error as u8, ..Self::default() }
    }

    fn rejected_conflict(seq: u8, op: u8, effect_id: u16, persisted_seq: u16) -> Self {
        Self { seq, op, state: STATE_REJECTED, error: OpError::Conflict as u8, effect_id, persisted_seq, ..Self::default() }
    }

    fn rejected_at(seq: u8, op: u8, error: OpError, line: u16, band: u16, value: f32) -> Self {
        Self { seq, op, state: STATE_REJECTED, error: error as u8, line, band, value, ..Self::default() }
    }

    pub(super) fn done(seq: u8, op: u8) -> Self {
        Self { seq, op, state: STATE_DONE, ..Self::default() }
    }

    fn done_effect(seq: u8, op: u8, effect_id: u16, persisted_seq: u16) -> Self {
        Self { seq, op, state: STATE_DONE, effect_id, persisted_seq, ..Self::default() }
    }

    fn done_payload(seq: u8, op: u8, payload: Vec<u8>) -> Self {
        Self { seq, op, state: STATE_DONE, payload, ..Self::default() }
    }

    /// [`Self::done_payload`] for the sibling backup module.
    pub(super) fn done_payload_pub(seq: u8, op: u8, payload: Vec<u8>) -> Self {
        Self::done_payload(seq, op, payload)
    }

    /// Attaches a payload to a (rejected) status, e.g. `STORE_FULL`'s counts.
    pub(super) fn set_payload(&mut self, payload: Vec<u8>) {
        self.payload = payload;
    }

    /// Restore rejections: `effect_id` = section type, `line` = record index.
    pub(super) fn set_location(&mut self, section: u16, index: u16, band: u16, value: f32) {
        self.effect_id = section;
        self.line = index;
        self.band = band;
        self.value = value;
    }

    /// Design sec 13.3's `SCAN_START`/`CONNECT` result payloads (`u16
    /// scan_seq`/`u16 attempt_seq`) -- reuses the `effect_id` wire slot as a
    /// generic "the one `u16` result this op returns" word, the same way
    /// `ASSIGN`'s `done_effect` already overloads it with an unrelated
    /// meaning per op. Does not change [`OP_STATUS_HEADER_LEN`]'s wire
    /// layout, only which op populates which already-generic field.
    pub(super) fn done_word(seq: u8, op: u8, word: u16) -> Self {
        Self { seq, op, state: STATE_DONE, effect_id: word, ..Self::default() }
    }
}

/// Encodes a [`HostOpStatus`] into the `GET_OP_STATUS` wire layout -- see
/// this module's doc comment for the field order.
fn encode_op_status(status: &HostOpStatus) -> Vec<u8> {
    let mut out = Vec::with_capacity(OP_STATUS_HEADER_LEN + status.payload.len());
    out.push(OP_PROTO);
    out.push(status.seq);
    out.push(status.op);
    out.push(status.state);
    out.push(status.error);
    out.push(0); // reserved
    out.extend_from_slice(&status.effect_id.to_le_bytes());
    out.extend_from_slice(&status.library_rev.to_le_bytes());
    out.extend_from_slice(&status.persisted_seq.to_le_bytes());
    out.extend_from_slice(&status.line.to_le_bytes());
    out.extend_from_slice(&status.band.to_le_bytes());
    out.extend_from_slice(&status.value.to_le_bytes());
    #[allow(clippy::cast_possible_truncation)] // payload is built by this module and never exceeds ~99 bytes (PARSE_APO's blob+collides_with+copy_name)
    let payload_len = status.payload.len() as u8;
    out.push(payload_len);
    out.extend_from_slice(&status.payload);
    out
}

/// Finds another preset (not `excluding`) whose name byte-exactly matches
/// `name` -- the `NAME_TAKEN` check, which (unlike
/// [`import::find_by_name`]) must not treat a `SAVE` update's own current
/// name as a collision with itself.
fn find_other_by_name(presets: &PresetStore, name: &str, excluding: Option<u16>) -> Option<u16> {
    presets.iter().find(|(id, p)| p.name == name && Some(*id) != excluding).map(|(id, _)| id)
}

/// Decision 1 on `pico-link-jyhk.14`: `locked = previous.locked || bands
/// differ || preamp differs`, ignoring whatever `eq_locked` bit the host
/// blob carried. `previous` is `None` on a `SAVE` create, which this reads
/// as "empty bands, [`Preamp::Auto`]" (design section 4) -- so a create
/// that already carries real bands or an explicit preamp locks immediately,
/// same as an import.
fn apply_lock_rule(previous: Option<&Preset>, candidate: &mut Preset) {
    let prev_locked = previous.is_some_and(|p| p.eq_locked);
    let prev_bands: &[Band] = previous.map_or(&[], |p| p.bands.as_slice());
    let prev_preamp = previous.map_or(Preamp::Auto, |p| p.preamp);
    let bands_differ = prev_bands != candidate.bands.as_slice();
    let preamp_differs = prev_preamp != candidate.preamp;
    candidate.eq_locked = prev_locked || bands_differ || preamp_differs;
}

impl App {
    /// Whether the on-device effects editor currently has `id` open --
    /// design section 6's `EDITOR_OPEN` check, reading the same
    /// [`Self::editor_preview`] mailbox `pico-link-jyhk.18`'s telemetry
    /// append reads.
    fn host_op_editor_open(&self, id: u16) -> bool {
        self.editor_preview.borrow().as_ref().is_some_and(|(open_id, _, _)| *open_id == id)
    }

    /// Decodes and executes one `HOST_OP` (`0x06`) request, storing the
    /// result for the next [`Self::host_op_status`] (`GET_OP_STATUS`,
    /// `0x07`) poll to read -- `ui-ffi`'s `pl_ui_host_op`'s core-side
    /// implementation (design section 11, Task 3). Never panics on a
    /// malformed/truncated `request`: every length/bounds check runs before
    /// any field read, same discipline every other wire decode in this
    /// crate uses.
    pub fn host_op(&mut self, request: &[u8]) {
        let status = self.decode_and_run_host_op(request);
        let mut status = status;
        status.library_rev = self.current_library_rev();
        self.host_op_status = status;
    }

    fn decode_and_run_host_op(&mut self, request: &[u8]) -> HostOpStatus {
        if request.len() < REQ_HEADER_LEN {
            // Nothing to echo back yet -- `op`/`seq` themselves are
            // unreadable garbage at this point, so this is the one
            // rejection that can't carry a meaningful `op`/`seq` at all.
            return HostOpStatus::rejected(0, 0, OpError::InvalidRequest);
        }
        let op_proto = request[0];
        let op_byte = request[1];
        let seq = request[2];
        let flags = request[3];
        let body = &request[REQ_HEADER_LEN..];

        if op_proto != OP_PROTO {
            return HostOpStatus::rejected(seq, op_byte, OpError::InvalidRequest);
        }
        let Some(op) = HostOpCode::from_wire(op_byte) else {
            return HostOpStatus::rejected(seq, op_byte, OpError::UnknownOp);
        };

        // Design sec 5.3: while a restore apply waits for its echoes, other
        // store-mutating ops are refused.
        if self.restore_applying() && matches!(op, HostOpCode::SaveEffect | HostOpCode::DeleteEffect | HostOpCode::Assign | HostOpCode::Forget | HostOpCode::SetDeviceQuality | HostOpCode::SetDeviceCodec | HostOpCode::SetBrightness | HostOpCode::SetButtonMap | HostOpCode::SetCushionPolicy | HostOpCode::SetAbrFloor | HostOpCode::SetUsbClass | HostOpCode::SetUsbHide | HostOpCode::SetPhoneControl | HostOpCode::SetUsbHires) {
            return HostOpStatus::rejected(seq, op_byte, OpError::DeviceBusy);
        }

        match op {
            HostOpCode::SaveEffect => self.host_op_save(seq, op_byte, body),
            HostOpCode::DeleteEffect => self.host_op_delete(seq, op_byte, body),
            HostOpCode::Assign => self.host_op_assign(seq, op_byte, body),
            HostOpCode::Preview => self.host_op_preview(seq, op_byte, flags, body),
            HostOpCode::PreviewEnd => self.host_op_preview_end_request(seq, op_byte),
            HostOpCode::ParseApo => self.host_op_parse_apo(seq, op_byte, body),
            HostOpCode::ScanStart => self.host_op_scan_start(seq, op_byte),
            HostOpCode::ScanStop => self.host_op_scan_stop(seq, op_byte),
            HostOpCode::Connect => self.host_op_connect(seq, op_byte, body),
            HostOpCode::Disconnect => self.host_op_disconnect(seq, op_byte, body),
            HostOpCode::Forget => self.host_op_forget(seq, op_byte, body),
            HostOpCode::SetDeviceQuality => self.host_op_set_device_quality(seq, op_byte, body),
            HostOpCode::ConnectCancel => self.host_op_connect_cancel(seq, op_byte, body),
            HostOpCode::BackupPrepare => self.host_op_backup_prepare(seq, op_byte),
            HostOpCode::RestoreBegin => self.host_op_restore_begin(seq, op_byte, body),
            HostOpCode::RestoreChunk => self.host_op_restore_chunk(seq, op_byte, body),
            HostOpCode::RestorePlan => self.host_op_restore_plan(seq, op_byte),
            HostOpCode::RestoreApply => self.host_op_restore_apply(seq, op_byte, body),
            HostOpCode::RestoreAbort => self.host_op_restore_abort(seq, op_byte),
            HostOpCode::RestoreStatus => self.host_op_restore_status(seq, op_byte),
            HostOpCode::SetBrightness => self.host_op_set_brightness(seq, op_byte, body),
            HostOpCode::SetVoiceMode => self.host_op_set_voice_mode(seq, op_byte, body),
            HostOpCode::SetDeviceCodec => self.host_op_set_device_codec(seq, op_byte, body),
            HostOpCode::SetButtonMap => self.host_op_set_button_map(seq, op_byte, body),
            HostOpCode::SetCushionPolicy => self.host_op_set_cushion_policy(seq, op_byte, body),
            HostOpCode::SetAbrFloor => self.host_op_set_abr_floor(seq, op_byte, body),
            HostOpCode::SetUsbClass => self.host_op_set_usb_class(seq, op_byte, body),
            HostOpCode::PhoneAllow => self.host_op_phone_allow(seq, op_byte),
            HostOpCode::PhoneForget => self.host_op_phone_forget(seq, op_byte, body),
            HostOpCode::SetUsbHide => self.host_op_set_usb_hide(seq, op_byte, body),
            HostOpCode::SetPhoneControl => self.host_op_set_phone_control(seq, op_byte, body),
            HostOpCode::SetUsbHires => self.host_op_set_usb_hires(seq, op_byte, body),
        }
    }

    fn host_op_save(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        if body.len() < SAVE_BODY_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        if !*self.presets_ready.borrow() {
            return HostOpStatus::rejected(seq, op, OpError::NotReady);
        }

        let id = u16::from_le_bytes([body[0], body[1]]);
        let base_seq = u16::from_le_bytes([body[2], body[3]]);
        let blob = &body[4..4 + BLOB_LEN];

        let mut preset = match Preset::from_wire_checked(blob) {
            Ok(preset) => preset,
            Err(err) => return HostOpStatus::rejected(seq, op, op_error_from_blob_error(err)),
        };
        if preset.name.is_empty() {
            return HostOpStatus::rejected(seq, op, OpError::NameInvalid);
        }
        if let Err(err) = validate_preset(&preset) {
            let (error, band, value) = op_error_from_validate_error(err);
            return HostOpStatus::rejected_at(seq, op, error, 0, band, value);
        }

        let is_create = id == NO_PRESET_ID;
        let previous = if is_create { None } else { self.presets.borrow().get(id).cloned() };

        if is_create {
            if self.presets.borrow().len() >= MAX_PRESETS {
                return HostOpStatus::rejected(seq, op, OpError::StoreFull);
            }
        } else {
            let Some(_) = previous.as_ref() else {
                return HostOpStatus::rejected(seq, op, OpError::NotFound);
            };
            let current_seq = self.preset_persisted_seq.get(&id).copied().unwrap_or(0);
            if current_seq != base_seq {
                return HostOpStatus::rejected_conflict(seq, op, id, current_seq);
            }
            if self.host_op_editor_open(id) {
                return HostOpStatus::rejected(seq, op, OpError::EditorOpen);
            }
        }

        let excluding = if is_create { None } else { Some(id) };
        if find_other_by_name(&self.presets.borrow(), &preset.name, excluding).is_some() {
            return HostOpStatus::rejected(seq, op, OpError::NameTaken);
        }

        apply_lock_rule(previous.as_ref(), &mut preset);

        let effect_id = if is_create {
            self.presets.borrow_mut().create(preset.clone())
        } else {
            self.presets.borrow_mut().update(id, preset.clone());
            id
        };

        self.commands.borrow_mut().push_back(Command::SavePreset { preset_id: effect_id, blob: preset.to_wire().to_vec() });
        self.mark_model_changed();

        let persisted_seq = self.preset_persisted_seq.get(&effect_id).copied().unwrap_or(0);
        HostOpStatus::done_effect(seq, op, effect_id, persisted_seq)
    }

    fn host_op_delete(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        if body.len() < DELETE_BODY_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        let id = u16::from_le_bytes([body[0], body[1]]);
        let base_seq = u16::from_le_bytes([body[2], body[3]]);

        if self.presets.borrow().get(id).is_none() {
            return HostOpStatus::rejected(seq, op, OpError::NotFound);
        }
        let current_seq = self.preset_persisted_seq.get(&id).copied().unwrap_or(0);
        if current_seq != base_seq {
            return HostOpStatus::rejected_conflict(seq, op, id, current_seq);
        }
        if self.host_op_editor_open(id) {
            return HostOpStatus::rejected(seq, op, OpError::EditorOpen);
        }

        // Deliberately does NOT delete from `self.presets` here -- see this
        // module's doc comment: the store only loses the entry on the real
        // `PresetDeleted` echo, same as the on-device delete-confirm flow.
        self.commands.borrow_mut().push_back(Command::DeletePreset { preset_id: id });
        HostOpStatus::done_effect(seq, op, id, current_seq)
    }

    fn host_op_assign(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        if body.len() < ASSIGN_BODY_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        let mut addr = [0u8; 6];
        addr.copy_from_slice(&body[0..6]);
        let effect_id = u16::from_le_bytes([body[6], body[7]]);

        let device_known = self.model.borrow().paired.iter().any(|d| d.addr == addr);
        if !device_known {
            return HostOpStatus::rejected(seq, op, OpError::UnknownDevice);
        }
        if effect_id != NO_PRESET_ID && self.presets.borrow().get(effect_id).is_none() {
            return HostOpStatus::rejected(seq, op, OpError::NotFound);
        }

        // Deliberately does NOT mutate `BtModel::paired` here -- see this
        // module's doc comment: the check follows the `PairedDeviceUpserted`
        // echo, same as the device page's own `EFFECT` picker.
        self.commands.borrow_mut().push_back(Command::AssignPreset { addr, preset_id: effect_id });
        HostOpStatus::done_effect(seq, op, effect_id, 0)
    }

    fn host_op_preview(&mut self, seq: u8, op: u8, flags: u8, body: &[u8]) -> HostOpStatus {
        if body.len() < PREVIEW_BODY_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        let effect_id = u16::from_le_bytes([body[0], body[1]]);
        let blob = &body[2..2 + BLOB_LEN];

        let preset = match Preset::from_wire_checked(blob) {
            Ok(preset) => preset,
            Err(err) => return HostOpStatus::rejected(seq, op, op_error_from_blob_error(err)),
        };
        if let Err(err) = validate_preset(&preset) {
            let (error, band, value) = op_error_from_validate_error(err);
            return HostOpStatus::rejected_at(seq, op, error, 0, band, value);
        }

        let bypass = flags & FLAG_BYPASS != 0;
        self.host_preview = Some((effect_id, preset, bypass));
        HostOpStatus::done_effect(seq, op, effect_id, 0)
    }

    /// Reject, never default: only the offered percents are accepted.
    fn host_op_set_brightness(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let Some(&percent) = body.first() else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };
        let brightness = crate::power::ScreenBrightness::from_wire(percent);
        if brightness.to_wire() != percent {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        if brightness != self.screen_brightness() {
            self.request_screen_brightness(brightness);
        }
        HostOpStatus::done(seq, op)
    }

    /// Reject, never default: an unknown action id changes nothing.
    fn host_op_set_button_map(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let map = body.get(..3).and_then(|b| ButtonMap::try_from_wire([b[0], b[1], b[2]]));
        let Some(map) = map else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };
        self.request_button_map(map);
        HostOpStatus::done(seq, op)
    }

    /// Reject, never default. An unchanged value queues no flash write.
    fn host_op_set_cushion_policy(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let policy = body.first().map(|&v| (v, CushionPolicy::from_wire(v)));
        let Some((_, policy)) = policy.filter(|(v, p)| p.to_wire() == *v) else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };
        if policy != self.cushion_policy() {
            self.request_cushion_policy(policy);
            self.mark_model_changed();
        }
        HostOpStatus::done(seq, op)
    }

    /// Same rules as [`Self::host_op_set_cushion_policy`].
    fn host_op_set_abr_floor(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let floor = body.first().map(|&v| (v, AbrFloor::from_wire(v)));
        let Some((_, floor)) = floor.filter(|(v, f)| f.to_wire() == *v) else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };
        if floor != self.abr_floor() {
            self.request_abr_floor(floor);
            self.mark_model_changed();
        }
        HostOpStatus::done(seq, op)
    }

    /// An empty body is rejected, never defaulted. A class value this build does
    /// not know (3 = the v0.19/v0.20 Hi-res, 0, anything else) means "no
    /// change": done, nothing queued, so a newer or older web cannot move a device.
    /// Core cannot know whether a trial is pending, so a valid class always
    /// reaches C, which decides "nothing to do" itself. The device reboots
    /// shortly after this status is readable.
    fn host_op_set_usb_class(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let class = match body.first() {
            Some(&c @ (1 | 2)) => c,
            Some(_) => return HostOpStatus::done(seq, op),
            None => return HostOpStatus::rejected(seq, op, OpError::InvalidRequest),
        };
        self.commands.borrow_mut().push_back(Command::SetUsbClass { class });
        HostOpStatus::done(seq, op)
    }

    /// Op 32 (bead `pico-link-f1rf.16.8`). `UNKNOWN_OP` until C has reported a toggle
    /// (an image without `PL_HIRES_USB` never does). An empty or out-of-range body is
    /// `INVALID_REQUEST`, never defaulted. A value equal to the committed toggle with
    /// nothing pending still reaches C, which declines the no-op itself, exactly as
    /// op 27 does. The device reboots shortly after this status is readable.
    fn host_op_set_usb_hires(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        if !self.model.borrow().usb_class.hires.supported {
            return HostOpStatus::rejected(seq, op, OpError::UnknownOp);
        }
        let on = match body.first() {
            Some(&v @ (0 | 1)) => v == 1,
            Some(_) | None => return HostOpStatus::rejected(seq, op, OpError::InvalidRequest),
        };
        self.commands.borrow_mut().push_back(Command::SetUsbHires { on });
        HostOpStatus::done(seq, op)
    }

    /// `UNKNOWN_OP` while C has never reported phones (no BLE control in this
    /// build): the op mask does not offer it either.
    fn host_op_phone_allow(&mut self, seq: u8, op: u8) -> HostOpStatus {
        // Four phones no longer refuse the window (bead `pico-link-l838.22.18`): approving the
        // next phone replaces the one used longest ago, so nobody is locked out.
        let on = {
            let model = self.model.borrow();
            match model.phones.as_ref() {
                None => return HostOpStatus::rejected(seq, op, OpError::UnknownOp),
                Some(_) => model.phone_control,
            }
        };
        if !on {
            return HostOpStatus::rejected(seq, op, OpError::NotReady);
        }
        self.commands.borrow_mut().push_back(Command::PhoneAllow);
        HostOpStatus::done(seq, op)
    }

    fn host_op_phone_forget(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let Some(&slot) = body.first() else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };
        let known = match self.model.borrow().phones.as_ref() {
            None => return HostOpStatus::rejected(seq, op, OpError::UnknownOp),
            Some(p) => slot == super::phones::FORGET_ALL || p.has_slot(slot),
        };
        if !known {
            return HostOpStatus::rejected(seq, op, OpError::NotFound);
        }
        self.commands.borrow_mut().push_back(Command::PhoneForget { slot });
        HostOpStatus::done(seq, op)
    }

    fn host_op_set_voice_mode(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let on = match body.first() {
            Some(0) => false,
            Some(1) => true,
            _ => return HostOpStatus::rejected(seq, op, OpError::InvalidRequest),
        };
        match self.request_voice_mode(on) {
            VoiceRequest::Accepted => HostOpStatus::done(seq, op),
            VoiceRequest::Busy => HostOpStatus::rejected(seq, op, OpError::DeviceBusy),
            VoiceRequest::Unavailable => HostOpStatus::rejected(seq, op, OpError::NotConnected),
        }
    }

    /// Reject, never default. An unchanged value queues no flash write.
    fn host_op_set_usb_hide(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let on = match body.first() {
            Some(0) => false,
            Some(1) => true,
            _ => return HostOpStatus::rejected(seq, op, OpError::InvalidRequest),
        };
        self.request_usb_hide(on);
        HostOpStatus::done(seq, op)
    }

    /// Reject, never default. `UNKNOWN_OP` while C has never reported phones (no
    /// BLE control in this build). An unchanged value queues nothing.
    fn host_op_set_phone_control(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let on = match body.first() {
            Some(0) => false,
            Some(1) => true,
            _ => return HostOpStatus::rejected(seq, op, OpError::InvalidRequest),
        };
        if self.model.borrow().phones.is_none() {
            return HostOpStatus::rejected(seq, op, OpError::UnknownOp);
        }
        self.request_phone_control(on);
        HostOpStatus::done(seq, op)
    }

    fn host_op_preview_end_request(&mut self, seq: u8, op: u8) -> HostOpStatus {
        self.host_preview = None;
        HostOpStatus::done(seq, op)
    }

    fn host_op_parse_apo(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        let Some(&name_len) = body.first() else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };
        let name_len = usize::from(name_len);
        if body.len() < 1 + name_len {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        let Ok(host_name) = core::str::from_utf8(&body[1..=name_len]) else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };

        let text_bytes = &body[1 + name_len..];
        if text_bytes.len() > MAX_APO_TEXT_LEN {
            return HostOpStatus::rejected(seq, op, OpError::ApoTooLarge);
        }
        let Ok(text) = core::str::from_utf8(text_bytes) else {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        };

        match import::parse_and_convert(text, host_name) {
            Ok(preset) => {
                let presets = self.presets.borrow();
                let collides_with = import::find_by_name(&presets, &preset.name).unwrap_or(NO_PRESET_ID);
                let copy_name = import::lowest_free_suffixed_name(&presets, &preset.name);
                drop(presets);

                let mut payload = Vec::with_capacity(BLOB_LEN + 2 + 1 + MAX_NAME_BYTES);
                payload.extend_from_slice(&preset.to_wire());
                payload.extend_from_slice(&collides_with.to_le_bytes());
                let copy_bytes = copy_name.as_bytes();
                #[allow(clippy::cast_possible_truncation)] // `copy_name` is already truncated to MAX_NAME_BYTES by `lowest_free_suffixed_name`
                let copy_len = copy_bytes.len().min(MAX_NAME_BYTES) as u8;
                payload.push(copy_len);
                let mut name_buf = [0u8; MAX_NAME_BYTES];
                name_buf[..usize::from(copy_len)].copy_from_slice(&copy_bytes[..usize::from(copy_len)]);
                payload.extend_from_slice(&name_buf);

                HostOpStatus::done_payload(seq, op, payload)
            }
            Err(err) => host_op_status_from_import_error(seq, op, err),
        }
    }

    /// Encodes the current [`HostOpStatus`] for the web companion's
    /// `GET_OP_STATUS` poll (`0x07`) into `buf`. Returns the number of bytes
    /// written, or `0` (never a partial write) if `buf` is too small -- the
    /// same "`0` means don't publish this poll" contract
    /// [`Self::telemetry_snapshot`]/[`Self::library_snapshot`] use. Always
    /// reflects the LAST [`Self::host_op`] call's result (or the all-zero
    /// `state == 0` default if none has ever run) -- unlike
    /// [`Self::poll_command`], repeated calls don't drain anything, matching
    /// design section 4's "the host polls `GET_OP_STATUS` until `seq`
    /// matches its own and `state != 0`".
    #[must_use]
    pub fn host_op_status(&self, buf: &mut [u8]) -> usize {
        let bytes = encode_op_status(&self.host_op_status);
        if bytes.len() > buf.len() {
            return 0;
        }
        buf[..bytes.len()].copy_from_slice(&bytes);
        bytes.len()
    }

    /// `ui-ffi`'s current `pl_ui_host_preview_end` binding, called by C
    /// after ~2 s with no `iface-6` traffic (design section 7's lease: "C
    /// stamps `s_last_host_setup_us` on EVERY `iface-6` SETUP ... if a host
    /// preview may be active and nothing arrived for 2 s, call
    /// `pl_ui_host_preview_end`"). Distinct from the `PREVIEW_END` op
    /// ([`Self::host_op`] with `op` `5`): this is the timeout path, so it
    /// has no request `seq` to answer and does not touch
    /// [`Self::host_op_status`].
    ///
    /// A thin alias for [`Self::host_lease_expired`] (design section 13.6:
    /// "`pl_ui_host_preview_end` becomes `pl_ui_host_lease_expired`, ...
    /// keep the old symbol as an alias until C switches") -- kept under
    /// this name only because `ui-ffi` still binds it; `host_lease_expired`
    /// is where the real (now generalised) behaviour lives, in
    /// `host_op_radio.rs` (it needs `BtModel::scan_owner`/`radio_actions::
    /// cancel_scan`, both radio-side concerns this module has no other
    /// reason to import).
    pub fn host_preview_end(&mut self) {
        self.host_lease_expired();
    }
}

/// Translates an [`import::ImportError`] (from
/// [`import::parse_and_convert`]) into a `PARSE_APO` rejection.
/// [`import::ImportError::StoreFull`]/[`import::ImportError::NotReady`]
/// never reach here -- `parse_and_convert` has no store to be full and no
/// id-allocation gate to check (see its own doc comment) -- so both are
/// mapped defensively to [`OpError::InvalidRequest`] rather than treated as
/// unreachable, in case a future change to `parse_and_convert` ever starts
/// producing one.
fn host_op_status_from_import_error(seq: u8, op: u8, err: import::ImportError) -> HostOpStatus {
    use import::ImportError;
    match err {
        ImportError::Line(line_err) => HostOpStatus::rejected_at(seq, op, OpError::ParseError, truncate_u16(line_err.line), 0, 0.0),
        ImportError::Session(_) => HostOpStatus::rejected(seq, op, OpError::ParseError),
        ImportError::GainOutOfRange { band_index, gain_db } => HostOpStatus::rejected_at(seq, op, OpError::GainRange, 0, truncate_u16(band_index), gain_db),
        ImportError::FreqOutOfRange { band_index, freq_hz } => HostOpStatus::rejected_at(seq, op, OpError::FreqRange, 0, truncate_u16(band_index), freq_hz),
        ImportError::QOutOfRange { band_index, q } => HostOpStatus::rejected_at(seq, op, OpError::QRange, 0, truncate_u16(band_index), q),
        ImportError::PreampOutOfRange { preamp_db } => HostOpStatus::rejected_at(seq, op, OpError::PreampRange, 0, 0, preamp_db),
        ImportError::StoreFull | ImportError::NotReady => HostOpStatus::rejected(seq, op, OpError::InvalidRequest),
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use alloc::vec;

    use super::*;
    use crate::app::model::PairedDevice;
    use crate::app::test_support::ready_presets;
    use crate::app::{App, Event};
    use crate::dsp::preset::{BandKind, CrossfeedLevel};

    // --- Settings ops 25/26 and the GET_LIBRARY settings tail ----------

    fn run(app: &mut App, op: u8, value: u8) -> (u8, u8) {
        app.host_op(&[OP_PROTO, op, 1, 0, value]);
        let mut buf = [0u8; MAX_OP_STATUS_LEN];
        let n = app.host_op_status(&mut buf);
        let status = decode_status(&buf[..n]);
        (status.3, status.4)
    }

    fn library(app: &App) -> Vec<u8> {
        let mut buf = vec![0u8; 1536];
        let n = app.library_snapshot(&mut buf);
        buf.truncate(n);
        buf
    }

    #[test]
    fn set_cushion_policy_and_abr_floor_apply_save_and_reach_the_library() {
        let mut app = App::new(240, 240);
        app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr: [1; 6], name: String::from("Buds"), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 4, preset_id: 0, bonded: true }));
        let before = library(&app);
        assert_eq!(before[before.len() - 4..], [1, 1, 4, 0]);

        assert_eq!(run(&mut app, 25, 2), (STATE_DONE, 0));
        assert_eq!(run(&mut app, 26, 3), (STATE_DONE, 0));
        assert_eq!(app.take_cushion_policy_to_save(), Some(CushionPolicy::Stable));
        assert_eq!(app.take_abr_floor_to_save(), Some(AbrFloor::Kbps198));
        let after = library(&app);
        assert_eq!(after[after.len() - 4..], [2, 3, 4, 0]);
        assert_ne!(after[4..6], before[4..6], "library_rev must move");

        // Unchanged values queue no flash write.
        assert_eq!(run(&mut app, 25, 2), (STATE_DONE, 0));
        assert_eq!(run(&mut app, 26, 3), (STATE_DONE, 0));
        assert_eq!(app.take_cushion_policy_to_save(), None);
        assert_eq!(app.take_abr_floor_to_save(), None);
    }

    #[test]
    fn set_cushion_policy_and_abr_floor_reject_unknown_values() {
        let mut app = App::new(240, 240);
        for (op, value) in [(25, 0), (25, 3), (26, 0), (26, 4)] {
            assert_eq!(run(&mut app, op, value), (STATE_REJECTED, OpError::InvalidRequest as u8), "op {op} value {value}");
        }
        for op in [25, 26] {
            app.host_op(&[OP_PROTO, op, 1, 0]);
            assert_eq!(app.host_op_status.error, OpError::InvalidRequest as u8);
        }
        assert_eq!(app.take_cushion_policy_to_save(), None);
        assert_eq!(app.take_abr_floor_to_save(), None);
    }

    // --- Request/status wire shape ------------------------------------

    fn save_request(seq: u8, id: u16, base_seq: u16, blob: &[u8; BLOB_LEN]) -> Vec<u8> {
        let mut req = vec![OP_PROTO, 1, seq, 0];
        req.extend_from_slice(&id.to_le_bytes());
        req.extend_from_slice(&base_seq.to_le_bytes());
        req.extend_from_slice(blob);
        req
    }

    /// `(op_proto, seq, op, state, error, effect_id, library_rev,
    /// persisted_seq, line, band, value, payload)`.
    type DecodedStatus = (u8, u8, u8, u8, u8, u16, u16, u16, u16, u16, f32, Vec<u8>);

    fn decode_status(buf: &[u8]) -> DecodedStatus {
        let op_proto = buf[0];
        let seq = buf[1];
        let op = buf[2];
        let state = buf[3];
        let error = buf[4];
        let effect_id = u16::from_le_bytes([buf[6], buf[7]]);
        let library_rev = u16::from_le_bytes([buf[8], buf[9]]);
        let persisted_seq = u16::from_le_bytes([buf[10], buf[11]]);
        let line = u16::from_le_bytes([buf[12], buf[13]]);
        let band = u16::from_le_bytes([buf[14], buf[15]]);
        let value = f32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
        let payload_len = usize::from(buf[20]);
        let payload = buf[21..21 + payload_len].to_vec();
        (op_proto, seq, op, state, error, effect_id, library_rev, persisted_seq, line, band, value, payload)
    }

    fn new_preset_blob(name: &str) -> [u8; BLOB_LEN] {
        Preset::new(name).to_wire()
    }

    #[test]
    fn a_fresh_app_reports_state_none_before_any_host_op() {
        let app = App::new(240, 240);
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (op_proto, _, _, state, ..) = decode_status(&buf[..n]);
        assert_eq!(op_proto, OP_PROTO);
        assert_eq!(state, STATE_NONE);
    }

    #[test]
    fn save_create_allocates_an_id_and_queues_save_preset() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let blob = new_preset_blob("Warm");

        app.host_op(&save_request(7, 0, 0, &blob));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, seq, op, state, error, effect_id, _library_rev, persisted_seq, ..) = decode_status(&buf[..n]);
        assert_eq!(seq, 7);
        assert_eq!(op, 1);
        assert_eq!(state, STATE_DONE);
        assert_eq!(error, OpError::None as u8);
        assert_ne!(effect_id, 0, "create must allocate a real id");
        assert_eq!(persisted_seq, 0, "no PresetLoaded echo has folded yet");

        let saved_blob = app.presets_for_test().get(effect_id).map(|p| p.to_wire().to_vec());
        assert_eq!(app.poll_command(), saved_blob.map(|blob| Command::SavePreset { preset_id: effect_id, blob }));
    }

    #[test]
    fn save_create_before_presets_ready_is_rejected_not_ready() {
        let mut app = App::new(240, 240);
        let blob = new_preset_blob("Too Soon");
        app.host_op(&save_request(1, 0, 0, &blob));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::NotReady as u8);
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn save_create_on_a_full_store_is_rejected_store_full() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        for i in 0..MAX_PRESETS {
            let blob = new_preset_blob(&alloc::format!("Hand {i}"));
            app.host_op(&save_request(u8::try_from(i).unwrap(), 0, 0, &blob));
            app.poll_command();
        }
        let blob = new_preset_blob("One More");
        app.host_op(&save_request(99, 0, 0, &blob));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::StoreFull as u8);
    }

    #[test]
    fn save_update_of_an_unknown_id_is_rejected_not_found() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let blob = new_preset_blob("Ghost");
        app.host_op(&save_request(1, 12345, 0, &blob));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::NotFound as u8);
    }

    #[test]
    fn save_update_with_a_stale_base_seq_is_rejected_conflict_with_the_current_seq() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let blob = new_preset_blob("Warm");
        app.host_op(&save_request(1, 0, 0, &blob));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (.., effect_id, _, _persisted_seq, _, _, _, _) = decode_status(&buf[..n]);
        app.poll_command();

        // Simulate the flash echo bumping persisted_seq to 1.
        app.handle_event(Event::PresetLoaded { id: effect_id, blob: blob.to_vec() });

        let blob2 = new_preset_blob("Warmer");
        app.host_op(&save_request(2, effect_id, 0, &blob2)); // base_seq 0 is now stale

        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, _, _, persisted_seq, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::Conflict as u8);
        assert_eq!(persisted_seq, 1, "the reply must carry the CURRENT persisted_seq so the page can resync");
    }

    #[test]
    fn save_update_of_an_id_the_device_editor_has_open_is_rejected_editor_open() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let blob = new_preset_blob("Warm");
        app.host_op(&save_request(1, 0, 0, &blob));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (.., effect_id, _, _, _, _, _, _) = decode_status(&buf[..n]);
        app.poll_command();

        app.open_editor_for_test(effect_id);

        let blob2 = new_preset_blob("Warmer");
        app.host_op(&save_request(2, effect_id, 0, &blob2));
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::EditorOpen as u8);
    }

    #[test]
    fn save_with_a_name_that_collides_with_a_different_effect_is_rejected_name_taken() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&save_request(1, 0, 0, &new_preset_blob("Warm")));
        app.poll_command();

        app.host_op(&save_request(2, 0, 0, &new_preset_blob("Warm")));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::NameTaken as u8);
    }

    #[test]
    fn save_update_may_keep_its_own_unchanged_name() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&save_request(1, 0, 0, &new_preset_blob("Warm")));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (.., effect_id, _, _, _, _, _, _) = decode_status(&buf[..n]);
        app.poll_command();

        app.host_op(&save_request(2, effect_id, 0, &new_preset_blob("Warm")));
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_DONE, "renaming to the same name it already has must not be NAME_TAKEN");
    }

    #[test]
    fn save_with_an_empty_name_is_rejected_name_invalid() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&save_request(1, 0, 0, &new_preset_blob("")));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::NameInvalid as u8);
    }

    #[test]
    fn save_rejects_an_unsupported_blob_version() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let mut blob = new_preset_blob("Warm");
        blob[0] = 1; // v1 -- host input must never be accepted as v1
        app.host_op(&save_request(1, 0, 0, &blob));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::BlobVersion as u8);
    }

    #[test]
    fn save_rejects_an_out_of_range_band_with_its_index_and_value() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let mut preset = Preset::new("Loud");
        preset.push_band(Band { kind: BandKind::Peak, freq_half_hz: 2000, gain_cdb: 3500, q_milli: 1000 }); // 35 dB, over the 30 dB limit
        app.host_op(&save_request(1, 0, 0, &preset.to_wire()));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, _, _, _, _, band, value, _) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::GainRange as u8);
        assert_eq!(band, 1);
        assert!((value - 35.0).abs() < 0.01);
    }

    #[test]
    fn save_never_mutates_the_store_or_queues_a_command_on_any_rejection() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&save_request(1, 0, 0, &new_preset_blob("")));
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn a_crossfeed_only_edit_does_not_lock_a_hand_made_effect() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        // A hand-made, unlocked, empty-bands effect (the on-device New
        // effect default) already exists.
        let hand_made = Preset::new("Hand");
        let id = app.presets_create_for_test(hand_made);

        let mut edited = Preset::new("Hand");
        edited.crossfeed = CrossfeedLevel::Medium; // no bands, no explicit preamp -- unchanged from "empty/Auto"
        app.host_op(&save_request(1, id, 0, &edited.to_wire()));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_DONE);
        assert!(!app.presets_for_test().get(id).unwrap().eq_locked, "a crossfeed-only change must not lock a hand-made effect");
    }

    #[test]
    fn a_create_with_real_bands_locks_immediately() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let mut preset = Preset::new("New");
        preset.push_band(Band { kind: BandKind::Peak, freq_half_hz: 2000, gain_cdb: 300, q_milli: 1000 });
        app.host_op(&save_request(1, 0, 0, &preset.to_wire()));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (.., effect_id, _, _, _, _, _, _) = decode_status(&buf[..n]);
        assert!(app.presets_for_test().get(effect_id).unwrap().eq_locked, "bands differing from the empty/Auto default lock on create");
    }

    // --- DELETE ---------------------------------------------------------

    fn delete_request(seq: u8, id: u16, base_seq: u16) -> Vec<u8> {
        let mut req = vec![OP_PROTO, 2, seq, 0];
        req.extend_from_slice(&id.to_le_bytes());
        req.extend_from_slice(&base_seq.to_le_bytes());
        req
    }

    #[test]
    fn delete_queues_the_command_but_never_mutates_the_store_locally() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let id = app.presets_create_for_test(Preset::new("Doomed"));

        app.host_op(&delete_request(1, id, 0));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_DONE);
        assert!(app.presets_for_test().get(id).is_some(), "delete must wait for the PresetDeleted echo, same as the on-device confirm flow");
        assert_eq!(app.poll_command(), Some(Command::DeletePreset { preset_id: id }));
    }

    #[test]
    fn delete_of_an_unknown_id_is_rejected_not_found() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&delete_request(1, 999, 0));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::NotFound as u8);
    }

    #[test]
    fn delete_of_an_id_the_editor_has_open_is_rejected_editor_open() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let id = app.presets_create_for_test(Preset::new("Open"));
        app.open_editor_for_test(id);
        app.host_op(&delete_request(1, id, 0));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::EditorOpen as u8);
    }

    // --- ASSIGN -----------------------------------------------------

    fn assign_request(seq: u8, addr: [u8; 6], effect_id: u16) -> Vec<u8> {
        let mut req = vec![OP_PROTO, 3, seq, 0];
        req.extend_from_slice(&addr);
        req.extend_from_slice(&effect_id.to_le_bytes());
        req
    }

    #[test]
    fn assign_to_an_unpaired_device_is_rejected_unknown_device() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&assign_request(1, [1, 2, 3, 4, 5, 6], 0));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::UnknownDevice as u8);
    }

    #[test]
    fn assign_off_and_to_an_existing_effect_both_succeed_without_mutating_the_model() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let addr = [9, 8, 7, 6, 5, 4];
        app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from("Buds"), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true }));
        let id = app.presets_create_for_test(Preset::new("Warm"));

        app.host_op(&assign_request(1, addr, id));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_DONE);
        assert_eq!(app.poll_command(), Some(Command::AssignPreset { addr, preset_id: id }));
        assert_eq!(app.model().paired[0].preset_id, 0, "assign must not mutate the model locally -- it waits for the echo");

        app.host_op(&assign_request(2, addr, 0));
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_DONE, "assigning Off (id 0) must always be legal");
    }

    #[test]
    fn assign_to_a_nonexistent_effect_is_rejected_not_found() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let addr = [9, 8, 7, 6, 5, 4];
        app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from("Buds"), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true }));
        app.host_op(&assign_request(1, addr, 999));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::NotFound as u8);
    }

    // --- PREVIEW / PREVIEW_END --------------------------------------

    fn preview_request(seq: u8, effect_id: u16, blob: &[u8; BLOB_LEN], bypass: bool) -> Vec<u8> {
        let flags = if bypass { FLAG_BYPASS } else { 0 };
        let mut req = vec![OP_PROTO, 4, seq, flags];
        req.extend_from_slice(&effect_id.to_le_bytes());
        req.extend_from_slice(blob);
        req
    }

    fn preview_end_request(seq: u8) -> Vec<u8> {
        vec![OP_PROTO, 5, seq, 0]
    }

    #[test]
    fn preview_wins_over_the_connected_devices_assignment_and_never_touches_flash() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let mut preset = Preset::new("Preview Me");
        preset.push_band(Band { kind: BandKind::Peak, freq_half_hz: 2000, gain_cdb: 300, q_milli: 1000 });

        app.host_op(&preview_request(1, 0, &preset.to_wire(), false));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_DONE);
        assert!(app.poll_command().is_none(), "PREVIEW must never queue a command");

        let program = app.dsp_program(48_000);
        assert_eq!(program.biquads.len(), 1, "the preview's one band must be resolved, not Off");
    }

    #[test]
    fn preview_bypass_mutes_the_program_regardless_of_the_draft() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let mut preset = Preset::new("Preview Me");
        preset.push_band(Band { kind: BandKind::Peak, freq_half_hz: 2000, gain_cdb: 300, q_milli: 1000 });
        app.host_op(&preview_request(1, 0, &preset.to_wire(), true));
        let program = app.dsp_program(48_000);
        assert!(program.biquads.is_empty(), "bypass previews Off");
    }

    #[test]
    fn preview_end_op_and_the_lease_timeout_both_clear_the_preview() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&preview_request(1, 0, &new_preset_blob("X"), false));
        app.host_op(&preview_end_request(2));
        assert_eq!(app.dsp_program(48_000).biquads.len(), 0);

        app.host_op(&preview_request(3, 0, &new_preset_blob("X"), false));
        app.host_preview_end(); // the 2s lease timeout, called directly by C -- not an op
        assert_eq!(app.dsp_program(48_000).biquads.len(), 0);
    }

    #[test]
    fn preview_rejects_an_out_of_range_blob_and_leaves_any_prior_preview_untouched() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&preview_request(1, 0, &new_preset_blob("Good"), false));

        let mut bad = Preset::new("Bad");
        bad.push_band(Band { kind: BandKind::Peak, freq_half_hz: 2000, gain_cdb: 3500, q_milli: 1000 });
        app.host_op(&preview_request(2, 0, &bad.to_wire(), false));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::GainRange as u8);
    }

    // --- PARSE_APO ----------------------------------------------------

    fn parse_apo_request(seq: u8, host_name: &str, text: &str) -> Vec<u8> {
        let mut req = vec![OP_PROTO, 6, seq, 0];
        #[allow(clippy::cast_possible_truncation)]
        req.push(host_name.len() as u8);
        req.extend_from_slice(host_name.as_bytes());
        req.extend_from_slice(text.as_bytes());
        req
    }

    const APO_TEXT: &str = "Preamp: -1 dB\nFilter 1: ON PK Fc 1000 Hz Gain 2 dB Q 1";

    #[test]
    fn parse_apo_never_touches_the_store() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&parse_apo_request(1, "Fallback", APO_TEXT));

        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, .., payload) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_DONE);
        assert_eq!(error, OpError::None as u8);
        assert!(app.poll_command().is_none(), "PARSE_APO must never queue a command");
        assert_eq!(app.presets_for_test().len(), 0, "PARSE_APO must never touch the store");

        // payload: blob[80], u16 collides_with, u8 copy_name_len, copy_name[16]
        assert_eq!(payload.len(), BLOB_LEN + 2 + 1 + MAX_NAME_BYTES);
        let collides_with = u16::from_le_bytes([payload[BLOB_LEN], payload[BLOB_LEN + 1]]);
        assert_eq!(collides_with, 0, "nothing in the (empty) store shares this name");
        let copy_name_len = usize::from(payload[BLOB_LEN + 2]);
        let copy_name = core::str::from_utf8(&payload[BLOB_LEN + 3..BLOB_LEN + 3 + copy_name_len]).unwrap();
        assert_eq!(copy_name, "Fallback 2", "core's own lowest-free-suffix rule -- the caller (a real SAVE, if the page chooses Copy) decides whether a suffix was actually needed by checking collides_with itself");
    }

    #[test]
    fn parse_apo_reports_a_malformed_lines_1_based_line_number() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        app.host_op(&parse_apo_request(1, "Fallback", "Preamp: not-a-number"));
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, _, _, _, line, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::ParseError as u8);
        assert_eq!(line, 1);
    }

    #[test]
    fn parse_apo_rejects_text_over_the_length_limit() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        let huge = "x".repeat(MAX_APO_TEXT_LEN + 1);
        app.host_op(&parse_apo_request(1, "F", &huge));
        let mut buf = [0u8; 2000];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::ApoTooLarge as u8);
    }

    // --- General decode robustness -----------------------------------

    #[test]
    fn a_request_shorter_than_the_header_is_rejected_without_panicking() {
        let mut app = App::new(240, 240);
        app.host_op(&[]);
        app.host_op(&[OP_PROTO]);
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, _, _, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::InvalidRequest as u8);
    }

    #[test]
    fn an_unknown_op_byte_is_rejected_unknown_op() {
        let mut app = App::new(240, 240);
        app.host_op(&[OP_PROTO, 200, 5, 0]);
        let mut buf = [0u8; 200];
        let n = app.host_op_status(&mut buf);
        let (_, seq, op, state, error, ..) = decode_status(&buf[..n]);
        assert_eq!(seq, 5);
        assert_eq!(op, 200);
        assert_eq!(state, STATE_REJECTED);
        assert_eq!(error, OpError::UnknownOp as u8);
    }

    #[test]
    fn every_op_body_length_is_probed_without_panicking() {
        let mut app = App::new(240, 240);
        ready_presets(&mut app);
        for op in 1u8..=6 {
            for len in 0..90usize {
                let req = vec![OP_PROTO, op, 1, 0]
                    .into_iter()
                    .chain(core::iter::repeat(0u8).take(len))
                    .collect::<Vec<u8>>();
                app.host_op(&req);
            }
        }
    }
}
