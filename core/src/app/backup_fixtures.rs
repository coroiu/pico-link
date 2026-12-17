//! Fixture-emitting tests plus unit tests for the export image
//! ([`super::backup`], bead `pico-link-vu67.2`). Same contract as
//! [`super::library_fixtures`]: plain `cargo test` checks every
//! `fixtures/backup/*` file byte-for-byte; regenerate deliberately with
//!
//! ```text
//! UPDATE_FIXTURES=1 cargo test -p pico-link-core backup_fixtures
//! ```
//!
//! and review the `git diff`. Each `.bin` has a `.json` golden of what a
//! decoder (core's, and later the web's `proto/backup.ts`) must read from it.

#![cfg(test)]

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use super::backup::*;
use super::model::{BoardId, PairedDevice, PlatformInfo, MAX_PAIRED_DEVICES};
use super::{App, Event, StoreStatus};
use crate::audio::{AbrFloor, CushionPolicy};
use crate::dsp::{Preset, PresetStore, MAX_PRESETS};
use crate::np_settings::{IdleViewDelay, NowPlayingSettings, ViewBright, ViewStyle};
use crate::power::{DisplaySettings, SaverBright, SaverSpeed, ScreenBrightness, ScreensaverMode, ScreensaverTimeout};

// --- Fixture I/O --------------------------------------------------------

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("fixtures").join("backup")
}

fn check_or_write(rel_name: &str, actual: &[u8]) {
    let path = fixtures_dir().join(rel_name);
    if env::var_os("UPDATE_FIXTURES").is_some() {
        fs::create_dir_all(path.parent().expect("parent")).expect("create fixtures/backup");
        fs::write(&path, actual).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
        return;
    }
    let expected = fs::read(&path).unwrap_or_else(|e| panic!("missing fixture {} ({e}) -- run `UPDATE_FIXTURES=1 cargo test -p pico-link-core backup_fixtures` and commit the result", path.display()));
    assert_eq!(actual, expected.as_slice(), "fixture {} is stale -- rerun with UPDATE_FIXTURES=1, review the diff, commit it", path.display());
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&std::format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| std::format!("{x:02X}")).collect::<Vec<_>>().join(":")
}

fn opt<T: core::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "null".to_string(), |x| x.to_string())
}

fn image_json(bytes: &[u8], img: &BackupImage) -> String {
    let effects: Vec<String> = img.effects.iter().map(|e| std::format!("{{\"source_id\": {}, \"blob_hex\": \"{}\"}}", e.source_id, e.blob.iter().map(|b| std::format!("{b:02x}")).collect::<String>())).collect();
    let devices: Vec<String> = img
        .devices
        .iter()
        .map(|d| {
            std::format!(
                "{{\"addr\": \"{}\", \"name\": {}, \"mru_seq\": {}, \"ldac_quality\": {}, \"preset_source_id\": {}, \"bonded_on_source\": {}, \"codec_id\": {}}}",
                hex(&d.addr),
                json_string(&d.name),
                d.mru_seq,
                d.ldac_quality,
                d.preset_source_id,
                d.bonded_on_source,
                d.codec_id
            )
        })
        .collect();
    let display = img.display.map(|d| d.to_wire());
    std::format!(
        "{{\n  \"wire_len\": {},\n  \"crc32\": {},\n  \"source_board\": {},\n  \"source_local_addr\": \"{}\",\n  \"fw_build\": {},\n  \"display_mode\": {},\n  \"display_connected_mode\": {},\n  \"display_timeout_s\": {},\n  \"cushion\": {},\n  \"abr_floor\": {},\n  \"np_settings\": {},\n  \"brightness\": {},\n  \"skipped_unknown\": {},\n  \"effects\": [\n    {}\n  ],\n  \"devices\": [\n    {}\n  ]\n}}\n",
        bytes.len(),
        crc32_of_image(bytes),
        img.source_board.to_wire(),
        hex(&img.source_local_addr),
        img.fw_build,
        opt(display.map(|d| d.0)),
        opt(img.display.map(|d| d.connected_mode.to_wire())),
        opt(display.map(|d| d.1)),
        opt(img.cushion.map(CushionPolicy::to_wire)),
        opt(img.abr_floor.map(AbrFloor::to_wire)),
        opt(img.np.map(NowPlayingSettings::to_wire)),
        opt(img.brightness.map(ScreenBrightness::to_wire)),
        img.skipped_unknown,
        effects.join(",\n    "),
        devices.join(",\n    "),
    )
}

fn crc32_of_image(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]])
}

fn emit(name: &str, bytes: &[u8]) {
    let img = decode_backup(bytes).expect("a fixture must decode");
    check_or_write(&std::format!("{name}.bin"), bytes);
    check_or_write(&std::format!("{name}.json"), image_json(bytes, &img).as_bytes());
}

