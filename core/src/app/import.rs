//! Device state import: plan + apply (bead `pico-link-vu67.6`, design
//! `.planning/design/2026-12-06-device-state-export-import.md` sec 5.2/5.3).
//!
//! Platform-free and pure over its inputs. [`plan_import`] decodes and
//! validates a staged image against the live model and writes **nothing**;
//! it refuses up front ([`ImportError::StoreFull`]) when the merged result
//! would not fit the 8 effect / 8 device slots. [`apply_import`] is a
//! non-destructive merge: nothing is deleted, the backup wins on conflicts,
//! devices match by headphone address, effects by byte-exact name (fresh ids
//! from the destination's allocator, device references remapped through a
//! `source_id -> new_id` map), settings are overwritten. The only thing it
//! mutates is the [`PresetStore`] it is handed (optimistically, exactly like
//! `host_op`'s SAVE); everything else is returned as [`Command`]s and
//! settings for the caller to feed through the ordinary latches.
//!
//! Validation lives here, not in the decoder (decode is structural): effect
//! count > 8, device count > 8, effect `source_id` 0 or repeated, repeated
//! or empty effect names, blob version / range (the same strict checks SAVE
//! uses), repeated device addresses, a device referencing a `source_id` not
//! in the image, and `ldac_quality` > 4. Duplicate *sections* are rejected
//! by the decoder itself ([`BackupError::DuplicateSection`]).
//!
//! Idempotence: apply emits a write only for a record that differs from the
//! destination, so applying the same image twice yields an identical model
//! and an empty second command list.

use alloc::string::String;
use alloc::vec::Vec;

use super::hw_button::ButtonMap;
use super::backup::{crc32, decode_backup, BackupError, BackupImage};
use super::events::Command;
use super::model::{PairedDevice, MAX_PAIRED_DEVICES};
use crate::audio::{AbrFloor, CushionPolicy};
use crate::dsp::{validate_preset, Preset, PresetBlobError, PresetStore, ValidateError, MAX_PRESETS, NO_PRESET_ID};
use crate::np_settings::NowPlayingSettings;
use crate::power::{DisplaySettings, ScreenBrightness};

/// Highest valid `ldac_quality` (4 = Adaptive); 0 = never chosen.
const LDAC_QUALITY_MAX: u8 = 4;

/// Why a plan (or an apply against changed live state) was refused. The
/// `index` fields are 0-based positions in the image's section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ImportError {
    Decode(BackupError),
    TooManyEffects,
    TooManyDevices,
    /// `source_id` 0 (reserved for Off) on an effect record.
    EffectIdInvalid { index: u8 },
    DuplicateEffectId { index: u8 },
    /// Empty name (SAVE's `NAME_INVALID`).
    EffectNameInvalid { index: u8 },
    DuplicateEffectName { index: u8 },
    EffectBlob { index: u8, error: PresetBlobError },
    EffectRange { index: u8, error: ValidateError },
    DuplicateDevice { index: u8 },
    /// A device references a nonzero `preset_source_id` that is not in the image.
    DanglingPreset { index: u8 },
    LdacQualityRange { index: u8 },
    /// The merge would not fit. Counts are how many records the destination
    /// is over by ("delete N effects / forget N devices, then try again").
    StoreFull { effects_over: u8, devices_over: u8 },
}

/// Per-device outcome, in image order (wire values are the design's 1..=3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeviceDecision {
    /// Not remembered here: created keyless (needs pairing).
    New = 1,
    /// Remembered here and bonded.
    UpdateBonded = 2,
    /// Remembered here but keyless.
    UpdateKeyless = 3,
}

/// Destination settings, so unchanged keys are neither counted nor written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImportSettingsState {
    pub display: DisplaySettings,
    pub cushion: CushionPolicy,
    pub abr_floor: AbrFloor,
    pub np: NowPlayingSettings,
    pub brightness: ScreenBrightness,
    pub audio_warnings: bool,
    pub usb_hide: bool,
    pub phone_control: bool,
    pub button_map: ButtonMap,
    /// The committed USB audio class, `0` = unknown (bead `pico-link-53wk.3`).
    pub usb_class: u8,
    /// The committed 96 kHz toggle (bead `pico-link-f1rf.16.8`).
    pub usb_hires: bool,
}

/// Everything the plan reads from the live model.
pub(crate) struct ImportDest<'a> {
    pub settings: ImportSettingsState,
    pub presets: &'a PresetStore,
    pub paired: &'a [PairedDevice],
}

/// A validated, decoded image plus its summary against the destination as it
/// was at plan time. [`apply_import`] re-derives every action from the live
/// state; the summary is for reporting only (the plan token is the caller's).
#[derive(Debug, Clone)]
pub(crate) struct ImportPlan {
    image: BackupImage,
    /// Parsed + validated effects, image order: `(source_id, preset)`.
    effects: Vec<(u16, Preset)>,
    /// CRC32 of the staged image (the header's), for the caller's plan token.
    pub image_crc: u32,
    pub settings_changed: u8,
    pub effects_create: u8,
    pub effects_overwrite: u8,
    pub devices_new: u8,
    pub devices_update: u8,
    /// New devices plus updated keyless ones.
    pub devices_need_pairing: u8,
    pub skipped_unknown: u8,
    pub device_decision: Vec<DeviceDecision>,
}

/// What [`apply_import`] produced for the caller to execute.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImportApplied {
    /// Effects first (`SavePreset`), then devices oldest-mru first (`ImportDevice`).
    pub commands: Vec<Command>,
    /// Settings that are present in the image AND differ; feed each through
    /// its normal setter/latch.
    pub display: Option<DisplaySettings>,
    pub cushion: Option<CushionPolicy>,
    pub abr_floor: Option<AbrFloor>,
    pub np: Option<NowPlayingSettings>,
    pub brightness: Option<ScreenBrightness>,
    pub audio_warnings: Option<bool>,
    pub usb_hide: Option<bool>,
    pub phone_control: Option<bool>,
    pub button_map: Option<ButtonMap>,
    /// The class to request as a TRIAL once the rest of the restore has landed.
    pub usb_class: Option<u8>,
    /// The 96 kHz toggle to request in the SAME trial as `usb_class`.
    pub usb_hires: Option<bool>,
    pub effect_writes: u8,
    pub device_writes: u8,
    /// `(destination preset id, image effect index)` per queued `SavePreset`,
    /// for echo tracking (S4).
    pub effect_targets: Vec<(u16, u8)>,
    /// `(addr, image device index)` per queued `ImportDevice`, for echo tracking (S4).
    pub device_targets: Vec<([u8; 6], u8)>,
}

