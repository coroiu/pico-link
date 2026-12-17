//! Device state export image (`backup_proto` 1), bead `pico-link-vu67.2`,
//! design `.planning/design/2026-12-06-device-state-export-import.md` sec 4.
//!
//! [`encode_backup`] projects core's own model (settings, effects, remembered
//! devices) into one versioned, crc32-protected binary image. Bonds (link
//! keys) are never part of it. [`decode_backup`] is the structural + strict
//! settings decode shared by this module's tests, the fixtures, and (later,
//! `pico-link-vu67.3`) the import plan. It never writes anything.
//!
//! # Layout, little-endian
//!
//! Header, [`HEADER_LEN`] (24) bytes:
//!
//! | Bytes | Field |
//! |---|---|
//! | 0..4 | magic `"PLBK"` |
//! | 4 | `backup_proto` ([`BACKUP_PROTO`]) |
//! | 5 | flags (0) |
//! | 6..8 | `total_len` (`u16`) |
//! | 8..12 | `crc32` (`u32`, IEEE, over the whole image with these 4 bytes zeroed) |
//! | 12 | `source_board` ([`BoardId`] wire value) |
//! | 13 | `section_count` |
//! | 14..20 | `source_local_addr` (informational: the address bonds were made with) |
//! | 20..22 | reserved (0) |
//! | 22..24 | `fw_build` (`u16`, 0 = unknown) |
//!
//! Then `section_count` sections, each `u8 type, u8 reserved, u16 len,
//! payload`. Unknown types are skipped by length and counted. Sections:
//!
//! - [`SECTION_SETTINGS`] (1): `u8 key, u8 len, value` entries; unknown keys
//!   skipped and counted. Keys: 1 display `{u8 mode, u16 timeout_s}` (a
//!   legacy projection: Aurora -> Black, timeout capped at 300 s, so a reader
//!   that predates the aurora still decodes it strictly), 2 cushion `u8`,
//!   3 abr floor `u8`, 4 now-playing `u8`, 6 screensaver
//!   `{u8 mode, u16 timeout_s, u8 bright, u8 reserved (0), u8 speed, u8 connected}`
//!   (exact; wins over key 1). `mode` is the saver type while disconnected and
//!   `connected` the type while connected, so key 1's `mode` (the disconnected
//!   type, Aurora -> Black) stays the same projection. Images from before the
//!   two types carry 5 or 6 bytes with a `scope` byte where `reserved` is and
//!   no `connected` byte: they are read as `(mode, scope)` and migrated.
//! - [`SECTION_EFFECTS`] (2): `u8 count, u8 rec_len (82)`, records
//!   `{u16 source_id, blob[80]}`.
//! - [`SECTION_DEVICES`] (3): `u8 count, u8 rec_len (47)`, records
//!   `{addr[6], u8 name_len, name[32], u32 mru_seq, u8 ldac_quality,
//!   u16 preset_source_id (0 = Off), u8 flags (bit0 bonded_on_source,
//!   bits1-3 pinned codec id, 0 = Automatic)}`.
//!
//! A record longer than the known length has its tail skipped (and counted);
//! a shorter one is malformed.
//!
//! Encoding order is deterministic: effects id-ascending, devices
//! mru_seq-ascending (ties by address), so the image is byte-stable and the
//! importer can apply oldest-first.

use alloc::string::String;
use alloc::vec::Vec;

use super::codec_pref::CODEC_ID_MAX;
use super::model::{BoardId, PairedDevice, PlatformInfo, MAX_PAIRED_DEVICES};
use crate::audio::{AbrFloor, CushionPolicy};
use crate::dsp::{PresetStore, BLOB_LEN, MAX_PRESETS};
use crate::np_settings::NowPlayingSettings;
use super::hw_button::ButtonMap;
use crate::power::{DisplaySettings, SaverBright, SaverSpeed, ScreenBrightness, ScreensaverMode};