// --- Builders -----------------------------------------------------------

fn addr(b: u8) -> [u8; 6] {
    [0x02, 0x00, 0x00, 0x00, 0x00, b]
}

const PIMORONI: PlatformInfo = PlatformInfo { board: BoardId::PimoroniPicoPlus2W, local_addr: [0x2C, 0xCF, 0x67, 0x11, 0x22, 0x34], fw_build: 4242 };

fn source<'a>(presets: &'a PresetStore, paired: &'a [PairedDevice]) -> BackupSource<'a> {
    BackupSource {
        platform: Some(PIMORONI),
        display: DisplaySettings { timeout: ScreensaverTimeout::Min5, ..DisplaySettings::default() }.with_mode(ScreensaverMode::Dim),
        cushion: CushionPolicy::Stable,
        abr_floor: AbrFloor::Kbps246,
        np: NowPlayingSettings { home_block: false, idle_view: IdleViewDelay::Min1, style: ViewStyle::Split, bright: ViewBright::P70, album_art: false, level_meter: false, status_bar: false },
        brightness: ScreenBrightness::P50,
        audio_warnings: false,
        usb_hide: false,
        phone_control: true,
        button_map: super::hw_button::ButtonMap::default(),
        usb_class: 0,
        usb_hires: false,
        presets,
        paired,
    }
}

/// Re-assembles an image from raw sections (header fields copied from `base`),
/// recomputing `total_len` and the crc -- how the forward-compat fixtures are built.
fn assemble(base: &[u8], sections: &[(u8, Vec<u8>)]) -> Vec<u8> {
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

fn two_effects_two_devices() -> (PresetStore, Vec<PairedDevice>) {
    let mut presets = PresetStore::new();
    let warm = presets.create(Preset::new("Warm"));
    let _ = presets.create(Preset::new("Bright"));
    let paired = alloc::vec![
        PairedDevice { addr: addr(0xFE), name: "Pixel Buds".to_string(), mru_seq: 9, codec_id: 4, codecs: 0, ldac_quality: 4, preset_id: warm, bonded: true },
        PairedDevice { addr: addr(0x01), name: "XM5".to_string(), mru_seq: 3, codec_id: 0, codecs: 0, ldac_quality: 1, preset_id: 0, bonded: true },
    ];
    (presets, paired)
}

// --- Fixtures -----------------------------------------------------------

#[test]
fn emit_backup_empty() {
    let presets = PresetStore::new();
    let mut src = source(&presets, &[]);
    src.platform = None;
    src.display = DisplaySettings::default();
    src.cushion = CushionPolicy::default();
    src.abr_floor = AbrFloor::default();
    src.np = NowPlayingSettings::default();
    src.brightness = ScreenBrightness::default();
    emit("backup-empty", &encode_backup(&src));
}

#[test]
fn emit_backup_golden() {
    let (presets, paired) = two_effects_two_devices();
    emit("backup-golden", &encode_backup(&source(&presets, &paired)));
}

fn aurora_display() -> DisplaySettings {
    DisplaySettings {
        mode: ScreensaverMode::Aurora,
        connected_mode: ScreensaverMode::Dim,
        timeout: ScreensaverTimeout::Min30,
        saver_bright: SaverBright::from_wire(70),
        saver_speed: SaverSpeed::Fast,
    }
}

/// A new image carrying Aurora / 30 min: key 6 is exact, key 1 is the legacy projection.
#[test]
fn emit_backup_aurora() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    src.display = aurora_display();
    let bytes = encode_backup(&src);
    let img = decode_backup(&bytes).unwrap();
    assert_eq!(img.display, Some(aurora_display()));
    emit("backup-aurora", &bytes);
}

/// An image from before key 6 existed (key 1 only): the extras come back as defaults.
#[test]
fn emit_backup_pre_aurora() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let bytes = without_key6(&base);
    assert_eq!(decode_backup(&bytes).unwrap().display, Some(source(&presets, &paired).display));
    emit("backup-pre-aurora", &bytes);
}

/// Re-assembles `base` with settings key 6 removed (what an older firmware wrote).
fn without_key6(base: &[u8]) -> Vec<u8> {
    let mut sections = split(base);
    let settings = &mut sections.iter_mut().find(|(ty, _)| *ty == SECTION_SETTINGS).unwrap().1;
    let at = settings.windows(2).position(|w| w == [KEY_SCREENSAVER, 7]).unwrap();
    settings.drain(at..at + 9);
    assemble(base, &sections)
}