/// Whether the destination holds a link key for `d` (`PairedDevice::bonded`, S3).
fn is_bonded(d: &PairedDevice) -> bool {
    d.bonded
}

#[allow(clippy::cast_possible_truncation)] // callers bound the value by the 8-slot limits or saturate first
fn small(n: usize) -> u8 {
    n.min(usize::from(u8::MAX)) as u8
}

fn find_effect_by_name(presets: &PresetStore, name: &str) -> Option<u16> {
    presets.iter().find(|(_, p)| p.name == name).map(|(id, _)| id)
}

fn validate_image(image: &BackupImage) -> Result<Vec<(u16, Preset)>, ImportError> {
    if image.effects.len() > MAX_PRESETS {
        return Err(ImportError::TooManyEffects);
    }
    if image.devices.len() > MAX_PAIRED_DEVICES {
        return Err(ImportError::TooManyDevices);
    }
    let mut effects: Vec<(u16, Preset)> = Vec::with_capacity(image.effects.len());
    for (i, e) in image.effects.iter().enumerate() {
        let index = small(i);
        if e.source_id == NO_PRESET_ID {
            return Err(ImportError::EffectIdInvalid { index });
        }
        if effects.iter().any(|(id, _)| *id == e.source_id) {
            return Err(ImportError::DuplicateEffectId { index });
        }
        let preset = Preset::from_wire_checked(&e.blob).map_err(|error| ImportError::EffectBlob { index, error })?;
        if preset.name.is_empty() {
            return Err(ImportError::EffectNameInvalid { index });
        }
        validate_preset(&preset).map_err(|error| ImportError::EffectRange { index, error })?;
        if effects.iter().any(|(_, p)| p.name == preset.name) {
            return Err(ImportError::DuplicateEffectName { index });
        }
        effects.push((e.source_id, preset));
    }
    for (i, d) in image.devices.iter().enumerate() {
        let index = small(i);
        if image.devices[..i].iter().any(|o| o.addr == d.addr) {
            return Err(ImportError::DuplicateDevice { index });
        }
        if d.ldac_quality > LDAC_QUALITY_MAX {
            return Err(ImportError::LdacQualityRange { index });
        }
        if d.preset_source_id != NO_PRESET_ID && !effects.iter().any(|(id, _)| *id == d.preset_source_id) {
            return Err(ImportError::DanglingPreset { index });
        }
    }
    Ok(effects)
}

/// Capacity of the merged result: `(effects_creates, devices_new)`, or
/// `StoreFull` when either union exceeds 8.
fn check_capacity(effects: &[(u16, Preset)], image: &BackupImage, presets: &PresetStore, paired: &[PairedDevice]) -> Result<(usize, usize), ImportError> {
    let effect_creates = effects.iter().filter(|(_, p)| find_effect_by_name(presets, &p.name).is_none()).count();
    let device_new = image.devices.iter().filter(|d| !paired.iter().any(|p| p.addr == d.addr)).count();
    let effects_over = (presets.len() + effect_creates).saturating_sub(MAX_PRESETS);
    let devices_over = (paired.len() + device_new).saturating_sub(MAX_PAIRED_DEVICES);
    if effects_over > 0 || devices_over > 0 {
        return Err(ImportError::StoreFull { effects_over: small(effects_over), devices_over: small(devices_over) });
    }
    Ok((effect_creates, device_new))
}

fn settings_changed(image: &BackupImage, s: &ImportSettingsState) -> u8 {
    let changed = [
        image.display.is_some_and(|v| v != s.display),
        image.cushion.is_some_and(|v| v != s.cushion),
        image.abr_floor.is_some_and(|v| v != s.abr_floor),
        image.np.is_some_and(|v| v != s.np),
        image.brightness.is_some_and(|v| v != s.brightness),
        image.audio_warnings != s.audio_warnings,
        image.usb_hide != s.usb_hide,
        image.phone_control.is_some_and(|v| v != s.phone_control),
        image.button_map.is_some_and(|v| v != s.button_map),
        image.usb_class.is_some_and(|v| v != s.usb_class),
        image.usb_hires.is_some_and(|v| v != s.usb_hires),
    ];
    small(changed.iter().filter(|c| **c).count())
}

/// Decodes, validates and plans `bytes` against `dest`. Writes nothing.
///
/// # Errors
///
/// [`ImportError`]: decode failure, any validation failure, or `StoreFull`.
pub(crate) fn plan_import(bytes: &[u8], dest: &ImportDest<'_>) -> Result<ImportPlan, ImportError> {
    let image = decode_backup(bytes).map_err(ImportError::Decode)?;
    let effects = validate_image(&image)?;
    let (effect_creates, device_new) = check_capacity(&effects, &image, dest.presets, dest.paired)?;

    let device_decision: Vec<DeviceDecision> = image
        .devices
        .iter()
        .map(|d| match dest.paired.iter().find(|p| p.addr == d.addr) {
            None => DeviceDecision::New,
            Some(p) if is_bonded(p) => DeviceDecision::UpdateBonded,
            Some(_) => DeviceDecision::UpdateKeyless,
        })
        .collect();
    // Count only REAL differences, mirroring apply_import's skip rules, so an
    // idempotent re-plan reports nothing to do.
    let effects_overwrite = effects
        .iter()
        .filter(|(_, p)| find_effect_by_name(dest.presets, &p.name).and_then(|id| dest.presets.get(id)).is_some_and(|cur| cur.to_wire() != p.to_wire()))
        .count();
    let devices_update = image
        .devices
        .iter()
        .filter(|d| {
            let Some(cur) = dest.paired.iter().find(|p| p.addr == d.addr) else { return false };
            let name_same = d.name.is_empty() || d.name == cur.name;
            let q_same = d.ldac_quality == 0 || d.ldac_quality == cur.ldac_quality;
            let codec_same = d.codec_id == 0 || d.codec_id == cur.codec_id;
            let preset_same = if d.preset_source_id == NO_PRESET_ID {
                cur.preset_id == NO_PRESET_ID
            } else {
                effects
                    .iter()
                    .find(|(id, _)| *id == d.preset_source_id)
                    .and_then(|(_, p)| find_effect_by_name(dest.presets, &p.name))
                    .is_some_and(|id| id == cur.preset_id)
            };
            !(name_same && q_same && codec_same && preset_same)
        })
        .count();
    let keyless = device_decision.iter().filter(|d| **d != DeviceDecision::UpdateBonded).count();

    Ok(ImportPlan {
        image_crc: crc32(bytes),
        settings_changed: settings_changed(&image, &dest.settings),
        effects_create: small(effect_creates),
        effects_overwrite: small(effects_overwrite),
        devices_new: small(device_new),
        devices_update: small(devices_update),
        devices_need_pairing: small(keyless),
        skipped_unknown: u8::try_from(image.skipped_unknown).unwrap_or(u8::MAX),
        device_decision,
        effects,
        image,
    })
}

