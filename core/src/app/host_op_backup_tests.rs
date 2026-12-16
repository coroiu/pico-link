//! Host-side harness for ops 14..20 (bead `pico-link-vu67.4`): a full
//! export -> chunked download -> chunked upload -> plan -> apply round trip
//! through the real op handlers, with a fake C that echoes every command.

#![cfg(test)]

use alloc::string::ToString;
use alloc::vec::Vec;

use super::backup::crc32;
use super::events::Command;
use super::host_op::{HostOpCode, OpError, OP_PROTO};
use super::model::PairedDevice;
use super::test_support::ready_presets;
use super::{App, Event, StoreStatus};
use crate::audio::{AbrFloor, CushionPolicy};
use crate::dsp::preset::Preset;

const PAGE: usize = 512;
const CHUNK: usize = 300;

fn addr(b: u8) -> [u8; 6] {
    [b, 2, 3, 4, 5, 6]
}

fn booted() -> App {
    let mut app = App::new(240, 240);
    app.handle_event(Event::StoreLoaded { status: StoreStatus::FirstBoot });
    ready_presets(&mut app);
    // The fixtures' bytes (web tests compare them) were captured with these.
    app.set_now_playing_settings(crate::np_settings::NowPlayingSettings {
        style: crate::np_settings::ViewStyle::Cover,
        level_meter: false,
        status_bar: false,
        ..Default::default()
    });
    app
}

fn dev(b: u8, name: &str, mru: u32, q: u8, preset: u16, bonded: bool) -> Event {
    Event::PairedDeviceUpserted(PairedDevice { addr: addr(b), name: name.to_string(), mru_seq: mru, codec_id: 0, codecs: 0, ldac_quality: q, preset_id: preset, bonded })
}

fn effect(app: &mut App, id: u16, name: &str, gain_preamp: bool) {
    let mut p = Preset::new(name);
    if gain_preamp {
        p.preamp = crate::dsp::preset::Preamp::Explicit(-300);
        p.eq_locked = true;
    }
    app.handle_event(Event::PresetLoaded { id, blob: p.to_wire().to_vec() });
}

/// The source board: effects Warm(1, edited), Bright(2); devices Cans
/// (bonded, Warm, q4) and Buds (bonded, Off, q2); non-default settings.
fn source_app() -> App {
    let mut app = booted();
    effect(&mut app, 1, "Warm", true);
    effect(&mut app, 2, "Bright", false);
    app.handle_event(dev(1, "Cans", 5, 4, 1, true));
    app.handle_event(dev(2, "Buds", 9, 2, 0, true));
    app.request_cushion_policy(CushionPolicy::Stable);
    app.request_abr_floor(AbrFloor::Kbps246);
    app
}

fn req(op: HostOpCode, seq: u8, body: &[u8]) -> Vec<u8> {
    let mut r = alloc::vec![OP_PROTO, op.wire(), seq, 0];
    r.extend_from_slice(body);
    r
}

struct Status {
    state: u8,
    error: u8,
    effect_id: u16,
    line: u16,
    payload: Vec<u8>,
}

fn run(app: &mut App, op: HostOpCode, body: &[u8]) -> Status {
    app.host_op(&req(op, 7, body));
    let mut buf = [0u8; 256];
    let n = app.host_op_status(&mut buf);
    assert!(n >= 21);
    assert_eq!(buf[1], 7, "seq echoed");
    assert_eq!(buf[2], op.wire(), "op echoed");
    let plen = usize::from(buf[20]);
    assert_eq!(n, 21 + plen);
    Status { state: buf[3], error: buf[4], effect_id: u16::from_le_bytes([buf[6], buf[7]]), line: u16::from_le_bytes([buf[12], buf[13]]), payload: buf[21..n].to_vec() }
}

fn ok(app: &mut App, op: HostOpCode, body: &[u8]) -> Status {
    let s = run(app, op, body);
    assert_eq!(s.state, 1, "op {op:?} rejected with error {}", s.error);
    s
}

fn rejected(app: &mut App, op: HostOpCode, body: &[u8], error: OpError) -> Status {
    let s = run(app, op, body);
    assert_eq!((s.state, s.error), (2, error as u8), "op {op:?}");
    s
}