#[test]
fn emit_backup_full_8_and_8() {
    let mut presets = PresetStore::new();
    for i in 0..MAX_PRESETS {
        presets.create(Preset::new(&std::format!("Effect {i}")));
    }
    let paired: Vec<PairedDevice> = (0..MAX_PAIRED_DEVICES)
        .map(|i| PairedDevice { addr: addr(i as u8), name: std::format!("Buds {i}"), mru_seq: 100 - i as u32, codec_id: 0, codecs: 0, ldac_quality: 1 + (i as u8 % 4), preset_id: 1 + i as u16, bonded: true })
        .collect();
    let bytes = encode_backup(&source(&presets, &paired));
    // Nine short of the cap: "Audio warnings" is Off (key 7 absent), the class
    // is unknown (key 9) and "Hide USB audio" is Off (key 10). The button map
    // (key 8) is always written.
    assert_eq!(bytes.len(), BACKUP_MAX_LEN - 9);
    emit("backup-full-8-and-8", &bytes);
}

#[test]
fn emit_backup_keyless_devices() {
    // Unnamed device, a dangling preset reference (-> Off on the wire), and
    // input in non-mru order (encoded oldest-first).
    let (presets, _) = two_effects_two_devices();
    let paired = alloc::vec![
        PairedDevice { addr: addr(0x20), name: String::new(), mru_seq: 7, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 99, bonded: true },
        PairedDevice { addr: addr(0x10), name: "\u{20AC}".repeat(11), mru_seq: 2, codec_id: 0, codecs: 0, ldac_quality: 2, preset_id: 1, bonded: true },
    ];
    emit("backup-keyless-devices", &encode_backup(&source(&presets, &paired)));
}

#[test]
fn emit_backup_unknown_section() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let mut sections = split(&base);
    sections.insert(1, (0x7F, alloc::vec![1, 2, 3, 4, 5]));
    let bytes = assemble(&base, &sections);
    assert_eq!(decode_backup(&bytes).unwrap().skipped_unknown, 1);
    emit("backup-unknown-section", &bytes);
}

#[test]
fn emit_backup_unknown_setting_key() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let mut sections = split(&base);
    sections[0].1.extend_from_slice(&[0x7F, 2, 0xAA, 0xBB]);
    let bytes = assemble(&base, &sections);
    assert_eq!(decode_backup(&bytes).unwrap().skipped_unknown, 1);
    emit("backup-unknown-setting-key", &bytes);
}

#[test]
fn emit_backup_newer_record_tail() {
    // A newer firmware appended 2 bytes to every device record and 1 to every effect record.
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let mut sections = split(&base);
    for (ty, payload) in &mut sections {
        let (known, extra) = match *ty {
            SECTION_EFFECTS => (EFFECT_REC_LEN, 1usize),
            SECTION_DEVICES => (DEVICE_REC_LEN, 2usize),
            _ => continue,
        };
        let count = usize::from(payload[0]);
        let mut grown = alloc::vec![payload[0], u8::try_from(known + extra).unwrap()];
        for i in 0..count {
            grown.extend_from_slice(&payload[2 + i * known..2 + (i + 1) * known]);
            grown.extend(core::iter::repeat(0xEE).take(extra));
        }
        *payload = grown;
    }
    let bytes = assemble(&base, &sections);
    let img = decode_backup(&bytes).unwrap();
    assert_eq!(img.skipped_unknown, 2);
    assert_eq!(img.devices.len(), 2);
    emit("backup-newer-record-tail", &bytes);
}

// --- Unit tests ---------------------------------------------------------

#[test]
fn crc32_matches_the_ieee_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(&[]), 0);
}

#[test]
fn layout_constants_match_the_design() {
    assert_eq!(HEADER_LEN, 24);
    assert_eq!(EFFECT_REC_LEN, 82);
    // Design sec 4.1 originally said 46 (max 1080 B); corrected to 47 (max 1086 B, 1089 B with the brightness setting, 1090 B with the view brightness percent) because the fields it lists sum to 47
    // (6 addr + 1 name_len + 32 name + 4 mru + 1 ldac + 2 preset + 1 flags).
    assert_eq!(DEVICE_REC_LEN, 47);
    assert_eq!(BACKUP_MAX_LEN, 1119);
    assert_eq!(BACKUP_MAX_LEN, 24 + 51 + (4 + 2 + 8 * 82) + (4 + 2 + 8 * 47));
}

