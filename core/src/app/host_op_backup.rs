//! `HOST_OP` ops 14..20 -- device state backup / restore (bead
//! `pico-link-vu67.4`, design `.planning/design/2026-12-06-device-state-export-import.md`
//! sec 5; wire shape in `.planning/design/2026-12-06-backup-wire-protocol.md`).
//! Thin op layer over `App::export_backup` (S1) and `import::plan_import` /
//! `import::apply_import` (S2); no format or merge logic lives here.
//!
//! | op | Name | Body | Result payload |
//! |---|---|---|---|
//! | 14 | `BACKUP_PREPARE` | - | `u16 len, u32 crc32, u16 backup_seq` |
//! | 15 | `RESTORE_BEGIN` | `u16 total_len, u32 crc32` | - |
//! | 16 | `RESTORE_CHUNK` | `u16 offset, bytes (1..=1000)` | - |
//! | 17 | `RESTORE_PLAN` | - | plan summary + `u16 plan_token` |
//! | 18 | `RESTORE_APPLY` | `u16 plan_token` | - |
//! | 19 | `RESTORE_ABORT` | - | - |
//! | 20 | `RESTORE_STATUS` | - | `u8 state, done, total, failed, failed_kind, failed_index` |
//!
//! The image itself is read back by C from [`App::backup_image`] (the
//! `GET_BACKUP` 0x09 IN request is served from a C copy, S5).

use alloc::vec::Vec;

use super::backup::crc32;
use super::host_op::{HostOpStatus, OpError};
use super::import::{apply_import, plan_import, ImportDest, ImportError, ImportPlan, ImportSettingsState};
use super::App;
use crate::dsp::preset::PresetBlobError;
use crate::dsp::ValidateError;

/// Largest staged image (design sec 5.2).
pub(crate) const MAX_RESTORE_LEN: usize = 4096;
/// Largest `RESTORE_CHUNK` data length (the 1 KB mailbox minus headers).
pub(crate) const MAX_CHUNK_LEN: usize = 1000;
/// A queued write with no echo after this long is reported as failed.
const ECHO_TIMEOUT_US: u64 = 5_000_000;

const BEGIN_BODY_LEN: usize = 2 + 4;
const CHUNK_HEADER_LEN: usize = 2;
const APPLY_BODY_LEN: usize = 2;

/// `RESTORE_STATUS.state`.
#[allow(dead_code)] // documents the wire value; `Default` produces it
pub(crate) const PHASE_IDLE: u8 = 0;
pub(crate) const PHASE_RECEIVING: u8 = 1;
pub(crate) const PHASE_PLANNED: u8 = 2;
pub(crate) const PHASE_APPLYING: u8 = 3;
pub(crate) const PHASE_COMPLETE: u8 = 4;

/// `RESTORE_STATUS.failed_kind`.
#[allow(dead_code)] // documents the wire value; `Default` produces it
pub(crate) const FAILED_NONE: u8 = 0;
pub(crate) const FAILED_EFFECT: u8 = 1;
pub(crate) const FAILED_DEVICE: u8 = 2;

/// Section ids reported in a rejection's `effect_id` word.
const SECTION_EFFECTS: u16 = 2;
const SECTION_DEVICES: u16 = 3;

struct Staging {
    buf: Vec<u8>,
    filled: Vec<bool>,
    crc: u32,
}

#[derive(Default)]
struct Progress {
    done: u8,
    total: u8,
    failed: u8,
    failed_kind: u8,
    failed_index: u8,
    pending_effects: Vec<(u16, u8)>,
    pending_devices: Vec<([u8; 6], u8)>,
    started_us: u64,
}

impl Progress {
    fn fail(&mut self, kind: u8, index: u8) {
        if self.failed == 0 {
            self.failed_kind = kind;
            self.failed_index = index;
        }
        self.failed = self.failed.saturating_add(1);
    }
}

/// The restore session. `phase == PHASE_IDLE` is a fresh/aborted session.
#[derive(Default)]
pub(super) struct RestoreState {
    phase: u8,
    staging: Option<Staging>,
    plan: Option<ImportPlan>,
    token: u16,
    progress: Progress,
}

/// The image `BACKUP_PREPARE` published, and its counter.
#[derive(Default)]
pub(super) struct BackupPublished {
    image: Vec<u8>,
    seq: u16,
}

#[allow(clippy::cast_possible_truncation)] // image <= 1086 B, staging <= 4096 B
fn u16_len(n: usize) -> u16 {
    n as u16
}

#[allow(clippy::cast_possible_truncation)] // bounded by the 8-slot limits plus 4 settings
fn small(n: usize) -> u8 {
    n.min(255) as u8
}