/// Export through the real op, then page the published image out the way
/// C's GET_BACKUP will (512 B pages by offset), verifying len and crc.
fn download(app: &mut App) -> Vec<u8> {
    let s = ok(app, HostOpCode::BackupPrepare, &[]);
    assert_eq!(s.payload.len(), 8);
    let len = usize::from(u16::from_le_bytes([s.payload[0], s.payload[1]]));
    let crc = u32::from_le_bytes([s.payload[2], s.payload[3], s.payload[4], s.payload[5]]);
    assert_eq!(u16::from_le_bytes([s.payload[6], s.payload[7]]), app.backup_seq());
    let image = app.backup_image();
    assert_eq!(image.len(), len);
    let mut out = Vec::new();
    while out.len() < len {
        let end = (out.len() + PAGE).min(len);
        out.extend_from_slice(&image[out.len()..end]);
    }
    assert_eq!(crc32(&out), crc);
    out
}

fn begin(app: &mut App, image: &[u8]) {
    let mut body = (image.len() as u16).to_le_bytes().to_vec();
    body.extend_from_slice(&crc32(image).to_le_bytes());
    ok(app, HostOpCode::RestoreBegin, &body);
}

fn chunk(app: &mut App, offset: usize, data: &[u8]) -> Status {
    let mut body = (offset as u16).to_le_bytes().to_vec();
    body.extend_from_slice(data);
    run(app, HostOpCode::RestoreChunk, &body)
}

fn upload(app: &mut App, image: &[u8]) {
    begin(app, image);
    for (i, c) in image.chunks(CHUNK).enumerate() {
        let s = chunk(app, i * CHUNK, c);
        assert_eq!(s.state, 1, "chunk {i} error {}", s.error);
    }
}

/// Fake C: echoes every queued command and drains the settings latches.
fn fake_c(app: &mut App, mru: &mut u32) -> usize {
    let mut n = 0;
    while let Some(cmd) = app.poll_command() {
        n += 1;
        match cmd {
            Command::SavePreset { preset_id, blob } => app.handle_event(Event::PresetLoaded { id: preset_id, blob }),
            Command::ImportDevice { addr, name, codec_id, ldac_quality, preset_id } => {
                let existing = app.model.borrow().paired.iter().find(|d| d.addr == addr).map(|d| (d.mru_seq, d.bonded));
                let (m, bonded) = existing.unwrap_or_else(|| {
                    *mru += 1;
                    (*mru, false)
                });
                app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name, mru_seq: m, codec_id, codecs: 0, ldac_quality, preset_id, bonded }));
            }
            _ => {}
        }
    }
    let _ = app.take_display_settings_to_apply();
    let _ = app.take_display_settings_to_save();
    let _ = app.take_cushion_policy_to_save();
    let _ = app.take_abr_floor_to_save();
    let _ = app.take_now_playing_settings_to_save();
    n
}

fn plan(app: &mut App) -> Status {
    ok(app, HostOpCode::RestorePlan, &[])
}

fn token(s: &Status) -> [u8; 2] {
    let n = s.payload.len();
    [s.payload[n - 2], s.payload[n - 1]]
}

fn status(app: &mut App) -> [u8; 6] {
    let s = ok(app, HostOpCode::RestoreStatus, &[]);
    s.payload.try_into().unwrap()
}

fn snapshot(app: &App) -> (Vec<(u16, Vec<u8>)>, Vec<(PairedDevice, Option<Vec<u8>>)>, CushionPolicy, AbrFloor) {
    let presets = app.presets.borrow();
    let effects: Vec<(u16, Vec<u8>)> = presets.iter().map(|(id, p)| (id, p.to_wire().to_vec())).collect();
    let devs = app
        .model
        .borrow()
        .paired
        .iter()
        .map(|d| (d.clone(), presets.get(d.preset_id).map(|p| p.to_wire().to_vec())))
        .collect();
    (effects, devs, app.cushion_policy(), app.abr_floor())
}