pub(crate) const BACKUP_PROTO: u8 = 1;
pub(crate) const MAGIC: [u8; 4] = *b"PLBK";
pub(crate) const HEADER_LEN: usize = 24;
const OFF_TOTAL_LEN: usize = 6;
const OFF_CRC: usize = 8;

pub(crate) const SECTION_SETTINGS: u8 = 1;
pub(crate) const SECTION_EFFECTS: u8 = 2;
pub(crate) const SECTION_DEVICES: u8 = 3;

pub(crate) const KEY_DISPLAY: u8 = 1;
pub(crate) const KEY_CUSHION: u8 = 2;
pub(crate) const KEY_ABR_FLOOR: u8 = 3;
/// Value: the packed byte, then the view brightness percent, then `1` if the
/// level meter is On (older readers ignore the bytes they do not know).
pub(crate) const KEY_NP_SETTINGS: u8 = 4;
/// Global screen brightness percent. Absent from older images (the
/// destination keeps its own, 100 on a board that never set it).
pub(crate) const KEY_BRIGHTNESS: u8 = 5;
/// Exact screensaver settings, 7 bytes `[mode, secs_lo, secs_hi, bright, reserved, speed, connected]`
/// (5 or 6 bytes with `scope` at `[4]` in older images).
/// Wins over [`KEY_DISPLAY`] (which carries a legacy projection of it) when
/// present; absent from older images.
pub(crate) const KEY_SCREENSAVER: u8 = 6;
/// "Audio warnings": one byte `1`, written only when On, so absent (every
/// older image, and every image with it Off) reads back as Off.
pub(crate) const KEY_AUDIO_WARNINGS: u8 = 7;
/// Hardware button map, three action ids `[single, double, hold]`, ALWAYS
/// written (its default moved in l838.22, so omit-when-default would make an old
/// image restore the new default). Absent (older images) leaves the map unchanged.
pub(crate) const KEY_BUTTON_MAP: u8 = 8;
/// The COMMITTED USB audio class, one byte (`1` UAC1, `2` UAC2; bead
/// `pico-link-53wk.3`). Omitted when the source did not know it, and absent from
/// every older image: a restore of such an image changes nothing. A restore
/// applies it as a TRIAL (design sec 5), never as committed.
pub(crate) const KEY_USB_CLASS: u8 = 9;
/// "Hide USB audio" (bead `pico-link-dag6.6`): one byte `1`, written only when
/// On, so absent (every older image, and every image with it Off) reads back as Off.
pub(crate) const KEY_USB_HIDE: u8 = 10;
/// "Phone control" (bead `pico-link-l838.22.4`): one byte `0` or `1`, ALWAYS
/// written (default On). Absent (every older image) leaves the setting unchanged.
pub(crate) const KEY_PHONE_CONTROL: u8 = 11;
/// The 96 kHz USB toggle (bead `pico-link-f1rf.16.8`): one byte `0` or `1`, ALWAYS
/// written (default Off, so an image from an image without the toggle reads `0`).
/// Absent (every older image) leaves the setting unchanged, except that an old
/// image's key 9 = 3 (v0.19/v0.20 Hi-res) means class 2 + toggle On (see
/// [`decode_backup`]). A restore combines keys 9 and 12 into ONE trial.
pub(crate) const KEY_USB_HIRES: u8 = 12;
/// The longest timeout, in seconds, a pre-aurora reader accepts in key 1.
const LEGACY_MAX_TIMEOUT_S: u16 = 300;

const DEVICE_NAME_CAP: usize = 32;
pub(crate) const EFFECT_REC_LEN: usize = 2 + BLOB_LEN;
pub(crate) const DEVICE_REC_LEN: usize = 6 + 1 + DEVICE_NAME_CAP + 4 + 1 + 2 + 1;
/// Device record flag bit0: a link key for this device existed on the source board.
pub(crate) const DEVICE_FLAG_BONDED: u8 = 1 << 0;
/// Device record flag bits1-3: the pinned codec id (older images carry 0).
const DEVICE_FLAG_CODEC_SHIFT: u8 = 1;
const DEVICE_FLAG_CODEC_MASK: u8 = 0b111;