fn rejected_at(seq: u8, op: u8, error: OpError, section: u16, index: u8, band: u16, value: f32) -> HostOpStatus {
    let mut s = HostOpStatus::rejected(seq, op, error);
    s.set_location(section, u16::from(index), band, value);
    s
}

/// Maps a plan/apply refusal onto the flat error vocabulary. For per-record
/// errors `effect_id` carries the section type (2 effects, 3 devices) and
/// `line` the 0-based record index; `band`/`value` as for SAVE range errors.
fn status_from_import_error(seq: u8, op: u8, err: ImportError) -> HostOpStatus {
    match err {
        ImportError::Decode(_) | ImportError::TooManyEffects | ImportError::TooManyDevices => HostOpStatus::rejected(seq, op, OpError::InvalidRequest),
        ImportError::EffectIdInvalid { index } | ImportError::DuplicateEffectId { index } => rejected_at(seq, op, OpError::InvalidRequest, SECTION_EFFECTS, index, 0, 0.0),
        ImportError::EffectNameInvalid { index } => rejected_at(seq, op, OpError::NameInvalid, SECTION_EFFECTS, index, 0, 0.0),
        ImportError::DuplicateEffectName { index } => rejected_at(seq, op, OpError::NameTaken, SECTION_EFFECTS, index, 0, 0.0),
        ImportError::EffectBlob { index, error } => {
            let e = match error {
                PresetBlobError::UnsupportedVersion { .. } => OpError::BlobVersion,
                PresetBlobError::TooManyBands { .. } => OpError::BandCount,
                PresetBlobError::ReservedBandKind { .. } => OpError::ReservedBandKind,
                PresetBlobError::InvalidNameUtf8 => OpError::NameInvalid,
                PresetBlobError::MicBoostOutOfRange { .. } => OpError::GainRange,
                PresetBlobError::PreampOutOfRange { .. } => OpError::PreampRange,
            };
            rejected_at(seq, op, e, SECTION_EFFECTS, index, 0, 0.0)
        }
        ImportError::EffectRange { index, error } => {
            let (e, band, value) = match error {
                ValidateError::TooManyBands { band_count } => (OpError::BandCount, u16_len(band_count), 0.0),
                ValidateError::GainOutOfRange { band_index, gain_db } => (OpError::GainRange, u16_len(band_index), gain_db),
                ValidateError::FreqOutOfRange { band_index, freq_hz } => (OpError::FreqRange, u16_len(band_index), freq_hz),
                ValidateError::QOutOfRange { band_index, q } => (OpError::QRange, u16_len(band_index), q),
                ValidateError::PreampOutOfRange { preamp_db } => (OpError::PreampRange, 0, preamp_db),
            };
            rejected_at(seq, op, e, SECTION_EFFECTS, index, band, value)
        }
        ImportError::DuplicateDevice { index } | ImportError::LdacQualityRange { index } | ImportError::DanglingPreset { index } => rejected_at(seq, op, OpError::InvalidRequest, SECTION_DEVICES, index, 0, 0.0),
        ImportError::StoreFull { effects_over, devices_over } => {
            let mut s = HostOpStatus::rejected(seq, op, OpError::StoreFull);
            s.set_payload(alloc::vec![effects_over, devices_over]);
            s
        }
    }
}

impl App {
    fn restore_settings_state(&self) -> ImportSettingsState {
        ImportSettingsState {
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
            usb_hires: self.model.borrow().usb_class.hires.on,
        }
    }

    fn backup_ready(&self) -> bool {
        self.model.borrow().store_status.is_some() && *self.presets_ready.borrow()
    }

    /// Plan/Apply/Prepare refuse while the person holding the device is
    /// busy (design sec 5.3): editor open, wizard open, or any connect
    /// attempt in flight.
    fn backup_guard(&self, seq: u8, op: u8) -> Option<HostOpStatus> {
        if self.editor_preview.borrow().is_some() {
            return Some(HostOpStatus::rejected(seq, op, OpError::EditorOpen));
        }
        if self.wizard_open() || self.model.borrow().attempt.is_some() {
            return Some(HostOpStatus::rejected(seq, op, OpError::DeviceBusy));
        }
        None
    }

    /// `true` while a restore apply is waiting for echoes: store-mutating
    /// host ops return `DEVICE_BUSY` (design sec 5.3).
    pub(super) fn restore_applying(&self) -> bool {
        self.restore.phase == PHASE_APPLYING
    }

    /// The image the last `BACKUP_PREPARE` published (empty before the first).
    #[must_use]
    pub fn backup_image(&self) -> &[u8] {
        &self.backup_published.image
    }