#[test]
fn full_round_trip_export_download_upload_plan_apply() {
    let mut a = source_app();
    let image = download(&mut a);
    assert!(image.len() > CHUNK, "image must span several chunks");

    // Destination: Warm exists with a different blob (overwrite, id kept),
    // plus a destination-only effect and device; Cans is already known but
    // keyless here with a different name.
    let mut b = booted();
    effect(&mut b, 10, "Warm", false);
    effect(&mut b, 11, "Mine", false);
    b.handle_event(dev(1, "old", 3, 1, 11, false));
    b.handle_event(dev(7, "Only here", 1, 3, 11, true));
    let mut mru = 100;

    upload(&mut b, &image);
    assert_eq!(status(&mut b)[0], 1, "receiving");
    let p = plan(&mut b);
    // settings 2 (cushion, abr; display default==default, np default), effects
    // create 1 (Bright) overwrite 1 (Warm), devices new 1 (Buds) update 1.
    assert_eq!(&p.payload[..9], &[2, 1, 1, 1, 1, 2, 0, 0, 2]);
    assert_eq!(&p.payload[9..11], &[3, 1], "Cans update-keyless, Buds new");
    assert_eq!(p.payload.len(), 9 + 2 + 2);
    assert_eq!(status(&mut b)[0], 2, "planned");
    // Plan wrote nothing.
    assert_eq!(b.poll_command(), None);
    assert_eq!(b.cushion_policy(), CushionPolicy::default());

    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    // Applying: store-mutating ops are refused until echoes land.
    rejected(&mut b, HostOpCode::DeleteEffect, &[1, 0, 0, 0], OpError::DeviceBusy);
    let st = status(&mut b);
    assert_eq!(st[0], 3, "applying");
    assert_eq!(st[2], 2 + 2 + 2, "settings 2 + effects 2 + devices 2");
    assert_eq!(fake_c(&mut b, &mut mru), 4);
    assert_eq!(status(&mut b), [4, 6, 6, 0, 0, 0], "complete, none failed");

    // Model equality on every exported field (ids differ: compare by name).
    let (ea, da, ca, fa) = snapshot(&a);
    let (eb, db, cb, fb) = snapshot(&b);
    assert_eq!((ca, fa), (cb, fb));
    for (_, blob) in &ea {
        assert!(eb.iter().any(|(_, o)| o == blob), "effect blob restored verbatim (incl. eq_locked)");
    }
    assert_eq!(eb.len(), 3, "Warm, Bright, Mine");
    for (d, fx) in &da {
        let (o, ofx) = db.iter().find(|(o, _)| o.addr == d.addr).expect("device present");
        assert_eq!((&o.name, o.ldac_quality), (&d.name, d.ldac_quality));
        assert_eq!(ofx, fx, "effect reference remapped to the equal effect");
    }
    // Buds arrived keyless; Cans stays keyless (no bond made); destination-only intact.
    assert!(!db.iter().find(|(o, _)| o.addr == addr(2)).unwrap().0.bonded);
    let only = db.iter().find(|(o, _)| o.addr == addr(7)).unwrap();
    assert_eq!((only.0.name.as_str(), only.0.ldac_quality, only.0.bonded), ("Only here", 3, true));

    // Idempotent: the same file again produces no writes and completes at once.
    upload(&mut b, &image);
    let p2 = plan(&mut b);
    assert_eq!(&p2.payload[..9], &[0, 0, 0, 0, 0, 2, 0, 0, 2], "nothing to create or change (keyless still needs pairing)");
    ok(&mut b, HostOpCode::RestoreApply, &token(&p2));
    assert_eq!(b.poll_command(), None, "second apply queued nothing");
    assert_eq!(status(&mut b), [4, 0, 0, 0, 0, 0]);
    assert_eq!(snapshot(&b).0, eb);
}

#[test]
fn ops_without_a_session_or_with_a_stale_token_are_refused() {
    let mut a = source_app();
    let image = download(&mut a);
    let mut b = booted();
    rejected(&mut b, HostOpCode::RestoreChunk, &[0, 0, 1], OpError::NoSession);
    rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::NoSession);
    rejected(&mut b, HostOpCode::RestoreApply, &[1, 0], OpError::NoSession);

    upload(&mut b, &image);
    let p = plan(&mut b);
    rejected(&mut b, HostOpCode::RestoreApply, &[token(&p)[0] ^ 0xFF, token(&p)[1]], OpError::Conflict);
    // The library changed since PLAN (someone saved an effect): stale.
    effect(&mut b, 5, "Late", false);
    rejected(&mut b, HostOpCode::RestoreApply, &token(&p), OpError::Conflict);
    assert_eq!(b.poll_command(), None);
    // Re-plan gets a fresh token that applies.
    let p = plan(&mut b);
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
}