#[test]
fn encode_is_deterministic_and_round_trips() {
    let (presets, paired) = two_effects_two_devices();
    let a = encode_backup(&source(&presets, &paired));
    assert_eq!(a, encode_backup(&source(&presets, &paired)));
    let img = decode_backup(&a).unwrap();
    assert_eq!(img.source_board, BoardId::PimoroniPicoPlus2W);
    assert_eq!(img.source_local_addr, PIMORONI.local_addr);
    assert_eq!(img.fw_build, 4242);
    assert_eq!(img.skipped_unknown, 0);
    assert_eq!(img.display, Some(source(&presets, &paired).display));
    assert_eq!(img.cushion, Some(CushionPolicy::Stable));
    assert_eq!(img.abr_floor, Some(AbrFloor::Kbps246));
    assert_eq!(img.np, Some(source(&presets, &paired).np));
    assert_eq!(img.effects.len(), 2);
    assert_eq!(img.effects[0].blob, presets.get(1).unwrap().to_wire());
    // oldest-mru first, preset ref carried
    assert_eq!(img.devices[0].addr, addr(0x01));
    assert_eq!(img.devices[1].addr, addr(0xFE));
    assert_eq!(img.devices[1].preset_source_id, 1);
    assert_eq!(img.devices[1].name, "Pixel Buds");
    assert!(img.devices[0].bonded_on_source && img.devices[1].bonded_on_source, "bonded flag exported from PairedDevice.bonded");
}

/// Images written before `pico-link-9tr9` carry only the packed byte under
/// key 4; the view brightness then comes from its coarse level.
#[test]
fn a_one_byte_np_setting_from_an_older_image_still_restores() {
    let (presets, paired) = two_effects_two_devices();
    let src = source(&presets, &paired);
    let mut sections = split(&encode_backup(&src));
    let settings = &mut sections.iter_mut().find(|(ty, _)| *ty == SECTION_SETTINGS).unwrap().1;
    let at = settings.windows(2).position(|w| w == [KEY_NP_SETTINGS, 2]).unwrap();
    settings[at + 1] = 1;
    settings.remove(at + 3);
    let img = decode_backup(&assemble(&encode_backup(&src), &sections)).unwrap();
    let np = img.np.unwrap();
    assert_eq!(np.bright, ViewBright::P50);
    assert_eq!(np.to_wire(), src.np.to_wire());
}

#[test]
fn the_level_meter_travels_as_a_third_np_byte_only_when_on() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    let off = encode_backup(&src);
    assert!(!decode_backup(&off).unwrap().np.unwrap().level_meter);
    src.np.level_meter = true;
    let on = encode_backup(&src);
    assert_eq!(on.len(), off.len() + 1);
    assert_eq!(decode_backup(&on).unwrap().np, Some(src.np));
}

#[test]
fn the_status_bar_travels_as_a_fourth_np_byte_only_when_on() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    let off = encode_backup(&src);
    assert!(!decode_backup(&off).unwrap().np.unwrap().status_bar);
    for (level_meter, longer) in [(false, 2), (true, 2)] {
        src.np.level_meter = level_meter;
        src.np.status_bar = true;
        let on = encode_backup(&src);
        assert_eq!(on.len(), off.len() + longer, "meter {level_meter}");
        assert_eq!(decode_backup(&on).unwrap().np, Some(src.np), "meter {level_meter}");
    }
}

/// Both flags beside the packed byte, for decoders that read only the byte.
#[test]
fn emit_backup_np_flags() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    src.np.level_meter = true;
    src.np.status_bar = true;
    emit("backup-np-flags", &encode_backup(&src));
}

/// Key 9 (bead `pico-link-53wk.3`): the committed USB class. Older images lack
/// it, and a source that does not know its class leaves it out.
#[test]
fn emit_backup_usb_class() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    let none = encode_backup(&src);
    assert_eq!(decode_backup(&none).unwrap().usb_class, None);
    src.usb_class = 1;
    let bytes = encode_backup(&src);
    assert_eq!(bytes.len(), none.len() + 3);
    let img = decode_backup(&bytes).unwrap();
    assert_eq!(img.usb_class, Some(1));
    assert_eq!(img.skipped_unknown, 0);
    emit("backup-usb-class", &bytes);
    // 3 (the v0.19/v0.20 Hi-res) is not a class any more: never written.
    src.usb_class = 3;
    assert_eq!(encode_backup(&src), none);
    // Anything but 1 and 2 is not a class: written never, rejected on read.
    src.usb_class = 7;
    assert_eq!(encode_backup(&src), none);
}

/// Key 12 (bead `pico-link-f1rf.16.8`): the 96 kHz toggle, always written (0 or 1).
#[test]
fn emit_backup_usb_hires_key_is_always_written() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    let off = encode_backup(&src);
    assert!(off.windows(3).any(|w| w == [super::backup::KEY_USB_HIRES, 1, 0]));
    assert_eq!(decode_backup(&off).unwrap().usb_hires, Some(false));
    src.usb_hires = true;
    let on = encode_backup(&src);
    assert_eq!(on.len(), off.len());
    assert_eq!(decode_backup(&on).unwrap().usb_hires, Some(true));
    emit("backup-usb-hires-on", &on);
    // A value other than 0 or 1 is rejected on read.
    let mut bad = on.clone();
    let at = bad.windows(3).position(|w| w == [super::backup::KEY_USB_HIRES, 1, 1]).unwrap();
    bad[at + 2] = 2;
    bad[8..12].fill(0);
    let crc = crc32(&bad);
    bad[8..12].copy_from_slice(&crc.to_le_bytes());
    assert!(matches!(decode_backup(&bad), Err(BackupError::InvalidSetting(12))));
}