    /// Counter bumped by every successful `BACKUP_PREPARE` (`0` = none yet),
    /// so C copies the image to its publish buffer once per prepare.
    #[must_use]
    pub fn backup_seq(&self) -> u16 {
        self.backup_published.seq
    }

    fn plan_token(&self, image_crc: u32) -> u16 {
        let mut b = [0u8; 6];
        b[..4].copy_from_slice(&image_crc.to_le_bytes());
        b[4..].copy_from_slice(&self.current_library_rev().to_le_bytes());
        let h = crc32(&b);
        #[allow(clippy::cast_possible_truncation)] // folding a u32 hash to u16
        let t = (h ^ (h >> 16)) as u16;
        t.max(1)
    }

    /// Drops the staged image and plan (lease expiry / abort). Progress of a
    /// committed apply is kept so the page can still read the result.
    pub(super) fn restore_lease_expired(&mut self) {
        if matches!(self.restore.phase, PHASE_RECEIVING | PHASE_PLANNED) {
            self.restore = RestoreState::default();
        }
    }

    fn restore_maybe_complete(&mut self) {
        let p = &self.restore.progress;
        if self.restore.phase == PHASE_APPLYING && p.pending_effects.is_empty() && p.pending_devices.is_empty() {
            self.restore.phase = PHASE_COMPLETE;
            // Design sec 5: a restored class is a TRIAL, requested through the
            // same call as HOST_OP 27, and only after the rest is on flash.
            // A partially failed restore leaves the device as it was: the class
            // is dropped, never switched on top of missing effects/devices.
            // (A second op 27 within ~300 ms of the first, e.g. a restore
            // finishing while the page sends its own, is the host's race: the
            // firmware takes the later request, the earlier trial is replaced.)
            // The class and the 96 kHz toggle are sent back to back: C composes them
            // into ONE (class, 96 kHz) trial and reboots once both records are on
            // flash. A restored toggle on a device without it is dropped, never
            // sent: the restore must not fail on it.
            let class = self.usb_class_after_restore.take();
            let hires = self.usb_hires_after_restore.take().filter(|_| self.model.borrow().usb_class.hires.supported);
            if self.restore.progress.failed == 0 {
                if let Some(class) = class {
                    self.commands.borrow_mut().push_back(super::Command::SetUsbClass { class });
                }
                if let Some(on) = hires {
                    self.commands.borrow_mut().push_back(super::Command::SetUsbHires { on });
                }
            }
        }
    }

    pub(super) fn restore_on_preset_loaded(&mut self, id: u16) {
        if self.restore.phase != PHASE_APPLYING {
            return;
        }
        let p = &mut self.restore.progress;
        if let Some(pos) = p.pending_effects.iter().position(|(i, _)| *i == id) {
            p.pending_effects.remove(pos);
            p.done = p.done.saturating_add(1);
        }
        self.restore_maybe_complete();
    }

    pub(super) fn restore_on_preset_deleted(&mut self, id: u16) {
        if self.restore.phase != PHASE_APPLYING {
            return;
        }
        let p = &mut self.restore.progress;
        if let Some(pos) = p.pending_effects.iter().position(|(i, _)| *i == id) {
            let (_, index) = p.pending_effects.remove(pos);
            p.fail(FAILED_EFFECT, index);
        }
        self.restore_maybe_complete();
    }

    pub(super) fn restore_on_device_upserted(&mut self, addr: [u8; 6]) {
        if self.restore.phase != PHASE_APPLYING {
            return;
        }
        let p = &mut self.restore.progress;
        if let Some(pos) = p.pending_devices.iter().position(|(a, _)| *a == addr) {
            p.pending_devices.remove(pos);
            p.done = p.done.saturating_add(1);
        }
        self.restore_maybe_complete();
    }

    /// Echo timeout: every write still pending 5 s after APPLY is failed.
    pub(super) fn restore_tick(&mut self, now_us: u64) {
        if self.restore.phase != PHASE_APPLYING || now_us.saturating_sub(self.restore.progress.started_us) < ECHO_TIMEOUT_US {
            return;
        }
        let p = &mut self.restore.progress;
        let effects: Vec<(u16, u8)> = core::mem::take(&mut p.pending_effects);
        let devices: Vec<([u8; 6], u8)> = core::mem::take(&mut p.pending_devices);
        for (_, index) in effects {
            p.fail(FAILED_EFFECT, index);
        }
        for (_, index) in devices {
            p.fail(FAILED_DEVICE, index);
        }
        self.restore_maybe_complete();
    }