#[test]
fn chunk_bounds_gaps_and_crc_are_checked_and_abort_and_lease_drop_the_buffer() {
    let mut a = source_app();
    let image = download(&mut a);
    let mut b = booted();
    begin(&mut b, &image);
    assert_eq!(chunk(&mut b, image.len() - 1, &[1, 2]).error, OpError::InvalidRequest as u8, "past end");
    assert_eq!(chunk(&mut b, 0, &[]).error, OpError::InvalidRequest as u8, "empty");
    assert_eq!(chunk(&mut b, 0, &alloc::vec![0u8; 1001]).error, OpError::InvalidRequest as u8, "over 1000");
    // Gap: only the first chunk uploaded.
    assert_eq!(chunk(&mut b, 0, &image[..CHUNK]).state, 1);
    rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::InvalidRequest);
    // Corrupt byte, all present: crc mismatch.
    let mut bad = image.clone();
    bad[40] ^= 1;
    upload(&mut b, &bad[..]);
    // upload() declared crc of the bad bytes, so crc matches but the image
    // crc inside the header does not.
    rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::InvalidRequest);
    // Begin with a crc that does not match the bytes.
    let mut body = (image.len() as u16).to_le_bytes().to_vec();
    body.extend_from_slice(&0u32.to_le_bytes());
    ok(&mut b, HostOpCode::RestoreBegin, &body);
    for (i, c) in image.chunks(CHUNK).enumerate() {
        chunk(&mut b, i * CHUNK, c);
    }
    rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::InvalidRequest);
    // Size limits.
    let mut big = 4097u16.to_le_bytes().to_vec();
    big.extend_from_slice(&[0; 4]);
    rejected(&mut b, HostOpCode::RestoreBegin, &big, OpError::InvalidRequest);
    // Abort / lease drop the buffer.
    upload(&mut b, &image);
    ok(&mut b, HostOpCode::RestoreAbort, &[]);
    assert_eq!(status(&mut b)[0], 0);
    rejected(&mut b, HostOpCode::RestoreChunk, &[0, 0, 1], OpError::NoSession);
    upload(&mut b, &image);
    b.host_lease_expired();
    rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::NoSession);
}

#[test]
fn prepare_and_begin_wait_for_both_stores() {
    let mut app = App::new(240, 240);
    rejected(&mut app, HostOpCode::BackupPrepare, &[], OpError::NotReady);
    rejected(&mut app, HostOpCode::RestoreBegin, &[16, 0, 0, 0, 0, 0], OpError::NotReady);
    assert_eq!(app.backup_seq(), 0);
    assert!(app.backup_image().is_empty());
}

#[test]
fn store_full_is_reported_in_plan_with_counts_and_nothing_applies() {
    let mut a = source_app();
    let image = download(&mut a);
    let mut b = booted();
    for i in 0..8u16 {
        effect(&mut b, 20 + i, &alloc::format!("Mine{i}"), false);
    }
    upload(&mut b, &image);
    let s = rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::StoreFull);
    assert_eq!(s.payload, [2, 0], "2 effects over, 0 devices over");
    rejected(&mut b, HostOpCode::RestoreApply, &[1, 0], OpError::NoSession);
    assert_eq!(b.poll_command(), None);
}

#[test]
fn strict_validation_rejects_with_section_and_index_and_writes_nothing() {
    let mut a = source_app();
    let image = download(&mut a);
    // First effect blob starts after header + settings section + effects header.
    let settings_len = usize::from(u16::from_le_bytes([image[24 + 2], image[24 + 3]]));
    let blob0 = 24 + 4 + settings_len + 4 + 2 + 2;
    let mut bad = image.clone();
    bad[blob0] = 0xEE; // blob version
    bad[8..12].copy_from_slice(&[0; 4]);
    let crc = crc32(&bad);
    bad[8..12].copy_from_slice(&crc.to_le_bytes());
    let mut b = booted();
    upload(&mut b, &bad);
    let s = rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::BlobVersion);
    assert_eq!((s.effect_id, s.line), (2, 0), "section 2 (effects), index 0");
    assert_eq!(status(&mut b)[0], 1, "still receiving, no plan");
    rejected(&mut b, HostOpCode::RestoreApply, &[1, 0], OpError::NoSession);
    assert_eq!(b.poll_command(), None);
    assert!(b.presets.borrow().iter().next().is_none());
}

#[test]
fn editor_open_and_busy_device_block_plan_and_apply() {
    let mut a = source_app();
    let image = download(&mut a);
    let mut b = booted();
    upload(&mut b, &image);
    *b.editor_preview.borrow_mut() = Some((1, Preset::new("x"), false));
    rejected(&mut b, HostOpCode::RestorePlan, &[], OpError::EditorOpen);
    *b.editor_preview.borrow_mut() = None;
    let p = plan(&mut b);
    *b.editor_preview.borrow_mut() = Some((1, Preset::new("x"), false));
    rejected(&mut b, HostOpCode::RestoreApply, &token(&p), OpError::EditorOpen);
    *b.editor_preview.borrow_mut() = None;
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
}