/// Largest image: header + settings (4 + entries sized 2+3, 2+1, 2+1, 2+2, 2+1, 2+1, 2+7, 2+1, 2+3, 2+1, 2+1, 2+1)
/// + effects + devices. 1119 B with keys 6 to 12 (design sec 4.1 said 1080 from a 46-byte device record; the listed fields sum to 47).
pub(crate) const BACKUP_MAX_LEN: usize =
    HEADER_LEN + (4 + 5 + 3 + 3 + 4 + 3 + 9 + 3 + 5 + 3 + 3 + 3 + 3) + (4 + 2 + MAX_PRESETS * EFFECT_REC_LEN) + (4 + 2 + MAX_PAIRED_DEVICES * DEVICE_REC_LEN);

/// IEEE 802.3 CRC-32 (reflected, poly 0xEDB88320, init/xorout 0xFFFFFFFF).
/// Bitwise: images are about 1 KB and this runs on a user action.
#[must_use]
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Everything [`encode_backup`] reads, borrowed from the live model.
pub(crate) struct BackupSource<'a> {
    pub platform: Option<PlatformInfo>,
    pub display: DisplaySettings,
    pub cushion: CushionPolicy,
    pub abr_floor: AbrFloor,
    pub np: NowPlayingSettings,
    pub brightness: ScreenBrightness,
    pub audio_warnings: bool,
    pub usb_hide: bool,
    pub phone_control: bool,
    pub button_map: ButtonMap,
    /// `0` = unknown: key 9 is left out.
    pub usb_class: u8,
    /// The committed 96 kHz toggle (key 12, always written; `false` when the image
    /// has none or C has not reported).
    pub usb_hires: bool,
    pub presets: &'a PresetStore,
    pub paired: &'a [PairedDevice],
}