    /// `BACKUP_PREPARE` (op 14).
    pub(super) fn host_op_backup_prepare(&mut self, seq: u8, op: u8) -> HostOpStatus {
        if self.restore_applying() {
            return HostOpStatus::rejected(seq, op, OpError::DeviceBusy);
        }
        let Some(image) = self.export_backup() else {
            return HostOpStatus::rejected(seq, op, OpError::NotReady);
        };
        let crc = crc32(&image);
        let len = u16_len(image.len());
        self.backup_published.seq = self.backup_published.seq.wrapping_add(1).max(1);
        self.backup_published.image = image;
        let mut payload = Vec::with_capacity(8);
        payload.extend_from_slice(&len.to_le_bytes());
        payload.extend_from_slice(&crc.to_le_bytes());
        payload.extend_from_slice(&self.backup_published.seq.to_le_bytes());
        HostOpStatus::done_payload_pub(seq, op, payload)
    }

    /// `RESTORE_BEGIN` (op 15).
    pub(super) fn host_op_restore_begin(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        if body.len() < BEGIN_BODY_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        if self.restore_applying() {
            return HostOpStatus::rejected(seq, op, OpError::DeviceBusy);
        }
        if !self.backup_ready() {
            return HostOpStatus::rejected(seq, op, OpError::NotReady);
        }
        let total = usize::from(u16::from_le_bytes([body[0], body[1]]));
        let crc = u32::from_le_bytes([body[2], body[3], body[4], body[5]]);
        if total == 0 || total > MAX_RESTORE_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        self.restore = RestoreState {
            phase: PHASE_RECEIVING,
            staging: Some(Staging { buf: alloc::vec![0u8; total], filled: alloc::vec![false; total], crc }),
            ..RestoreState::default()
        };
        HostOpStatus::done(seq, op)
    }