#[test]
fn a_refused_effect_echo_and_missing_device_echoes_are_reported_by_kind_and_index() {
    let mut a = source_app();
    let image = download(&mut a);
    let mut b = booted();
    upload(&mut b, &image);
    let p = plan(&mut b);
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    // Refuse effect index 1 (Bright): its create echoes as a delete.
    let mut refused = None;
    let mut cmds = Vec::new();
    while let Some(c) = b.poll_command() {
        cmds.push(c);
    }
    for c in &cmds {
        if let Command::SavePreset { preset_id, blob } = c {
            if Preset::from_wire(blob).name == "Bright" {
                refused = Some(*preset_id);
                b.handle_event(Event::PresetDeleted { id: *preset_id });
            } else {
                b.handle_event(Event::PresetLoaded { id: *preset_id, blob: blob.clone() });
            }
        }
    }
    assert!(refused.is_some());
    let st = status(&mut b);
    assert_eq!((st[0], st[3], st[4], st[5]), (3, 1, 1, 1), "still applying, one failed: effect index 1");
    // Devices never echo: after 5 s they are failed and the restore completes.
    b.tick(1_000_000);
    assert_eq!(status(&mut b)[0], 3);
    b.tick(6_000_000);
    let st = status(&mut b);
    assert_eq!((st[0], st[3]), (4, 3), "complete; effect + 2 devices failed");
    assert_eq!((st[4], st[5]), (1, 1), "first failure kept: effect index 1");
}

// --- Fixtures for the web (S6): real handler output, check/regenerate ---

fn fixture_path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("fixtures").join("host_op").join(name)
}

fn check_or_write(name: &str, actual: &[u8]) {
    let path = fixture_path(name);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, actual).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
        return;
    }
    let expected = std::fs::read(&path).unwrap_or_else(|e| panic!("missing fixture {} ({e}); run UPDATE_FIXTURES=1 cargo test -p pico-link-core host_op_backup_tests", path.display()));
    assert_eq!(actual, expected.as_slice(), "fixture {} is stale; rerun with UPDATE_FIXTURES=1 and review the diff", path.display());
}

fn raw_status(app: &App) -> Vec<u8> {
    let mut buf = [0u8; 256];
    let n = app.host_op_status(&mut buf);
    buf[..n].to_vec()
}

#[test]
fn emit_backup_op_fixtures() {
    let mut a = source_app();
    let image = download(&mut a);
    super::host_op_fixtures::emit_status_fixture("backup-prepare", "BACKUP_PREPARE", &raw_status(&a));

    let mut b = booted();
    let mut body = (image.len() as u16).to_le_bytes().to_vec();
    body.extend_from_slice(&crc32(&image).to_le_bytes());
    check_or_write("request-restore-begin.bin", &req(HostOpCode::RestoreBegin, 1, &body));
    b.host_op(&req(HostOpCode::RestoreBegin, 1, &body));
    super::host_op_fixtures::emit_status_fixture("restore-begin", "RESTORE_BEGIN", &raw_status(&b));
    let mut cbody = 0u16.to_le_bytes().to_vec();
    cbody.extend_from_slice(&image[..CHUNK]);
    check_or_write("request-restore-chunk.bin", &req(HostOpCode::RestoreChunk, 2, &cbody));
    upload(&mut b, &image);
    b.host_op(&req(HostOpCode::RestorePlan, 3, &[]));
    super::host_op_fixtures::emit_status_fixture("restore-plan", "RESTORE_PLAN", &raw_status(&b));
    let p = plan(&mut b);
    check_or_write("request-restore-apply.bin", &req(HostOpCode::RestoreApply, 4, &token(&p)));
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    let mut mru = 100;
    fake_c(&mut b, &mut mru);
    b.host_op(&req(HostOpCode::RestoreStatus, 5, &[]));
    super::host_op_fixtures::emit_status_fixture("restore-status-complete", "RESTORE_STATUS", &raw_status(&b));

    let mut full = booted();
    for i in 0..8u16 {
        effect(&mut full, 20 + i, &alloc::format!("Mine{i}"), false);
    }
    upload(&mut full, &image);
    full.host_op(&req(HostOpCode::RestorePlan, 3, &[]));
    super::host_op_fixtures::emit_status_fixture("restore-store-full", "RESTORE_PLAN", &raw_status(&full));
}