fn truncate_utf8(s: &str, cap: usize) -> &str {
    if s.len() <= cap {
        return s;
    }
    let mut end = cap;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[allow(clippy::cast_possible_truncation)] // sizes are bounded by the fixed section layout (< 1100 B).
fn push_section(out: &mut Vec<u8>, ty: u8, payload: &[u8]) {
    out.push(ty);
    out.push(0);
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
}

fn push_setting(buf: &mut Vec<u8>, key: u8, value: &[u8]) {
    buf.push(key);
    #[allow(clippy::cast_possible_truncation)] // values are 1-3 bytes.
    buf.push(value.len() as u8);
    buf.extend_from_slice(value);
}

/// Encodes the export image. Pure and deterministic: same inputs, same bytes.
#[must_use]
#[allow(clippy::cast_possible_truncation)] // counts <= 8, total_len <= BACKUP_MAX_LEN.
pub(crate) fn encode_backup(src: &BackupSource<'_>) -> Vec<u8> {
    let platform = src.platform.unwrap_or(PlatformInfo { board: BoardId::Unknown, local_addr: [0; 6], fw_build: 0 });

    let mut out = Vec::with_capacity(BACKUP_MAX_LEN);
    out.extend_from_slice(&MAGIC);
    out.push(BACKUP_PROTO);
    out.push(0); // flags
    out.extend_from_slice(&[0, 0]); // total_len, patched below
    out.extend_from_slice(&[0; 4]); // crc32, patched below
    out.push(platform.board.to_wire());
    out.push(3); // section_count
    out.extend_from_slice(&platform.local_addr);
    out.extend_from_slice(&[0, 0]); // reserved
    out.extend_from_slice(&platform.fw_build.to_le_bytes());
    debug_assert_eq!(out.len(), HEADER_LEN);

    // SETTINGS
    let mut settings = Vec::new();
    // Key 1: the legacy projection. An older reader decodes it strictly and a
    // value it does not know would fail the whole restore.
    let (mode, timeout_s) = src.display.to_wire();
    let legacy_mode = if src.display.mode == ScreensaverMode::Aurora { ScreensaverMode::Off.to_wire() } else { mode };
    let mut d = [0u8; 3];
    d[0] = legacy_mode;
    d[1..3].copy_from_slice(&timeout_s.min(LEGACY_MAX_TIMEOUT_S).to_le_bytes());
    push_setting(&mut settings, KEY_DISPLAY, &d);
    push_setting(&mut settings, KEY_CUSHION, &[src.cushion.to_wire()]);
    push_setting(&mut settings, KEY_ABR_FLOOR, &[src.abr_floor.to_wire()]);
    // The flag bytes (level meter, then status bar) are only written as far
    // as the last one that is On, so a default image is unchanged and absent
    // reads back as Off. One byte each: firmware that predates a flag still
    // reads the ones it knows.
    let np = [src.np.to_wire(), src.np.bright.percent(), u8::from(src.np.level_meter), u8::from(src.np.status_bar)];
    let np_len = if src.np.status_bar { 4 } else if src.np.level_meter { 3 } else { 2 };
    push_setting(&mut settings, KEY_NP_SETTINGS, &np[..np_len]);
    push_setting(&mut settings, KEY_BRIGHTNESS, &[src.brightness.to_wire()]);
    let [bright, connected, speed] = src.display.extras_to_wire();
    let mut ss = [0u8; 7];
    ss[0] = mode;
    ss[1..3].copy_from_slice(&timeout_s.to_le_bytes());
    ss[3] = bright;
    ss[4] = 0; // the old `scope` slot: 0 = Always, so an older reader sees a valid setting
    ss[5] = speed;
    ss[6] = connected;
    push_setting(&mut settings, KEY_SCREENSAVER, &ss);
    if src.audio_warnings {
        push_setting(&mut settings, KEY_AUDIO_WARNINGS, &[1]);
    }
    if src.usb_hide {
        push_setting(&mut settings, KEY_USB_HIDE, &[1]);
    }
    push_setting(&mut settings, KEY_BUTTON_MAP, &src.button_map.to_wire());
    push_setting(&mut settings, KEY_PHONE_CONTROL, &[u8::from(src.phone_control)]);
    if matches!(src.usb_class, 1..=2) {
        push_setting(&mut settings, KEY_USB_CLASS, &[src.usb_class]);
    }
    push_setting(&mut settings, KEY_USB_HIRES, &[u8::from(src.usb_hires)]);
    push_section(&mut out, SECTION_SETTINGS, &settings);

    // EFFECTS (id-ascending, PresetStore::iter's order)
    let mut effects = Vec::new();
    let count = src.presets.len().min(MAX_PRESETS);
    effects.push(count as u8);
    effects.push(EFFECT_REC_LEN as u8);
    for (id, preset) in src.presets.iter().take(MAX_PRESETS) {
        effects.extend_from_slice(&id.to_le_bytes());
        effects.extend_from_slice(&preset.to_wire());
    }
    push_section(&mut out, SECTION_EFFECTS, &effects);

    // DEVICES (oldest mru first; a dangling preset reference becomes Off)
    // Unstable sort (no 4 KB driftsort scratch on the main stack, fl24.2);
    // the index tiebreak keeps the order identical to the stable sort.
    let mut indexed: Vec<(usize, &PairedDevice)> = src.paired.iter().take(MAX_PAIRED_DEVICES).enumerate().collect();
    indexed.sort_unstable_by(|(ia, a), (ib, b)| a.mru_seq.cmp(&b.mru_seq).then(a.addr.cmp(&b.addr)).then(ia.cmp(ib)));
    let devices_sorted: Vec<&PairedDevice> = indexed.into_iter().map(|(_, d)| d).collect();
    let mut devices = Vec::new();
    devices.push(devices_sorted.len() as u8);
    devices.push(DEVICE_REC_LEN as u8);
    for dev in devices_sorted {
        devices.extend_from_slice(&dev.addr);
        let name = truncate_utf8(&dev.name, DEVICE_NAME_CAP).as_bytes();
        devices.push(name.len() as u8);
        let start = devices.len();
        devices.resize(start + DEVICE_NAME_CAP, 0);
        devices[start..start + name.len()].copy_from_slice(name);
        devices.extend_from_slice(&dev.mru_seq.to_le_bytes());
        devices.push(dev.ldac_quality);
        let preset_ref = if src.presets.get(dev.preset_id).is_some() { dev.preset_id } else { 0 };
        devices.extend_from_slice(&preset_ref.to_le_bytes());
        let codec = if dev.codec_id <= CODEC_ID_MAX { dev.codec_id << DEVICE_FLAG_CODEC_SHIFT } else { 0 };
        devices.push(codec | if dev.bonded { DEVICE_FLAG_BONDED } else { 0 });
    }
    push_section(&mut out, SECTION_DEVICES, &devices);

    let total = out.len() as u16;
    out[OFF_TOTAL_LEN..OFF_TOTAL_LEN + 2].copy_from_slice(&total.to_le_bytes());
    let crc = crc32(&out);
    out[OFF_CRC..OFF_CRC + 4].copy_from_slice(&crc.to_le_bytes());
    out
}

/// Why [`decode_backup`] rejected an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackupError {
    /// Shorter than a header, or `total_len` disagrees with the buffer.
    Length,
    BadMagic,
    /// `backup_proto` this build does not understand (an incompatible header change).
    UnsupportedProto(u8),
    BadCrc,
    /// A section, record list, or settings entry overruns its container or
    /// declares a record shorter than the known layout.
    Malformed,
    /// A known settings key holds a value its type's decoder does not accept.
    InvalidSetting(u8),
    /// A known section type appears twice (effects/devices would append twice,
    /// settings would silently last-win). Pico-link-vu67.6.
    DuplicateSection(u8),
}