#[test]
fn dangling_preset_reference_encodes_as_off() {
    let presets = PresetStore::new();
    let paired = alloc::vec![PairedDevice { addr: addr(1), name: "X".to_string(), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 42, bonded: true }];
    let img = decode_backup(&encode_backup(&source(&presets, &paired))).unwrap();
    assert_eq!(img.devices[0].preset_source_id, 0);
}

#[test]
fn multibyte_name_truncates_on_a_char_boundary() {
    let presets = PresetStore::new();
    let paired = alloc::vec![PairedDevice { addr: addr(1), name: "\u{20AC}".repeat(11), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true }];
    let img = decode_backup(&encode_backup(&source(&presets, &paired))).unwrap();
    assert_eq!(img.devices[0].name, "\u{20AC}".repeat(10));
}

#[test]
fn decode_rejects_corruption() {
    let (presets, paired) = two_effects_two_devices();
    let good = encode_backup(&source(&presets, &paired));

    assert_eq!(decode_backup(&good[..10]), Err(BackupError::Length));
    assert_eq!(decode_backup(&good[..good.len() - 1]), Err(BackupError::Length));

    let mut bad = good.clone();
    bad[0] = b'X';
    assert_eq!(decode_backup(&bad), Err(BackupError::BadMagic));

    let mut bad = good.clone();
    bad[4] = 2;
    assert_eq!(decode_backup(&bad), Err(BackupError::UnsupportedProto(2)));

    // Every single-byte flip outside the crc field itself is caught.
    for i in (0..good.len()).filter(|i| !(8..12).contains(i) && *i >= 5) {
        let mut bad = good.clone();
        bad[i] ^= 0x01;
        assert!(decode_backup(&bad).is_err(), "flip at {i} accepted");
    }
}

#[test]
fn decode_rejects_invalid_setting_values_instead_of_defaulting() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    for (key, off_in_value, bad) in [(KEY_CUSHION, 0usize, 9u8), (KEY_ABR_FLOOR, 0, 0), (KEY_DISPLAY, 0, 7)] {
        let mut sections = split(&base);
        let s = &mut sections[0].1;
        let mut i = 0;
        while s[i] != key {
            i += 2 + usize::from(s[i + 1]);
        }
        s[i + 2 + off_in_value] = bad;
        let bytes = assemble(&base, &sections);
        assert_eq!(decode_backup(&bytes), Err(BackupError::InvalidSetting(key)));
    }
}

#[test]
fn decode_rejects_a_short_record_length() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let mut sections = split(&base);
    sections[2].1[1] -= 1;
    assert_eq!(decode_backup(&assemble(&base, &sections)), Err(BackupError::Malformed));
}

#[test]
fn an_older_image_missing_settings_keys_leaves_them_none() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let mut sections = split(&base);
    sections[0].1.truncate(5); // display entry only
    let img = decode_backup(&assemble(&base, &sections)).unwrap();
    assert!(img.display.is_some());
    assert!(img.cushion.is_none() && img.abr_floor.is_none() && img.np.is_none());
}

// --- App-level: readiness gate + PlatformInfo ---------------------------

#[test]
fn export_is_refused_until_both_stores_have_loaded() {
    let mut app = App::new(240, 240);
    assert!(app.export_backup().is_none());
    app.handle_event(Event::StoreLoaded { status: StoreStatus::FirstBoot });
    assert!(app.export_backup().is_none(), "preset store not loaded yet");
    app.handle_event(Event::PresetStoreLoaded { count: 0, status: StoreStatus::FirstBoot, next_id: 1 });
    let bytes = app.export_backup().expect("ready");
    let img = decode_backup(&bytes).unwrap();
    assert_eq!(img.source_board, BoardId::Unknown);
}