/// Bead `pico-link-3eic`: SET_BRIGHTNESS saves a valid percent once and
/// rejects anything else; the library snapshot carries it and bumps its rev.
#[test]
fn set_brightness_saves_once_rejects_junk_and_shows_in_the_library() {
    let mut app = App::new(240, 240);
    let mut buf = [0u8; 2048];
    assert!(app.library_snapshot(&mut buf) > 0);
    let (rev, percent) = (u16::from_le_bytes([buf[4], buf[5]]), buf[13]);
    assert_eq!(percent, 100);

    assert_eq!(run(&mut app, HostOpCode::SetBrightness, &[50]).error, 0);
    assert_eq!(app.take_screen_brightness_to_save(), Some(crate::power::ScreenBrightness::P50));
    assert!(app.library_snapshot(&mut buf) > 0);
    assert_eq!(buf[13], 50);
    assert_ne!(u16::from_le_bytes([buf[4], buf[5]]), rev, "a change must bump library_rev");

    assert_eq!(run(&mut app, HostOpCode::SetBrightness, &[50]).error, 0);
    assert_eq!(app.take_screen_brightness_to_save(), None, "unchanged value is not rewritten");
    for bad in [&[][..], &[0], &[25], &[55], &[75], &[110]] {
        assert_ne!(run(&mut app, HostOpCode::SetBrightness, bad).error, 0);
    }
    assert_eq!(app.screen_brightness(), crate::power::ScreenBrightness::P50);
}

/// A v3 effect survives export, staged restore and apply with its blob intact.
#[test]
fn a_boosted_effect_survives_backup_and_restore() {
    let mut source = booted();
    let preset = Preset { mic_boost: crate::dsp::MicBoost::Db6, ..Preset::new("Mic") };
    source.handle_event(Event::PresetLoaded { id: 1, blob: preset.to_wire().to_vec() });
    let image = download(&mut source);

    let mut dest = booted();
    upload(&mut dest, &image);
    let planned = plan(&mut dest);
    ok(&mut dest, HostOpCode::RestoreApply, &token(&planned));
    fake_c(&mut dest, &mut 0);
    let restored: Vec<_> = dest.presets.borrow().iter().map(|(_, p)| p.clone()).collect();
    assert_eq!(restored, alloc::vec![preset]);
}

// --- Hide USB audio (bead pico-link-dag6.6): op 30 ---

#[test]
fn op_30_sets_the_flag_stages_one_save_and_rejects_anything_else() {
    let mut app = booted();
    assert!(!app.model().usb_hide);
    ok(&mut app, HostOpCode::SetUsbHide, &[1]);
    assert!(app.model().usb_hide);
    assert_eq!(app.take_usb_hide_to_save(), Some(true));
    ok(&mut app, HostOpCode::SetUsbHide, &[1]);
    assert!(app.take_usb_hide_to_save().is_none(), "an unchanged value stages no write");
    ok(&mut app, HostOpCode::SetUsbHide, &[0]);
    assert_eq!(app.take_usb_hide_to_save(), Some(false));
    for body in [&[][..], &[2], &[255]] {
        rejected(&mut app, HostOpCode::SetUsbHide, body, OpError::InvalidRequest);
        assert!(app.take_usb_hide_to_save().is_none(), "{body:?}");
    }
}

#[test]
fn op_30_is_refused_while_a_restore_applies_and_key_10_restores() {
    let mut a = source_app();
    a.set_usb_hide(true);
    let image = download(&mut a);
    let mut b = booted();
    upload(&mut b, &image);
    let p = plan(&mut b);
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    assert_eq!(status(&mut b)[0], 3, "applying");
    rejected(&mut b, HostOpCode::SetUsbHide, &[0], OpError::DeviceBusy);
    fake_c(&mut b, &mut 0);
    assert!(b.model().usb_hide, "the restored flag is applied");
    assert_eq!(b.take_usb_hide_to_save(), Some(true));
}

// --- USB audio class (bead pico-link-53wk.3): op 27 and backup key 9 ---

fn class_commands(app: &mut App) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(c) = app.poll_command() {
        if let Command::SetUsbClass { class } = c {
            out.push(class);
        }
    }
    out
}