/// One decoded effect: the source id (a reference target only) and the raw
/// preset blob. Blob validation is the importer's job (`validate` in PLAN).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackupEffect {
    pub source_id: u16,
    pub blob: [u8; BLOB_LEN],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackupDevice {
    pub addr: [u8; 6],
    pub name: String,
    pub mru_seq: u32,
    pub ldac_quality: u8,
    /// `0` = Automatic, also for an id this build does not know.
    pub codec_id: u8,
    /// `0` = Off, else a `source_id` in [`BackupImage::effects`].
    pub preset_source_id: u16,
    pub bonded_on_source: bool,
}

/// A decoded image. Settings are `Some` only when the image carried the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackupImage {
    pub source_board: BoardId,
    pub source_local_addr: [u8; 6],
    pub fw_build: u16,
    pub display: Option<DisplaySettings>,
    pub cushion: Option<CushionPolicy>,
    pub abr_floor: Option<AbrFloor>,
    pub np: Option<NowPlayingSettings>,
    pub brightness: Option<ScreenBrightness>,
    /// Not an `Option`: an absent key means Off (see [`KEY_AUDIO_WARNINGS`]).
    pub audio_warnings: bool,
    /// Not an `Option`: an absent key means Off (see [`KEY_USB_HIDE`]).
    pub usb_hide: bool,
    /// `Some` only when the image carried key 11; absent means "no change".
    pub phone_control: Option<bool>,
    /// `Some` only when the image carried key 8; absent means "no change".
    pub button_map: Option<ButtonMap>,
    /// `Some(1 | 2)` only when the image carried key 9; absent means "no change".
    /// An old image's key 9 = 3 (Hi-res) decodes as `Some(2)` plus `usb_hires = Some(true)`.
    pub usb_class: Option<u8>,
    /// `Some` only when the image carried key 12 (or an old key 9 = 3); absent means
    /// "no change". Key 12 wins over the old key 9 = 3.
    pub usb_hires: Option<bool>,
    pub effects: Vec<BackupEffect>,
    pub devices: Vec<BackupDevice>,
    /// Unknown sections + unknown settings keys + record tails skipped.
    pub skipped_unknown: u32,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