#[test]
fn export_stamps_the_platform_info_event_and_live_model() {
    let mut app = App::new(240, 240);
    app.handle_event(Event::PlatformInfo(PlatformInfo { board: BoardId::PicoLinkHw, local_addr: [0x48, 0xAF, 0xF3, 0x6B, 0xDA, 0x0A], fw_build: 7 }));
    app.handle_event(Event::StoreLoaded { status: StoreStatus::Loaded });
    app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr: addr(5), name: "Cans".to_string(), mru_seq: 4, codec_id: 0, codecs: 0, ldac_quality: 3, preset_id: 0, bonded: true }));
    app.handle_event(Event::PresetStoreLoaded { count: 0, status: StoreStatus::FirstBoot, next_id: 1 });
    app.handle_event(Event::AbrFloorLoaded { floor: 3 });
    let img = decode_backup(&app.export_backup().unwrap()).unwrap();
    assert_eq!(img.source_board, BoardId::PicoLinkHw);
    assert_eq!(img.source_local_addr, [0x48, 0xAF, 0xF3, 0x6B, 0xDA, 0x0A]);
    assert_eq!(img.fw_build, 7);
    assert_eq!(img.abr_floor, Some(AbrFloor::Kbps198));
    assert_eq!(img.devices.len(), 1);
    assert_eq!(img.devices[0].name, "Cans");
}

#[test]
fn board_id_wire_round_trips_and_unknown_maps_to_unknown() {
    for b in [BoardId::Unknown, BoardId::PimoroniPicoPlus2W, BoardId::PicoLinkHw] {
        assert_eq!(BoardId::from_wire(b.to_wire()), b);
    }
    assert_eq!(BoardId::from_wire(200), BoardId::Unknown);
}

// --- Deterministic fuzz: decode must never panic ------------------------

struct XorShift(u64);
impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Rewrites `total_len` and the crc so a mutated body reaches the section parsers.
fn fix_up(bytes: &mut [u8]) {
    let total = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    bytes[6..8].copy_from_slice(&total.to_le_bytes());
    bytes[8..12].fill(0);
    let crc = crc32(bytes);
    bytes[8..12].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn decode_never_panics_on_mutated_or_random_images() {
    let (presets, paired) = two_effects_two_devices();
    let seeds = [encode_backup(&source(&presets, &paired)), std::fs::read(fixtures_dir().join("backup-full-8-and-8.bin")).unwrap(), std::fs::read(fixtures_dir().join("backup-newer-record-tail.bin")).unwrap()];
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    let (mut ok, mut err) = (0u32, 0u32);
    for i in 0..20_000 {
        let mut b = if i % 4 == 3 {
            // Random buffer with valid magic/proto, then a valid crc.
            let len = HEADER_LEN + rng.below(200);
            let mut v: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            v[..4].copy_from_slice(b"PLBK");
            v[4] = BACKUP_PROTO;
            v
        } else {
            let mut v = seeds[rng.below(seeds.len())].clone();
            for _ in 0..=rng.below(4) {
                match rng.below(4) {
                    0 => {
                        let n = v.len();
                        v[rng.below(n)] = rng.next() as u8;
                    }
                    1 => {
                        let n = v.len();
                        v[rng.below(n)] ^= 1 << rng.below(8);
                    }
                    2 if v.len() > HEADER_LEN + 1 => {
                        let keep = HEADER_LEN + rng.below(v.len() - HEADER_LEN);
                        v.truncate(keep);
                    }
                    _ => v.push(rng.next() as u8),
                }
            }
            v
        };
        if b.len() >= HEADER_LEN {
            fix_up(&mut b);
        }
        match decode_backup(&b) {
            Ok(_) => ok += 1,
            Err(_) => err += 1,
        }
    }
    // The harness must reach both outcomes, or it is not exercising the parsers.
    assert!(ok > 100, "only {ok} decodes succeeded");
    assert!(err > 100, "only {err} decodes failed");
}

/// An image from before the brightness setting has no key 5: it decodes, and
/// reads as "not carried" rather than any value.
#[test]
fn an_image_without_the_brightness_key_decodes_as_absent() {
    let (presets, paired) = two_effects_two_devices();
    let new = encode_backup(&source(&presets, &paired));
    let mut sections = split(&new);
    let settings = &mut sections[0].1;
    let at = settings.windows(3).position(|w| w == [5, 1, 50]).unwrap();
    settings.drain(at..at + 3);
    let img = decode_backup(&assemble(&new, &sections)).unwrap();
    assert_eq!(img.brightness, None);
    assert_eq!(img.skipped_unknown, 0);
}

// --- Aurora / screensaver compatibility ----------------------------------

/// A frozen copy of the pre-aurora key-1 decoder: strict, so a value it does not
/// know fails the whole restore. A new image must still pass through it.
fn old_reader_accepts_key1(mode: u8, secs: u16) -> bool {
    matches!(mode, 1 | 2) && matches!(secs, 0 | 30 | 60 | 120 | 300)
}

fn key1_of(bytes: &[u8]) -> (u8, u16) {
    let sections = split(bytes);
    let settings = &sections.iter().find(|(ty, _)| *ty == SECTION_SETTINGS).unwrap().1;
    assert_eq!(&settings[..2], [KEY_DISPLAY, 3], "key 1 is written first");
    (settings[2], u16::from_le_bytes([settings[3], settings[4]]))
}

#[test]
fn key_1_is_a_projection_an_old_strict_reader_accepts_for_every_setting() {
    let (presets, paired) = two_effects_two_devices();
    for mode in [ScreensaverMode::Off, ScreensaverMode::Dim, ScreensaverMode::Aurora] {
        for timeout in ScreensaverTimeout::ALL {
            let mut src = source(&presets, &paired);
            src.display = DisplaySettings { mode, connected_mode: ScreensaverMode::Aurora, timeout, saver_bright: SaverBright::from_wire(30), saver_speed: SaverSpeed::Faster };
            let bytes = encode_backup(&src);
            let (m, s) = key1_of(&bytes);
            assert!(old_reader_accepts_key1(m, s), "{mode:?}/{timeout:?} -> key 1 ({m}, {s})");
            if mode == ScreensaverMode::Aurora {
                assert_eq!(m, 1, "Aurora projects to Black");
            }
            assert_eq!(s, timeout.as_secs().min(300) as u16);
            // The new reader gets the exact value back.
            assert_eq!(decode_backup(&bytes).unwrap().display, Some(src.display));
        }
    }
}

#[test]
fn key_6_wins_over_key_1_in_either_order() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    src.display = aurora_display();
    let base = encode_backup(&src);
    let mut sections = split(&base);
    let settings = &mut sections.iter_mut().find(|(ty, _)| *ty == SECTION_SETTINGS).unwrap().1;
    let at = settings.windows(2).position(|w| w == [KEY_SCREENSAVER, 7]).unwrap();
    let key6: Vec<u8> = settings.drain(at..at + 9).collect();
    let mut reordered = key6.clone();
    reordered.extend_from_slice(settings);
    *settings = reordered; // key 6 first, key 1 after
    let img = decode_backup(&assemble(&base, &sections)).unwrap();
    assert_eq!(img.display, Some(aurora_display()));
}