#[test]
fn op_27_queues_a_class_switch_rejects_empty_and_ignores_unknown_classes() {
    let mut app = booted();
    for class in [1u8, 2] {
        ok(&mut app, HostOpCode::SetUsbClass, &[class]);
        assert_eq!(class_commands(&mut app), [class]);
    }
    rejected(&mut app, HostOpCode::SetUsbClass, &[], OpError::InvalidRequest);
    assert!(class_commands(&mut app).is_empty(), "a rejected op queues nothing");
    // Forward compatibility (bead pico-link-f1rf.2): a class this build does not
    // know (3 = Hi-res on newer firmware) is "no change": done, nothing queued.
    for body in [&[0u8][..], &[3], &[255], &[3, 1]] {
        ok(&mut app, HostOpCode::SetUsbClass, body);
        assert!(class_commands(&mut app).is_empty(), "an unknown class queues nothing: {body:?}");
    }
}

// Hi-res (bead pico-link-f1rf.4): value 3 is accepted by op 27 only when the
// firmware's usb_modes_supported byte (what C reports in UsbClassStatus) has bit 3.
fn report_modes(app: &mut App, active: u8, committed: u8, modes_supported: u8) {
    app.handle_event(Event::UsbClassStatus { active, committed, trial: 0, last_result: 0, modes_supported, last_trial: 0 });
}

#[test]
fn op_27_accepts_hires_only_when_the_firmware_offers_it() {
    let mut app = booted();
    // Before C reports, and with a 0x06 mask (no Hi-res build): 3 is a no-op.
    ok(&mut app, HostOpCode::SetUsbClass, &[3]);
    assert!(class_commands(&mut app).is_empty());
    report_modes(&mut app, 2, 2, 0x06);
    ok(&mut app, HostOpCode::SetUsbClass, &[3]);
    assert!(class_commands(&mut app).is_empty(), "mask 0x06 has no bit 3");
    // A Hi-res build reports 0x0e: 3 reaches C, and 1 and 2 still do.
    report_modes(&mut app, 2, 2, 0x0e);
    for class in [3u8, 1, 2] {
        ok(&mut app, HostOpCode::SetUsbClass, &[class]);
        assert_eq!(class_commands(&mut app), [class]);
    }
    // Other unknown values stay no-ops, and a longer body is still read by its first byte only.
    for body in [&[0u8][..], &[4], &[255]] {
        ok(&mut app, HostOpCode::SetUsbClass, body);
        assert!(class_commands(&mut app).is_empty(), "{body:?}");
    }
}

#[test]
fn a_hires_backup_restores_as_a_trial_only_on_a_device_that_offers_it() {
    use super::backup::{decode_backup, KEY_USB_CLASS};
    let mut a = source_app();
    a.handle_event(Event::UsbClassLoaded { committed: 3 });
    let image = download(&mut a);
    assert_eq!(decode_backup(&image).unwrap().usb_class, Some(3));
    assert!(image.windows(3).any(|w| w == [KEY_USB_CLASS, 1, 3]));
    for (modes, want) in [(0x0eu8, vec![3u8]), (0x06, vec![])] {
        let mut b = booted();
        report_modes(&mut b, 2, 2, modes);
        b.handle_event(Event::UsbClassLoaded { committed: 2 });
        let mut mru = 100;
        upload(&mut b, &image);
        let p = plan(&mut b);
        ok(&mut b, HostOpCode::RestoreApply, &token(&p));
        let mut class = Vec::new();
        while let Some(c) = b.poll_command() {
            match c {
                Command::SetUsbClass { class: k } => class.push(k),
                Command::SavePreset { preset_id, blob } => b.handle_event(Event::PresetLoaded { id: preset_id, blob }),
                Command::ImportDevice { addr, name, codec_id, ldac_quality, preset_id } => {
                    mru += 1;
                    b.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name, mru_seq: mru, codec_id, codecs: 0, ldac_quality, preset_id, bonded: false }));
                }
                _ => {}
            }
        }
        assert_eq!(status(&mut b)[0], 4, "complete, modes {modes:#x}");
        class.extend(class_commands(&mut b));
        assert_eq!(class, want, "modes {modes:#x}");
    }
}

#[test]
fn op_27_is_refused_while_a_restore_applies() {
    let mut a = source_app();
    let image = download(&mut a);
    let mut b = booted();
    upload(&mut b, &image);
    let p = plan(&mut b);
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    assert_eq!(status(&mut b)[0], 3, "applying");
    rejected(&mut b, HostOpCode::SetUsbClass, &[1], OpError::DeviceBusy);
}