/// Structural decode: magic, proto, length, crc32, then every known section
/// strictly. Writes nothing and has no side effects.
///
/// # Errors
///
/// See [`BackupError`].
pub(crate) fn decode_backup(bytes: &[u8]) -> Result<BackupImage, BackupError> {
    if bytes.len() < HEADER_LEN {
        return Err(BackupError::Length);
    }
    if bytes[..4] != MAGIC {
        return Err(BackupError::BadMagic);
    }
    if bytes[4] != BACKUP_PROTO {
        return Err(BackupError::UnsupportedProto(bytes[4]));
    }
    if usize::from(u16_at(bytes, OFF_TOTAL_LEN)) != bytes.len() {
        return Err(BackupError::Length);
    }
    let stored_crc = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let mut scratch = bytes.to_vec();
    scratch[OFF_CRC..OFF_CRC + 4].fill(0);
    if crc32(&scratch) != stored_crc {
        return Err(BackupError::BadCrc);
    }

    let mut img = BackupImage {
        source_board: BoardId::from_wire(bytes[12]),
        source_local_addr: [bytes[14], bytes[15], bytes[16], bytes[17], bytes[18], bytes[19]],
        fw_build: u16_at(bytes, 22),
        display: None,
        cushion: None,
        abr_floor: None,
        np: None,
        brightness: None,
        audio_warnings: false,
        usb_hide: false,
        phone_control: None,
        button_map: None,
        usb_class: None,
        usb_hires: None,
        effects: Vec::new(),
        devices: Vec::new(),
        skipped_unknown: 0,
    };

    let section_count = bytes[13];
    let mut seen = [false; 4]; // indexed by known section type 1..=3
    let mut pos = HEADER_LEN;
    for _ in 0..section_count {
        if pos + 4 > bytes.len() {
            return Err(BackupError::Malformed);
        }
        let ty = bytes[pos];
        let len = usize::from(u16_at(bytes, pos + 2));
        let payload = bytes.get(pos + 4..pos + 4 + len).ok_or(BackupError::Malformed)?;
        pos += 4 + len;
        if let Some(flag) = seen.get_mut(usize::from(ty)).filter(|_| (SECTION_SETTINGS..=SECTION_DEVICES).contains(&ty)) {
            if *flag {
                return Err(BackupError::DuplicateSection(ty));
            }
            *flag = true;
        }
        match ty {
            SECTION_SETTINGS => decode_settings(payload, &mut img)?,
            SECTION_EFFECTS => decode_effects(payload, &mut img)?,
            SECTION_DEVICES => decode_devices(payload, &mut img)?,
            _ => img.skipped_unknown += 1,
        }
    }
    if pos != bytes.len() {
        return Err(BackupError::Malformed);
    }
    Ok(img)
}