#[test]
fn an_image_without_key_6_takes_key_1_with_default_extras() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    src.display = aurora_display();
    let img = decode_backup(&without_key6(&encode_backup(&src))).unwrap();
    // Key 1 carries the projection: Black, capped at 5 min, extras default.
    assert_eq!(img.display, Some(DisplaySettings { mode: ScreensaverMode::Off, timeout: ScreensaverTimeout::Min5, ..DisplaySettings::default() }));
}

#[test]
fn key_6_is_decoded_strictly_and_a_short_one_is_malformed() {
    let (presets, paired) = two_effects_two_devices();
    let mut src = source(&presets, &paired);
    src.display = aurora_display();
    let base = encode_backup(&src);
    let patch = |f: &dyn Fn(&mut Vec<u8>, usize)| {
        let mut sections = split(&base);
        let settings = &mut sections.iter_mut().find(|(ty, _)| *ty == SECTION_SETTINGS).unwrap().1;
        let at = settings.windows(2).position(|w| w == [KEY_SCREENSAVER, 7]).unwrap();
        f(settings, at);
        decode_backup(&assemble(&base, &sections))
    };
    // Layout: at+2 mode, +3..5 secs, +5 bright, +6 reserved, +7 speed, +8 connected.
    assert_eq!(patch(&|s, at| s[at + 2] = 9).unwrap_err(), BackupError::InvalidSetting(KEY_SCREENSAVER));
    assert_eq!(patch(&|s, at| s[at + 5] = 77).unwrap_err(), BackupError::InvalidSetting(KEY_SCREENSAVER));
    assert_eq!(patch(&|s, at| s[at + 7] = 77).unwrap_err(), BackupError::InvalidSetting(KEY_SCREENSAVER));
    assert_eq!(patch(&|s, at| s[at + 8] = 1).unwrap().display.unwrap().connected_mode, ScreensaverMode::Off);
    assert_eq!(patch(&|s, at| s[at + 8] = 9).unwrap_err(), BackupError::InvalidSetting(KEY_SCREENSAVER));
    assert_eq!(patch(&|s, at| s[at + 8] = 0).unwrap_err(), BackupError::InvalidSetting(KEY_SCREENSAVER), "0 is not a type wire");
    assert_eq!(patch(&|s, at| { s[at + 1] = 4; s.drain(at + 6..at + 9); }).unwrap_err(), BackupError::Malformed);
    assert_eq!(patch(&|s, at| s[at + 7] = 3).unwrap().display.unwrap().saver_speed, SaverSpeed::Faster);
}