/// Applies `plan` as a non-destructive merge against the LIVE state
/// (`presets` is mutated optimistically, like SAVE; `paired` is read only).
///
/// # Errors
///
/// `StoreFull` if the live state grew since planning; nothing is touched then.
pub(crate) fn apply_import(plan: &ImportPlan, settings: &ImportSettingsState, presets: &mut PresetStore, paired: &[PairedDevice]) -> Result<ImportApplied, ImportError> {
    check_capacity(&plan.effects, &plan.image, presets, paired)?;

    let mut commands = Vec::new();
    let mut effect_writes = 0u8;
    // source_id -> destination id.
    let mut remap: Vec<(u16, u16)> = Vec::with_capacity(plan.effects.len());
    let mut effect_targets: Vec<(u16, u8)> = Vec::new();
    for (eidx, (source_id, preset)) in plan.effects.iter().enumerate() {
        let id = if let Some(id) = find_effect_by_name(presets, &preset.name) {
            // Overwrite verbatim (including eq_locked) only when it differs.
            if presets.get(id).is_some_and(|cur| cur.to_wire() != preset.to_wire()) {
                presets.update(id, preset.clone());
                commands.push(Command::SavePreset { preset_id: id, blob: preset.to_wire().to_vec() });
                effect_writes += 1;
                effect_targets.push((id, small(eidx)));
            }
            id
        } else {
            let id = presets.create(preset.clone());
            commands.push(Command::SavePreset { preset_id: id, blob: preset.to_wire().to_vec() });
            effect_writes += 1;
            effect_targets.push((id, small(eidx)));
            id
        };
        remap.push((*source_id, id));
    }

    let mut devices: Vec<(usize, &super::backup::BackupDevice)> = plan.image.devices.iter().enumerate().collect();
    // Unstable sort (no 4 KB driftsort scratch on the main stack, fl24.2);
    // the index tiebreak keeps the order identical to the stable sort.
    devices.sort_unstable_by(|(ia, a), (ib, b)| a.mru_seq.cmp(&b.mru_seq).then(a.addr.cmp(&b.addr)).then(ia.cmp(ib)));
    let mut device_writes = 0u8;
    let mut device_targets: Vec<([u8; 6], u8)> = Vec::new();
    for (didx, d) in devices {
        let preset_id = if d.preset_source_id == NO_PRESET_ID {
            NO_PRESET_ID
        } else {
            remap.iter().find(|(s, _)| *s == d.preset_source_id).map_or(NO_PRESET_ID, |(_, id)| *id)
        };
        let (name, ldac_quality, codec_id) = match paired.iter().find(|p| p.addr == d.addr) {
            Some(cur) => {
                // An empty name / never-chosen quality in the backup carries no
                // information: keep what is here rather than erase it.
                let name: String = if d.name.is_empty() { cur.name.clone() } else { d.name.clone() };
                let q = if d.ldac_quality == 0 { cur.ldac_quality } else { d.ldac_quality };
                let codec = if d.codec_id == 0 { cur.codec_id } else { d.codec_id };
                if name == cur.name && q == cur.ldac_quality && codec == cur.codec_id && preset_id == cur.preset_id {
                    continue;
                }
                (name, q, codec)
            }
            None => (d.name.clone(), d.ldac_quality, d.codec_id),
        };
        commands.push(Command::ImportDevice { addr: d.addr, name, codec_id, ldac_quality, preset_id });
        device_targets.push((d.addr, small(didx)));
        device_writes += 1;
    }

    Ok(ImportApplied {
        commands,
        display: plan.image.display.filter(|v| *v != settings.display),
        cushion: plan.image.cushion.filter(|v| *v != settings.cushion),
        abr_floor: plan.image.abr_floor.filter(|v| *v != settings.abr_floor),
        np: plan.image.np.filter(|v| *v != settings.np),
        brightness: plan.image.brightness.filter(|v| *v != settings.brightness),
        audio_warnings: Some(plan.image.audio_warnings).filter(|v| *v != settings.audio_warnings),
        usb_hide: Some(plan.image.usb_hide).filter(|v| *v != settings.usb_hide),
        phone_control: plan.image.phone_control.filter(|v| *v != settings.phone_control),
        button_map: plan.image.button_map.filter(|v| *v != settings.button_map),
        usb_class: plan.image.usb_class.filter(|v| *v != settings.usb_class),
        usb_hires: plan.image.usb_hires.filter(|v| *v != settings.usb_hires),
        effect_writes,
        device_writes,
        effect_targets,
        device_targets,
    })
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;
    use alloc::vec;

    use super::super::backup::{encode_backup, BackupSource, DEVICE_REC_LEN, EFFECT_REC_LEN, HEADER_LEN, SECTION_DEVICES, SECTION_EFFECTS, SECTION_SETTINGS};
    use super::super::model::{BoardId, PlatformInfo};
    use super::*;
    use crate::np_settings::{IdleViewDelay, ViewBright, ViewStyle};
    use crate::power::{ScreensaverMode, ScreensaverTimeout};

    fn addr(b: u8) -> [u8; 6] {
        [0x02, 0x00, 0x00, 0x00, 0x00, b]
    }

    fn np(home_block: bool) -> NowPlayingSettings {
        NowPlayingSettings { home_block, idle_view: IdleViewDelay::Min1, style: ViewStyle::Split, bright: ViewBright::P50, album_art: false, level_meter: false, status_bar: false }
    }

    fn settings_a() -> ImportSettingsState {
        ImportSettingsState {
            display: DisplaySettings { mode: ScreensaverMode::Dim, timeout: ScreensaverTimeout::Min5, ..DisplaySettings::default() },
            cushion: CushionPolicy::Stable,
            abr_floor: AbrFloor::Kbps246,
            np: np(false),
            brightness: ScreenBrightness::P50,
            audio_warnings: false,
            usb_hide: false,
            phone_control: true,
            button_map: ButtonMap::default(),
            usb_class: 0,
            usb_hires: false,
        }
    }

    fn settings_default() -> ImportSettingsState {
        ImportSettingsState { display: DisplaySettings::default(), cushion: CushionPolicy::default(), abr_floor: AbrFloor::default(), np: np(true), brightness: ScreenBrightness::default(), audio_warnings: false, usb_hide: false, phone_control: true, button_map: ButtonMap::default(), usb_class: 0, usb_hires: false }
    }

    fn image(presets: &PresetStore, paired: &[PairedDevice]) -> Vec<u8> {
        let s = settings_a();
        encode_backup(&BackupSource {
            platform: Some(PlatformInfo { board: BoardId::PimoroniPicoPlus2W, local_addr: [1; 6], fw_build: 1 }),
            display: s.display,
            cushion: s.cushion,
            abr_floor: s.abr_floor,
            np: s.np,
            brightness: s.brightness,
            audio_warnings: s.audio_warnings,
            usb_hide: s.usb_hide,
            phone_control: s.phone_control,
            button_map: s.button_map,
            usb_class: s.usb_class,
            usb_hires: s.usb_hires,
            presets,
            paired,
        })
    }

    /// Source board: effects Warm, Bright; devices A (Warm), B (Off).
    fn source() -> (PresetStore, Vec<PairedDevice>) {
        let mut presets = PresetStore::new();
        let warm = presets.create(Preset::new("Warm"));
        presets.create(Preset::new("Bright"));
        let paired = vec![
            PairedDevice { addr: addr(1), name: "XM5".to_string(), mru_seq: 3, codec_id: 0, codecs: 0, ldac_quality: 1, preset_id: warm, bonded: true },
            PairedDevice { addr: addr(2), name: "Buds".to_string(), mru_seq: 9, codec_id: 0, codecs: 0, ldac_quality: 4, preset_id: 0, bonded: true },
        ];
        (presets, paired)
    }

    fn dest<'a>(settings: ImportSettingsState, presets: &'a PresetStore, paired: &'a [PairedDevice]) -> ImportDest<'a> {
        ImportDest { settings, presets, paired }
    }

    /// Re-assembles an image from raw sections, fixing length and crc.
    fn reassemble(base: &[u8], sections: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut out = base[..HEADER_LEN].to_vec();
        out[13] = u8::try_from(sections.len()).unwrap();
        for (ty, payload) in sections {
            out.push(*ty);
            out.push(0);
            out.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_le_bytes());
            out.extend_from_slice(payload);
        }
        let total = u16::try_from(out.len()).unwrap();
        out[6..8].copy_from_slice(&total.to_le_bytes());
        out[8..12].fill(0);
        let crc = crc32(&out);
        out[8..12].copy_from_slice(&crc.to_le_bytes());
        out
    }

    fn split(bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut pos = HEADER_LEN;
        let mut v = Vec::new();
        for _ in 0..bytes[13] {
            let len = usize::from(u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]));
            v.push((bytes[pos], bytes[pos + 4..pos + 4 + len].to_vec()));
            pos += 4 + len;
        }
        v
    }

    fn section_mut(secs: &mut [(u8, Vec<u8>)], ty: u8) -> &mut Vec<u8> {
        &mut secs.iter_mut().find(|(t, _)| *t == ty).unwrap().1
    }

    /// Simulates C echoing every command back into a destination model.
    fn echo(cmds: &[Command], paired: &mut Vec<PairedDevice>, seq: &mut u32) {
        for c in cmds {
            if let Command::ImportDevice { addr, name, codec_id, ldac_quality, preset_id } = c {
                if let Some(p) = paired.iter_mut().find(|p| p.addr == *addr) {
                    p.name.clone_from(name);
                    p.ldac_quality = *ldac_quality;
                    p.codec_id = *codec_id;
                    p.preset_id = *preset_id;
                } else {
                    *seq += 1;
                    paired.push(PairedDevice { addr: *addr, name: name.clone(), mru_seq: *seq, codec_id: *codec_id, codecs: 0, ldac_quality: *ldac_quality, preset_id: *preset_id, bonded: false });
                }
            }
        }
    }

    #[test]
    fn plan_against_an_empty_destination_creates_everything_keyless() {
        let (sp, sd) = source();
        let bytes = image(&sp, &sd);
        let (dp, dd) = (PresetStore::new(), vec![]);
        let plan = plan_import(&bytes, &dest(settings_default(), &dp, &dd)).unwrap();
        assert_eq!((plan.effects_create, plan.effects_overwrite), (2, 0));
        assert_eq!((plan.devices_new, plan.devices_update, plan.devices_need_pairing), (2, 0, 2));
        assert_eq!(plan.device_decision, vec![DeviceDecision::New; 2]);
        assert_eq!(plan.settings_changed, 5);
        assert_eq!(plan.skipped_unknown, 0);
        assert_eq!(plan.image_crc, crc32(&bytes));
        // Planning wrote nothing.
        assert!(dp.is_empty() && dd.is_empty());
    }

    #[test]
    fn apply_merges_by_name_and_address_deleting_nothing() {
        let (sp, sd) = source();
        let bytes = image(&sp, &sd);

        // Destination: has "Warm" (different content, id 7), a dest-only effect,
        // device A (different name/quality/effect) and a dest-only device.
        let mut dp = PresetStore::new();
        dp.load(7, Preset::new("Warm"));
        let mut changed = Preset::new("Warm");
        changed.eq_locked = true;
        // Make dest "Warm" differ from the backup's by locking it.
        dp.update(7, changed);
        dp.load(8, Preset::new("Mine"));
        let dd = vec![
            PairedDevice { addr: addr(1), name: "old".to_string(), mru_seq: 50, codec_id: 0, codecs: 0, ldac_quality: 2, preset_id: 8, bonded: true },
            PairedDevice { addr: addr(9), name: "Only here".to_string(), mru_seq: 60, codec_id: 0, codecs: 0, ldac_quality: 3, preset_id: 8, bonded: true },
        ];
        let plan = plan_import(&bytes, &dest(settings_default(), &dp, &dd)).unwrap();
        assert_eq!((plan.effects_create, plan.effects_overwrite), (1, 1));
        assert_eq!((plan.devices_new, plan.devices_update, plan.devices_need_pairing), (1, 1, 1));
        assert_eq!(plan.device_decision, vec![DeviceDecision::UpdateBonded, DeviceDecision::New]);

        let out = apply_import(&plan, &settings_default(), &mut dp, &dd).unwrap();

        // Nothing deleted: Mine survives, Warm kept id 7 and took the backup's bytes.
        assert_eq!(dp.len(), 3);
        assert!(dp.get(8).is_some());
        assert!(!dp.get(7).unwrap().eq_locked);
        let bright = find_effect_by_name(&dp, "Bright").unwrap();
        assert!(bright > 8, "fresh id from the destination allocator, got {bright}");

        // Commands: effects first, then devices oldest-mru first, references remapped.
        let kinds: Vec<_> = out.commands.iter().map(|c| matches!(c, Command::SavePreset { .. })).collect();
        assert_eq!(kinds, vec![true, true, false, false]);
        assert_eq!(out.commands[2], Command::ImportDevice { addr: addr(1), name: "XM5".to_string(), codec_id: 0, ldac_quality: 1, preset_id: 7 });
        assert_eq!(out.commands[3], Command::ImportDevice { addr: addr(2), name: "Buds".to_string(), codec_id: 0, ldac_quality: 4, preset_id: 0 });
        assert_eq!((out.effect_writes, out.device_writes), (2, 2));
        assert!(out.display.is_some() && out.cushion.is_some() && out.abr_floor.is_some() && out.np.is_some());
    }

    /// Bead `pico-link-0o7o`: "Audio warnings" round-trips as key 7; an image
    /// without the key (older firmware, or Off) restores as Off.
    #[test]
    fn audio_warnings_round_trip_and_an_absent_key_means_off() {
        let (presets, paired) = source();
        let off = image(&presets, &paired);
        let on_settings = ImportSettingsState { audio_warnings: true, ..settings_a() };
        let on = encode_backup(&BackupSource {
            platform: None,
            display: on_settings.display,
            cushion: on_settings.cushion,
            abr_floor: on_settings.abr_floor,
            np: on_settings.np,
            brightness: on_settings.brightness,
            audio_warnings: true,
            usb_hide: false,
            phone_control: true,
            button_map: ButtonMap::default(),
            usb_class: 0,
            usb_hires: false,
            presets: &presets,
            paired: &paired,
        });
        for (bytes, expected) in [(&on, true), (&off, false)] {
            let dest_state = ImportSettingsState { audio_warnings: !expected, ..settings_a() };
            let plan = plan_import(bytes, &dest(dest_state, &presets, &paired)).unwrap();
            assert_eq!(plan.settings_changed, 1);
            let mut live = PresetStore::new();
            let applied = apply_import(&plan, &dest_state, &mut live, &[]).unwrap();
            assert_eq!(applied.audio_warnings, Some(expected));
        }
    }

    /// Bead `pico-link-dag6.6`: "Hide USB audio" round-trips as key 10, written
    /// only when On; an image without the key (older firmware, or Off) restores
    /// as Off; a value other than 0 or 1 fails the decode.
    #[test]
    fn usb_hide_round_trips_and_an_absent_key_means_off() {
        use super::super::backup::{decode_backup, BackupError, KEY_USB_HIDE};
        let (presets, paired) = source();
        let s = settings_a();
        let with_hide = |on| {
            encode_backup(&BackupSource {
                platform: None,
                display: s.display,
                cushion: s.cushion,
                abr_floor: s.abr_floor,
                np: s.np,
                brightness: s.brightness,
                audio_warnings: s.audio_warnings,
                usb_hide: on,
                phone_control: true,
                button_map: ButtonMap::default(),
                usb_class: 0,
                usb_hires: false,
                presets: &presets,
                paired: &paired,
            })
        };
        assert_eq!(with_hide(false).len() + 3, with_hide(true).len(), "written only when On");
        for expected in [true, false] {
            let dest_state = ImportSettingsState { usb_hide: !expected, ..settings_a() };
            let plan = plan_import(&with_hide(expected), &dest(dest_state, &presets, &paired)).unwrap();
            assert_eq!(plan.settings_changed, 1);
            let applied = apply_import(&plan, &dest_state, &mut PresetStore::new(), &[]).unwrap();
            assert_eq!(applied.usb_hide, Some(expected));
        }
        let mut bad = with_hide(true);
        let at = bad.windows(3).position(|w| w == [KEY_USB_HIDE, 1, 1]).unwrap();
        bad[at + 2] = 2;
        bad[8..12].fill(0);
        let crc = super::super::backup::crc32(&bad);
        bad[8..12].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode_backup(&bad), Err(BackupError::InvalidSetting(KEY_USB_HIDE)));
    }

    /// Bead `pico-link-l838.22.4`: "Phone control" is key 11, ALWAYS written (even
    /// at the default On); an image without it leaves the setting unchanged; a
    /// value other than 0 or 1 fails the decode.
    #[test]
    fn phone_control_round_trips_is_always_written_and_an_absent_key_changes_nothing() {
        use super::super::backup::{decode_backup, BackupError, KEY_PHONE_CONTROL};
        let (presets, paired) = source();
        let s = settings_a();
        let with_pc = |on| {
            encode_backup(&BackupSource {
                platform: None,
                display: s.display,
                cushion: s.cushion,
                abr_floor: s.abr_floor,
                np: s.np,
                brightness: s.brightness,
                audio_warnings: s.audio_warnings,
                usb_hide: s.usb_hide,
                phone_control: on,
                button_map: s.button_map,
                usb_class: 0,
                usb_hires: false,
                presets: &presets,
                paired: &paired,
            })
        };
        assert_eq!(with_pc(true).len(), with_pc(false).len(), "written at either value");
        assert_eq!(decode_backup(&with_pc(true)).unwrap().phone_control, Some(true));
        assert_eq!(decode_backup(&with_pc(false)).unwrap().phone_control, Some(false));
        for expected in [true, false] {
            let dest_state = ImportSettingsState { phone_control: !expected, ..settings_a() };
            let plan = plan_import(&with_pc(expected), &dest(dest_state, &presets, &paired)).unwrap();
            assert_eq!(plan.settings_changed, 1);
            let applied = apply_import(&plan, &dest_state, &mut PresetStore::new(), &[]).unwrap();
            assert_eq!(applied.phone_control, Some(expected));
        }
        // An older image without key 11: the destination keeps its value.
        let mut old = with_pc(false);
        let at = old.windows(3).position(|w| w == [KEY_PHONE_CONTROL, 1, 0]).unwrap();
        old[at] = 200;
        old[8..12].fill(0);
        let crc = super::super::backup::crc32(&old);
        old[8..12].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode_backup(&old).unwrap().phone_control, None);
        let dest_state = ImportSettingsState { phone_control: true, ..settings_a() };
        let plan = plan_import(&old, &dest(dest_state, &presets, &paired)).unwrap();
        assert_eq!(plan.settings_changed, 0);
        assert_eq!(apply_import(&plan, &dest_state, &mut PresetStore::new(), &[]).unwrap().phone_control, None);
        // A value other than 0 or 1.
        let mut bad = with_pc(true);
        let at = bad.windows(3).position(|w| w == [KEY_PHONE_CONTROL, 1, 1]).unwrap();
        bad[at + 2] = 2;
        bad[8..12].fill(0);
        let crc = super::super::backup::crc32(&bad);
        bad[8..12].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode_backup(&bad), Err(BackupError::InvalidSetting(KEY_PHONE_CONTROL)));
    }

    /// The hardware-button map round-trips as key 8 and is always written (even
    /// at the default). An image without the key leaves the map unchanged, and
    /// an unknown action id fails the decode.
    #[test]
    fn button_map_round_trips_is_always_written_and_an_absent_key_changes_nothing() {
        use super::super::backup::{decode_backup, BackupError, KEY_BUTTON_MAP};
        let (presets, paired) = source();
        let custom = ButtonMap::from_wire([2, 0, 6]);
        let s = settings_a();
        let with_map = |map| {
            encode_backup(&BackupSource {
                platform: None,
                display: s.display,
                cushion: s.cushion,
                abr_floor: s.abr_floor,
                np: s.np,
                brightness: s.brightness,
                audio_warnings: s.audio_warnings,
                usb_hide: s.usb_hide,
                phone_control: s.phone_control,
                button_map: map,
                usb_class: 0,
                usb_hires: false,
                presets: &presets,
                paired: &paired,
            })
        };
        assert_eq!(with_map(ButtonMap::default()).len(), with_map(custom).len(), "written even at the default");
        assert_eq!(decode_backup(&with_map(ButtonMap::default())).unwrap().button_map, Some(ButtonMap::default()));
        for map in [custom, ButtonMap::default()] {
            let other = if map == custom { ButtonMap::default() } else { custom };
            let dest_state = ImportSettingsState { button_map: other, ..settings_a() };
            let plan = plan_import(&with_map(map), &dest(dest_state, &presets, &paired)).unwrap();
            assert_eq!(plan.settings_changed, 1);
            let applied = apply_import(&plan, &dest_state, &mut PresetStore::new(), &[]).unwrap();
            assert_eq!(applied.button_map, Some(map));
        }

        // An older image that omits key 8 must leave the destination's map alone.
        let mut old = with_map(custom);
        let at = old.windows(5).position(|w| w == [KEY_BUTTON_MAP, 3, 2, 0, 6]).unwrap();
        // Rewrite the key id to an unused one so the decoder skips it as unknown.
        old[at] = 200;
        old[8..12].fill(0);
        let crc = super::super::backup::crc32(&old);
        old[8..12].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode_backup(&old).unwrap().button_map, None);
        let dest_state = ImportSettingsState { button_map: custom, ..settings_a() };
        let plan = plan_import(&old, &dest(dest_state, &presets, &paired)).unwrap();
        assert_eq!(plan.settings_changed, 0, "an absent key is not a difference");
        let applied = apply_import(&plan, &dest_state, &mut PresetStore::new(), &[]).unwrap();
        assert_eq!(applied.button_map, None, "the map is left unchanged");

        let mut bad = with_map(custom);
        let at = bad.windows(5).position(|w| w == [KEY_BUTTON_MAP, 3, 2, 0, 6]).unwrap();
        bad[at + 2] = 9;
        bad[8..12].fill(0);
        let crc = super::super::backup::crc32(&bad);
        bad[8..12].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode_backup(&bad), Err(BackupError::InvalidSetting(KEY_BUTTON_MAP)));
    }

    #[test]
    fn plan_counts_only_real_differences() {
        let (sp, sd) = source();
        let bytes = image(&sp, &sd);
        let (mut dp, mut dd) = source();
        // Identical destination: nothing to do.
        let p = plan_import(&bytes, &dest(settings_a(), &dp, &dd)).unwrap();
        assert_eq!((p.effects_overwrite, p.devices_update, p.settings_changed), (0, 0, 0));
        // One effect and one device really differ.
        let bright = find_effect_by_name(&dp, "Bright").unwrap();
        let mut changed = dp.get(bright).unwrap().clone();
        changed.eq_locked = !changed.eq_locked;
        dp.update(bright, changed);
        dd[1].ldac_quality = 2;
        let p = plan_import(&bytes, &dest(settings_a(), &dp, &dd)).unwrap();
        assert_eq!((p.effects_overwrite, p.devices_update), (1, 1));
    }

    #[test]
    fn applying_twice_is_idempotent() {
        let (sp, sd) = source();
        let bytes = image(&sp, &sd);
        let mut dp = PresetStore::new();
        let mut dd: Vec<PairedDevice> = vec![];
        let mut seq = 0;
        let mut settings = settings_default();

        let plan = plan_import(&bytes, &dest(settings, &dp, &dd)).unwrap();
        let first = apply_import(&plan, &settings, &mut dp, &dd).unwrap();
        echo(&first.commands, &mut dd, &mut seq);
        settings = settings_a();
        let snapshot: Vec<_> = dp.iter().map(|(i, p)| (i, p.to_wire())).collect();
        let dd_snapshot = dd.clone();
        assert_eq!((first.effect_writes, first.device_writes), (2, 2));

        let plan2 = plan_import(&bytes, &dest(settings, &dp, &dd)).unwrap();
        assert_eq!((plan2.effects_create, plan2.devices_new, plan2.settings_changed), (0, 0, 0));
        assert_eq!((plan2.effects_overwrite, plan2.devices_update), (0, 0), "identical re-plan has nothing to do");
        assert_eq!(plan2.device_decision, vec![DeviceDecision::UpdateKeyless; 2], "echoed imports are keyless until paired");
        let second = apply_import(&plan2, &settings, &mut dp, &dd).unwrap();
        echo(&second.commands, &mut dd, &mut seq);
        assert!(second.commands.is_empty(), "second apply must write nothing: {:?}", second.commands);
        assert!(second.display.is_none() && second.cushion.is_none() && second.abr_floor.is_none() && second.np.is_none());
        assert_eq!(dp.iter().map(|(i, p)| (i, p.to_wire())).collect::<Vec<_>>(), snapshot);
        assert_eq!(dd, dd_snapshot);
        // The device->effect link survived the fresh-id remap.
        let warm = find_effect_by_name(&dp, "Warm").unwrap();
        assert_eq!(dd.iter().find(|p| p.addr == addr(1)).unwrap().preset_id, warm);
    }

    #[test]
    fn an_empty_backup_name_and_unset_quality_do_not_erase_the_destination() {
        let (sp, mut sd) = source();
        sd[1].name = String::new();
        sd[1].ldac_quality = 0;
        let bytes = image(&sp, &sd);
        let mut dp = PresetStore::new();
        let dd = vec![PairedDevice { addr: addr(2), name: "Named here".to_string(), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 3, preset_id: 0, bonded: true }];
        let plan = plan_import(&bytes, &dest(settings_a(), &dp, &dd)).unwrap();
        let out = apply_import(&plan, &settings_a(), &mut dp, &dd).unwrap();
        assert!(!out.commands.contains(&Command::ImportDevice { addr: addr(2), name: String::new(), codec_id: 0, ldac_quality: 0, preset_id: 0 }));
        assert_eq!(out.device_writes, 1, "only device 1 is new; device 2 is unchanged after keep-rules");
    }

    #[test]
    fn plan_refuses_when_effects_will_not_fit() {
        let mut sp = PresetStore::new();
        for n in 0..MAX_PRESETS {
            sp.create(Preset::new(&alloc::format!("S{n}")));
        }
        let bytes = image(&sp, &[]);
        let mut dp = PresetStore::new();
        dp.create(Preset::new("D0"));
        dp.create(Preset::new("D1"));
        let err = plan_import(&bytes, &dest(settings_a(), &dp, &[])).unwrap_err();
        assert_eq!(err, ImportError::StoreFull { effects_over: 2, devices_over: 0 });
        // Name matches do not count against capacity.
        let mut dp2 = PresetStore::new();
        dp2.create(Preset::new("S0"));
        dp2.create(Preset::new("S1"));
        assert!(plan_import(&bytes, &dest(settings_a(), &dp2, &[])).is_ok());
    }

    #[test]
    fn plan_refuses_when_devices_will_not_fit_and_apply_rechecks_live_state() {
        let sp = PresetStore::new();
        let sd: Vec<_> = (0..8).map(|n| PairedDevice { addr: addr(n), name: alloc::format!("S{n}"), mru_seq: u32::from(n), codec_id: 0, codecs: 0, ldac_quality: 1, preset_id: 0, bonded: true }).collect();
        let bytes = image(&sp, &sd);
        let dd = vec![PairedDevice { addr: addr(0xEE), name: "D".to_string(), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 1, preset_id: 0, bonded: true }];
        let dp = PresetStore::new();
        assert_eq!(plan_import(&bytes, &dest(settings_a(), &dp, &dd)).unwrap_err(), ImportError::StoreFull { effects_over: 0, devices_over: 1 });

        // Plan fits against an empty destination, then the live state fills up.
        let plan = plan_import(&bytes, &dest(settings_a(), &dp, &[])).unwrap();
        let mut live = PresetStore::new();
        assert_eq!(apply_import(&plan, &settings_a(), &mut live, &dd).unwrap_err(), ImportError::StoreFull { effects_over: 0, devices_over: 1 });
        assert!(live.is_empty());
    }

    fn assert_rejects(bytes: &[u8], expected: ImportError) {
        let dp = PresetStore::new();
        assert_eq!(plan_import(bytes, &dest(settings_a(), &dp, &[])).unwrap_err(), expected);
    }

    #[test]
    fn plan_rejects_each_semantic_defect_the_decoder_lets_through() {
        let (sp, sd) = source();
        let base = image(&sp, &sd);

        // Duplicate sections (decoder-level).
        let mut secs = split(&base);
        let dup = secs.iter().find(|(t, _)| *t == SECTION_EFFECTS).unwrap().clone();
        secs.push(dup);
        assert_rejects(&reassemble(&base, &secs), ImportError::Decode(BackupError::DuplicateSection(SECTION_EFFECTS)));
        let mut secs = split(&base);
        let dup = secs.iter().find(|(t, _)| *t == SECTION_SETTINGS).unwrap().clone();
        secs.push(dup);
        assert_rejects(&reassemble(&base, &secs), ImportError::Decode(BackupError::DuplicateSection(SECTION_SETTINGS)));

        // Duplicate device address.
        let mut secs = split(&base);
        let dev = section_mut(&mut secs, SECTION_DEVICES);
        let (first, second) = (2, 2 + DEVICE_REC_LEN);
        let rec0: Vec<u8> = dev[first..first + 6].to_vec();
        dev[second..second + 6].copy_from_slice(&rec0);
        assert_rejects(&reassemble(&base, &secs), ImportError::DuplicateDevice { index: 1 });

        // ldac_quality out of range.
        let mut secs = split(&base);
        let dev = section_mut(&mut secs, SECTION_DEVICES);
        dev[2 + 7 + 32 + 4] = 5;
        assert_rejects(&reassemble(&base, &secs), ImportError::LdacQualityRange { index: 0 });

        // Dangling preset_source_id.
        let mut secs = split(&base);
        let dev = section_mut(&mut secs, SECTION_DEVICES);
        let o = 2 + 7 + 32 + 4 + 1;
        dev[o..o + 2].copy_from_slice(&99u16.to_le_bytes());
        assert_rejects(&reassemble(&base, &secs), ImportError::DanglingPreset { index: 0 });

        // Duplicate effect source id / zero source id / duplicate name.
        let mut secs = split(&base);
        let eff = section_mut(&mut secs, SECTION_EFFECTS);
        let id0: Vec<u8> = eff[2..4].to_vec();
        eff[2 + EFFECT_REC_LEN..2 + EFFECT_REC_LEN + 2].copy_from_slice(&id0);
        assert_rejects(&reassemble(&base, &secs), ImportError::DuplicateEffectId { index: 1 });
        let mut secs = split(&base);
        section_mut(&mut secs, SECTION_EFFECTS)[2..4].copy_from_slice(&0u16.to_le_bytes());
        assert_rejects(&reassemble(&base, &secs), ImportError::EffectIdInvalid { index: 0 });
        let mut secs = split(&base);
        let eff = section_mut(&mut secs, SECTION_EFFECTS);
        let blob0: Vec<u8> = eff[4..2 + EFFECT_REC_LEN].to_vec();
        eff[4 + EFFECT_REC_LEN..2 + 2 * EFFECT_REC_LEN].copy_from_slice(&blob0);
        assert_rejects(&reassemble(&base, &secs), ImportError::DuplicateEffectName { index: 1 });

        // Blob version and out-of-range band.
        let mut secs = split(&base);
        section_mut(&mut secs, SECTION_EFFECTS)[4] = 9;
        assert_rejects(&reassemble(&base, &secs), ImportError::EffectBlob { index: 0, error: PresetBlobError::UnsupportedVersion { version: 9 } });
    }

    #[test]
    fn plan_rejects_more_than_eight_effects_and_devices_in_one_image() {
        let (sp, sd) = source();
        let base = image(&sp, &sd);
        // 9 effects (copies of record 0 with distinct ids/names are not needed: count is checked first).
        let mut secs = split(&base);
        let eff = section_mut(&mut secs, SECTION_EFFECTS);
        let rec: Vec<u8> = eff[2..2 + EFFECT_REC_LEN].to_vec();
        eff[0] = 9;
        for _ in 0..7 {
            eff.extend_from_slice(&rec);
        }
        assert_rejects(&reassemble(&base, &secs), ImportError::TooManyEffects);
        let mut secs = split(&base);
        let dev = section_mut(&mut secs, SECTION_DEVICES);
        let rec: Vec<u8> = dev[2..2 + DEVICE_REC_LEN].to_vec();
        dev[0] = 9;
        for _ in 0..7 {
            dev.extend_from_slice(&rec);
        }
        assert_rejects(&reassemble(&base, &secs), ImportError::TooManyDevices);
    }

    #[test]
    fn plan_rejects_corruption_and_never_panics_on_truncation() {
        let (sp, sd) = source();
        let base = image(&sp, &sd);
        let mut bad = base.clone();
        bad[HEADER_LEN + 10] ^= 1;
        assert_rejects(&bad, ImportError::Decode(BackupError::BadCrc));
        let dp = PresetStore::new();
        for n in 0..base.len() {
            assert!(plan_import(&base[..n], &dest(settings_a(), &dp, &[])).is_err());
        }
    }

    #[test]
    fn decisions_distinguish_new_update_bonded_and_update_keyless() {
        let (sp, mut sd) = source();
        sd.push(PairedDevice { addr: addr(3), name: "Third".to_string(), mru_seq: 5, codec_id: 0, codecs: 0, ldac_quality: 2, preset_id: 0, bonded: true });
        let bytes = image(&sp, &sd);
        let dp = PresetStore::new();
        let dd = vec![
            PairedDevice { addr: addr(1), name: "x".to_string(), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 1, preset_id: 0, bonded: true },
            PairedDevice { addr: addr(2), name: "y".to_string(), mru_seq: 2, codec_id: 0, codecs: 0, ldac_quality: 1, preset_id: 0, bonded: false },
        ];
        let plan = plan_import(&bytes, &dest(settings_a(), &dp, &dd)).unwrap();
        // Image order is the encoder's: mru-ascending (addr1=3, addr3=5, addr2=9).
        assert_eq!(plan.device_decision, vec![DeviceDecision::UpdateBonded, DeviceDecision::New, DeviceDecision::UpdateKeyless]);
        assert_eq!((plan.devices_new, plan.devices_update, plan.devices_need_pairing), (1, 2, 2));
    }

    #[test]
    fn updating_a_keyless_device_does_not_become_a_bond() {
        // ImportDevice carries no bonded field: C derives it from the key DB, so
        // an update of a keyless record stays keyless and a bonded one stays bonded.
        let (sp, sd) = source();
        let bytes = image(&sp, &sd);
        let mut dp = PresetStore::new();
        let dd = vec![PairedDevice { addr: addr(2), name: "old".to_string(), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 1, preset_id: 0, bonded: false }];
        let plan = plan_import(&bytes, &dest(settings_a(), &dp, &dd)).unwrap();
        let out = apply_import(&plan, &settings_a(), &mut dp, &dd).unwrap();
        assert!(out.commands.contains(&Command::ImportDevice { addr: addr(2), name: "Buds".to_string(), codec_id: 0, ldac_quality: 4, preset_id: 0 }));
    }
}