    /// `RESTORE_CHUNK` (op 16).
    pub(super) fn host_op_restore_chunk(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        if body.len() <= CHUNK_HEADER_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        if !matches!(self.restore.phase, PHASE_RECEIVING | PHASE_PLANNED) {
            return HostOpStatus::rejected(seq, op, OpError::NoSession);
        }
        let offset = usize::from(u16::from_le_bytes([body[0], body[1]]));
        let data = &body[CHUNK_HEADER_LEN..];
        let Some(st) = self.restore.staging.as_mut() else {
            return HostOpStatus::rejected(seq, op, OpError::NoSession);
        };
        if data.len() > MAX_CHUNK_LEN || offset + data.len() > st.buf.len() {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        st.buf[offset..offset + data.len()].copy_from_slice(data);
        st.filled[offset..offset + data.len()].fill(true);
        // New bytes invalidate any plan made from the old ones.
        self.restore.plan = None;
        self.restore.phase = PHASE_RECEIVING;
        HostOpStatus::done(seq, op)
    }

    /// `RESTORE_PLAN` (op 17). Writes nothing.
    pub(super) fn host_op_restore_plan(&mut self, seq: u8, op: u8) -> HostOpStatus {
        if !matches!(self.restore.phase, PHASE_RECEIVING | PHASE_PLANNED) {
            return HostOpStatus::rejected(seq, op, OpError::NoSession);
        }
        if let Some(refusal) = self.backup_guard(seq, op) {
            return refusal;
        }
        self.restore.plan = None;
        self.restore.phase = PHASE_RECEIVING;
        let Some(st) = self.restore.staging.as_ref() else {
            return HostOpStatus::rejected(seq, op, OpError::NoSession);
        };
        if st.filled.iter().any(|f| !f) || crc32(&st.buf) != st.crc {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        let settings = self.restore_settings_state();
        let result = {
            let presets = self.presets.borrow();
            let model = self.model.borrow();
            plan_import(&st.buf, &ImportDest { settings, presets: &presets, paired: &model.paired })
        };
        let plan = match result {
            Ok(plan) => plan,
            Err(e) => return status_from_import_error(seq, op, e),
        };
        let token = self.plan_token(plan.image_crc);
        let mut payload = Vec::with_capacity(11 + plan.device_decision.len());
        payload.extend_from_slice(&[plan.settings_changed, plan.effects_create, plan.effects_overwrite, plan.devices_new, plan.devices_update, plan.devices_need_pairing, plan.skipped_unknown, 0, small(plan.device_decision.len())]);
        payload.extend(plan.device_decision.iter().map(|d| *d as u8));
        payload.extend_from_slice(&token.to_le_bytes());
        self.restore.plan = Some(plan);
        self.restore.token = token;
        self.restore.phase = PHASE_PLANNED;
        HostOpStatus::done_payload_pub(seq, op, payload)
    }

    /// `RESTORE_APPLY` (op 18).
    pub(super) fn host_op_restore_apply(&mut self, seq: u8, op: u8, body: &[u8]) -> HostOpStatus {
        if body.len() < APPLY_BODY_LEN {
            return HostOpStatus::rejected(seq, op, OpError::InvalidRequest);
        }
        if self.restore_applying() {
            return HostOpStatus::rejected(seq, op, OpError::DeviceBusy);
        }
        if self.restore.phase != PHASE_PLANNED || self.restore.plan.is_none() {
            return HostOpStatus::rejected(seq, op, OpError::NoSession);
        }
        if let Some(refusal) = self.backup_guard(seq, op) {
            return refusal;
        }
        let token = u16::from_le_bytes([body[0], body[1]]);
        let Some(image_crc) = self.restore.plan.as_ref().map(|p| p.image_crc) else {
            return HostOpStatus::rejected(seq, op, OpError::NoSession);
        };
        if token != self.restore.token || self.plan_token(image_crc) != self.restore.token {
            return HostOpStatus::rejected(seq, op, OpError::Conflict);
        }
        let settings = self.restore_settings_state();
        let paired = self.model.borrow().paired.clone();
        let Some(plan) = self.restore.plan.take() else {
            return HostOpStatus::rejected(seq, op, OpError::NoSession);
        };
        let applied = {
            let mut presets = self.presets.borrow_mut();
            apply_import(&plan, &settings, &mut presets, &paired)
        };
        let applied = match applied {
            Ok(a) => a,
            Err(e) => {
                self.restore.plan = Some(plan);
                return status_from_import_error(seq, op, e);
            }
        };

        let mut settings_done = 0u8;
        if let Some(v) = applied.display {
            let mut s = self.display_settings.borrow_mut();
            s.current = v;
            s.apply_pending = true;
            s.save_pending = true;
            settings_done += 1;
        }
        if let Some(v) = applied.np {
            let mut s = self.display_settings.borrow_mut();
            s.np = v;
            s.np_save_pending = true;
            settings_done += 1;
        }
        if let Some(v) = applied.brightness {
            self.request_screen_brightness(v);
            settings_done += 1;
        }
        if let Some(v) = applied.audio_warnings {
            self.request_audio_warnings(v);
            settings_done += 1;
        }
        if let Some(v) = applied.usb_hide {
            self.request_usb_hide(v);
            settings_done += 1;
        }
        if let Some(v) = applied.button_map {
            self.request_button_map(v);
            settings_done += 1;
        }
        if let Some(v) = applied.cushion {
            self.request_cushion_policy(v);
            settings_done += 1;
        }
        if let Some(v) = applied.abr_floor {
            self.request_abr_floor(v);
            settings_done += 1;
        }
        if let Some(v) = applied.usb_class {
            // A class switch reboots the device, so it waits until every other
            // write of this restore has landed (see `restore_maybe_complete`).
            self.usb_class_after_restore = Some(v);
            settings_done += 1;
        }
        if let Some(v) = applied.usb_hires {
            self.usb_hires_after_restore = Some(v);
            settings_done += 1;
        }
        {
            let mut q = self.commands.borrow_mut();
            for c in applied.commands {
                q.push_back(c);
            }
        }
        self.mark_model_changed();

        self.restore = RestoreState {
            phase: PHASE_APPLYING,
            staging: None,
            plan: None,
            token: 0,
            progress: Progress {
                done: settings_done,
                total: settings_done.saturating_add(applied.effect_writes).saturating_add(applied.device_writes),
                pending_effects: applied.effect_targets,
                pending_devices: applied.device_targets,
                started_us: self.now_us,
                ..Progress::default()
            },
        };
        self.restore_maybe_complete();
        HostOpStatus::done(seq, op)
    }

    /// `RESTORE_ABORT` (op 19): drops the staging buffer and any finished
    /// result. Refused (`DEVICE_BUSY`) while writes are in flight.
    pub(super) fn host_op_restore_abort(&mut self, seq: u8, op: u8) -> HostOpStatus {
        if self.restore_applying() {
            return HostOpStatus::rejected(seq, op, OpError::DeviceBusy);
        }
        self.restore = RestoreState::default();
        HostOpStatus::done(seq, op)
    }

    /// `RESTORE_STATUS` (op 20).
    pub(super) fn host_op_restore_status(&self, seq: u8, op: u8) -> HostOpStatus {
        let p = &self.restore.progress;
        HostOpStatus::done_payload_pub(seq, op, alloc::vec![self.restore.phase, p.done, p.total, p.failed, p.failed_kind, p.failed_index])
    }
}