/// Old-format key 6 (a `scope` byte, no connected byte), the shapes sube.9 (5 bytes) and
/// sube.15 (6 bytes) wrote: re-assembles `base` with exactly that entry.
fn with_old_key6(base: &[u8], key6: &[u8]) -> Vec<u8> {
    let mut sections = split(base);
    let settings = &mut sections.iter_mut().find(|(ty, _)| *ty == SECTION_SETTINGS).unwrap().1;
    let at = settings.windows(2).position(|w| w == [KEY_SCREENSAVER, 7]).unwrap();
    settings.drain(at..at + 9);
    settings.push(KEY_SCREENSAVER);
    settings.push(u8::try_from(key6.len()).unwrap());
    settings.extend_from_slice(key6);
    assemble(base, &sections)
}

/// `[mode, secs, bright, scope]` as the old firmware wrote them: Aurora, 30 min, 70%.
fn old_key6(scope: u8, speed: Option<u8>) -> Vec<u8> {
    let mut v = alloc::vec![3, 0x08, 0x07, 70, scope];
    v.extend(speed);
    v
}

#[test]
fn old_scope_images_migrate_to_one_type_per_link_state() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let restore = |key6: &[u8]| decode_backup(&with_old_key6(&base, key6)).unwrap().display.unwrap();
    let types = |d: DisplaySettings| (d.mode, d.connected_mode);
    use ScreensaverMode::{Aurora, Dim};
    // Always -> Aurora on both; Disconnected-only -> Connected falls back to Dim; Connected-only -> Disconnected is Dim.
    assert_eq!(types(restore(&old_key6(0, Some(0)))), (Aurora, Aurora));
    assert_eq!(types(restore(&old_key6(1, Some(2)))), (Aurora, Dim));
    assert_eq!(types(restore(&old_key6(2, Some(2)))), (Dim, Aurora));
    // The 5-byte form (before Speed): Normal.
    let d = restore(&old_key6(2, None));
    assert_eq!((types(d), d.saver_speed, d.saver_bright), ((Dim, Aurora), SaverSpeed::Normal, SaverBright::from_wire(70)));
    assert_eq!(restore(&old_key6(1, Some(2))).saver_speed, SaverSpeed::Fast);
    // A scope never applied to Black or Dim.
    for mode in [1u8, 2] {
        let mut k = old_key6(2, Some(0));
        k[0] = mode;
        let d = restore(&k);
        assert_eq!((d.mode.to_wire(), d.connected_mode.to_wire()), (mode, mode));
    }
    // Strict like the new form: an unknown scope or speed is rejected.
    assert_eq!(decode_backup(&with_old_key6(&base, &old_key6(3, Some(0)))).unwrap_err(), BackupError::InvalidSetting(KEY_SCREENSAVER));
    assert_eq!(decode_backup(&with_old_key6(&base, &old_key6(0, Some(9)))).unwrap_err(), BackupError::InvalidSetting(KEY_SCREENSAVER));
}

/// Aurora/Connected-scope, 6-byte key 6 (sube.15 shape) -- the web side's migration fixture.
#[test]
fn emit_backup_scope_connected_v6() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let bytes = with_old_key6(&base, &old_key6(2, Some(2)));
    assert_eq!(decode_backup(&bytes).unwrap().display.unwrap().connected_mode, ScreensaverMode::Aurora);
    emit("backup-scope-connected-v6", &bytes);
}

/// Aurora/Disconnected-scope, 5-byte key 6 (sube.9 shape, before Speed).
#[test]
fn emit_backup_scope_disconnected_v5() {
    let (presets, paired) = two_effects_two_devices();
    let base = encode_backup(&source(&presets, &paired));
    let bytes = with_old_key6(&base, &old_key6(1, None));
    assert_eq!(decode_backup(&bytes).unwrap().display.unwrap().connected_mode, ScreensaverMode::Dim);
    emit("backup-scope-disconnected-v5", &bytes);
}

/// fl24.2: the device sort is unstable now. Any input order must encode to the
/// same bytes as the sorted one, and (mru, addr) ties keep input order.
#[test]
fn device_order_is_total_and_input_independent() {
    let presets = PresetStore::new();
    let dev = |a: u8, mru: u32, name: &str| PairedDevice { addr: addr(a), name: name.to_string(), mru_seq: mru, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true };
    let sorted: Vec<PairedDevice> = (0..8u8).map(|i| dev(i, u32::from(i / 2), "d")).collect();
    let want = encode_backup(&source(&presets, &sorted));
    for rot in 0..8 {
        let mut shuffled = sorted.clone();
        shuffled.rotate_left(rot);
        shuffled.swap(0, 7);
        assert_eq!(encode_backup(&source(&presets, &shuffled)), want, "rot {rot}");
    }
    // Tie: same (mru, addr), distinct names -> input order, as the stable sort gave.
    let tie = [dev(5, 1, "first"), dev(5, 1, "second"), dev(2, 1, "lead")];
    let img = decode_backup(&encode_backup(&source(&presets, &tie))).unwrap();
    let names: Vec<&str> = img.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["lead", "first", "second"]);
}