#[test]
fn backup_key_9_carries_the_committed_class_and_restores_as_a_trial_after_the_rest() {
    use super::backup::{decode_backup, KEY_USB_CLASS};
    let mut a = source_app();
    assert_eq!(decode_backup(&download(&mut a)).unwrap().usb_class, None, "unknown class: no key");
    a.handle_event(Event::UsbClassLoaded { committed: 1 });
    let image = download(&mut a);
    assert_eq!(decode_backup(&image).unwrap().usb_class, Some(1));
    assert!(image.windows(3).any(|w| w == [KEY_USB_CLASS, 1, 1]));

    // A destination on the other class: effects and devices land first, the
    // class request comes only once the restore is complete.
    let mut b = booted();
    b.handle_event(Event::UsbClassLoaded { committed: 2 });
    let mut mru = 100;
    upload(&mut b, &image);
    let p = plan(&mut b);
    assert_eq!(p.payload[0], 3, "cushion, abr floor and the class changed");
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    let mut seen = Vec::new();
    while let Some(c) = b.poll_command() {
        match c {
            Command::SetUsbClass { class } => seen.push(("class", class)),
            Command::SavePreset { preset_id, blob } => {
                seen.push(("effect", 0));
                b.handle_event(Event::PresetLoaded { id: preset_id, blob });
            }
            Command::ImportDevice { addr, name, codec_id, ldac_quality, preset_id } => {
                seen.push(("device", 0));
                mru += 1;
                b.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name, mru_seq: mru, codec_id, codecs: 0, ldac_quality, preset_id, bonded: false }));
            }
            _ => {}
        }
        if status(&mut b)[0] == 4 {
            break;
        }
        assert!(!seen.iter().any(|(k, _)| *k == "class"), "no class request before the restore is complete");
    }
    assert_eq!(status(&mut b)[0], 4, "complete");
    assert_eq!(class_commands(&mut b), [1], "exactly one trial request, after completion");
    assert!(!seen.iter().any(|(k, _)| *k == "class"));

    // Same class on the destination: nothing to switch. An image without the
    // key (every older one) never switches.
    let mut c = booted();
    c.handle_event(Event::UsbClassLoaded { committed: 1 });
    upload(&mut c, &image);
    let p = plan(&mut c);
    ok(&mut c, HostOpCode::RestoreApply, &token(&p));
    assert!(class_commands(&mut c).is_empty());
    let mut d = booted();
    d.handle_event(Event::UsbClassLoaded { committed: 1 });
    let old = download(&mut source_app());
    upload(&mut d, &old);
    let p = plan(&mut d);
    ok(&mut d, HostOpCode::RestoreApply, &token(&p));
    assert!(class_commands(&mut d).is_empty());
}

#[test]
fn a_partially_failed_restore_does_not_switch_the_usb_class() {
    let mut a = source_app();
    a.handle_event(Event::UsbClassLoaded { committed: 1 });
    let image = download(&mut a);
    let mut b = booted();
    b.handle_event(Event::UsbClassLoaded { committed: 2 });
    upload(&mut b, &image);
    let p = plan(&mut b);
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    // Effects echo; devices never do, so they time out as failed.
    let mut cmds = Vec::new();
    while let Some(c) = b.poll_command() {
        cmds.push(c);
    }
    for c in cmds {
        if let Command::SavePreset { preset_id, blob } = c {
            b.handle_event(Event::PresetLoaded { id: preset_id, blob });
        }
    }
    b.tick(6_000_000);
    let st = status(&mut b);
    assert_eq!(st[0], 4, "complete");
    assert!(st[3] > 0, "some writes failed");
    assert!(class_commands(&mut b).is_empty(), "no class switch after a partial failure");
}

#[test]
fn key_9_with_an_unknown_class_is_skipped_not_a_failure() {
    use super::backup::{decode_backup, KEY_USB_CLASS};
    let mut a = source_app();
    a.handle_event(Event::UsbClassLoaded { committed: 2 });
    let mut image = download(&mut a);
    let at = image.windows(3).position(|w| w == [KEY_USB_CLASS, 1, 2]).unwrap();
    image[at + 2] = 5;
    let crc_at = 8;
    image[crc_at..crc_at + 4].fill(0);
    let crc = crc32(&image);
    image[crc_at..crc_at + 4].copy_from_slice(&crc.to_le_bytes());
    let img = decode_backup(&image).expect("an unknown class must not fail the decode");
    assert_eq!(img.usb_class, None, "no class to restore");
    assert_eq!(img.skipped_unknown, 1);
    // And a restore of that image never queues a class switch.
    let mut b = booted();
    upload(&mut b, &image);
    let p = plan(&mut b);
    ok(&mut b, HostOpCode::RestoreApply, &token(&p));
    assert!(class_commands(&mut b).is_empty());
}