fn decode_settings(mut p: &[u8], img: &mut BackupImage) -> Result<(), BackupError> {
    // Key 6 (exact) wins over key 1 (legacy projection) whatever their order.
    let mut exact: Option<DisplaySettings> = None;
    // Key 9 = 3 (v0.19/v0.20 Hi-res) is class 2 + toggle On, unless key 12 is present.
    let mut legacy_hires_class = false;
    let mut hires_key: Option<bool> = None;
    while !p.is_empty() {
        if p.len() < 2 {
            return Err(BackupError::Malformed);
        }
        let key = p[0];
        let len = usize::from(p[1]);
        let value = p.get(2..2 + len).ok_or(BackupError::Malformed)?;
        p = &p[2 + len..];
        // Strict: the type's lenient `from_wire` must round-trip the byte, or the
        // value was something it would silently have defaulted.
        match key {
            KEY_DISPLAY => {
                if value.len() < 3 {
                    return Err(BackupError::Malformed);
                }
                let (mode, secs) = (value[0], u16_at(value, 1));
                let ds = DisplaySettings::from_wire(mode, secs);
                if ds.to_wire() != (mode, secs) {
                    return Err(BackupError::InvalidSetting(key));
                }
                img.display = Some(ds);
            }
            KEY_CUSHION => {
                let v = *value.first().ok_or(BackupError::Malformed)?;
                let c = CushionPolicy::from_wire(v);
                if c.to_wire() != v {
                    return Err(BackupError::InvalidSetting(key));
                }
                img.cushion = Some(c);
            }
            KEY_ABR_FLOOR => {
                let v = *value.first().ok_or(BackupError::Malformed)?;
                let f = AbrFloor::from_wire(v);
                if f.to_wire() != v {
                    return Err(BackupError::InvalidSetting(key));
                }
                img.abr_floor = Some(f);
            }
            KEY_NP_SETTINGS => {
                let v = *value.first().ok_or(BackupError::Malformed)?;
                let n = NowPlayingSettings::from_wire(v);
                if n.to_wire() != v {
                    return Err(BackupError::InvalidSetting(key));
                }
                // Beside the packed byte: exact view brightness, level meter,
                // status bar. Each is absent from older images, the flags
                // from Off ones too.
                let beside = |i: usize| value.get(i).copied().unwrap_or(0);
                img.np = Some(n.with_view_percent(beside(1)).with_level_meter(beside(2)).with_status_bar(beside(3)));
            }
            KEY_BRIGHTNESS => {
                let v = *value.first().ok_or(BackupError::Malformed)?;
                let b = ScreenBrightness::from_wire(v);
                if b.to_wire() != v {
                    return Err(BackupError::InvalidSetting(key));
                }
                img.brightness = Some(b);
            }
            KEY_AUDIO_WARNINGS => match value.first() {
                Some(&v @ (0 | 1)) => img.audio_warnings = v == 1,
                Some(_) => return Err(BackupError::InvalidSetting(key)),
                None => return Err(BackupError::Malformed),
            },
            KEY_USB_HIDE => match value.first() {
                Some(&v @ (0 | 1)) => img.usb_hide = v == 1,
                Some(_) => return Err(BackupError::InvalidSetting(key)),
                None => return Err(BackupError::Malformed),
            },
            KEY_PHONE_CONTROL => match value.first() {
                Some(&v @ (0 | 1)) => img.phone_control = Some(v == 1),
                Some(_) => return Err(BackupError::InvalidSetting(key)),
                None => return Err(BackupError::Malformed),
            },
            KEY_BUTTON_MAP => {
                let b = value.get(..3).ok_or(BackupError::Malformed)?;
                img.button_map = Some(ButtonMap::try_from_wire([b[0], b[1], b[2]]).ok_or(BackupError::InvalidSetting(key))?);
            }
            KEY_USB_CLASS => match value.first() {
                Some(&v @ (1..=2)) => img.usb_class = Some(v),
                // 3 = v0.19/v0.20 Hi-res: class 2 + toggle On (resolved after the loop).
                Some(&3) => legacy_hires_class = true,
                // A class from newer firmware: no change, counted as skipped.
                Some(_) => img.skipped_unknown += 1,
                None => return Err(BackupError::Malformed),
            },
            KEY_USB_HIRES => match value.first() {
                Some(&v @ (0 | 1)) => hires_key = Some(v == 1),
                Some(_) => return Err(BackupError::InvalidSetting(key)),
                None => return Err(BackupError::Malformed),
            },
            KEY_SCREENSAVER => {
                if value.len() < 5 {
                    return Err(BackupError::Malformed);
                }
                let (mode, secs) = (value[0], u16_at(value, 1));
                if DisplaySettings::from_wire(mode, secs).to_wire() != (mode, secs) {
                    return Err(BackupError::InvalidSetting(key));
                }
                let ds = if value.len() >= 7 {
                    // Current: per-link-state types. `value[4]` is reserved.
                    let (speed, connected) = (value[5], value[6]);
                    let ds = DisplaySettings::from_wire(mode, secs).with_extras(value[3], connected, speed);
                    if ds.extras_to_wire() != [value[3], connected, speed] {
                        return Err(BackupError::InvalidSetting(key));
                    }
                    ds
                } else {
                    // Before the two types: `value[4]` is the old scope; the speed
                    // byte is absent from images older than it (Normal).
                    let (scope, speed) = (value[4], value.get(5).copied().unwrap_or(0));
                    if scope > 2 || SaverSpeed::from_wire(speed).to_wire() != speed || SaverBright::from_wire(value[3]).to_wire() != value[3] {
                        return Err(BackupError::InvalidSetting(key));
                    }
                    DisplaySettings::from_wire(mode, secs).with_extras(value[3], 0, speed).with_migrated_scope(scope)
                };
                exact = Some(ds);
            }
            _ => img.skipped_unknown += 1,
        }
    }
    if exact.is_some() {
        img.display = exact;
    }
    img.usb_hires = hires_key;
    if legacy_hires_class {
        img.usb_class = Some(2);
        if img.usb_hires.is_none() {
            img.usb_hires = Some(true);
        }
    }
    Ok(())
}

/// Splits `count`/`rec_len`-prefixed records, returning each record's known-length prefix.
fn records<'a>(p: &'a [u8], known: usize, img: &mut BackupImage) -> Result<Vec<&'a [u8]>, BackupError> {
    if p.len() < 2 {
        return Err(BackupError::Malformed);
    }
    let (count, rec_len) = (usize::from(p[0]), usize::from(p[1]));
    if rec_len < known || p.len() != 2 + count * rec_len {
        return Err(BackupError::Malformed);
    }
    if rec_len > known {
        img.skipped_unknown += 1; // a newer record tail, counted once per list
    }
    Ok((0..count).map(|i| &p[2 + i * rec_len..2 + i * rec_len + known]).collect())
}

fn decode_effects(p: &[u8], img: &mut BackupImage) -> Result<(), BackupError> {
    for rec in records(p, EFFECT_REC_LEN, img)? {
        let mut blob = [0u8; BLOB_LEN];
        blob.copy_from_slice(&rec[2..]);
        img.effects.push(BackupEffect { source_id: u16_at(rec, 0), blob });
    }
    Ok(())
}

fn decode_devices(p: &[u8], img: &mut BackupImage) -> Result<(), BackupError> {
    for rec in records(p, DEVICE_REC_LEN, img)? {
        let name_len = usize::from(rec[6]);
        if name_len > DEVICE_NAME_CAP {
            return Err(BackupError::Malformed);
        }
        let name = core::str::from_utf8(&rec[7..7 + name_len]).map_err(|_| BackupError::Malformed)?;
        let o = 7 + DEVICE_NAME_CAP;
        img.devices.push(BackupDevice {
            addr: [rec[0], rec[1], rec[2], rec[3], rec[4], rec[5]],
            name: String::from(name),
            mru_seq: u32::from_le_bytes([rec[o], rec[o + 1], rec[o + 2], rec[o + 3]]),
            ldac_quality: rec[o + 4],
            preset_source_id: u16_at(rec, o + 5),
            bonded_on_source: rec[o + 7] & DEVICE_FLAG_BONDED != 0,
            codec_id: Some((rec[o + 7] >> DEVICE_FLAG_CODEC_SHIFT) & DEVICE_FLAG_CODEC_MASK).filter(|id| *id <= CODEC_ID_MAX).unwrap_or(0),
        });
    }
    Ok(())
}
