// Page-0 Home telemetry snapshot decoder. Mirrors the wire layout owned by
// `core/src/app/telemetry.rs` (its module doc comment has the authoritative
// byte table; `encode_home_snapshot`/`decode_home_snapshot` are the Rust
// side of this same contract, and `FaultKey::ALL` in
// `core/src/app/fault.rs` fixes the six fault slots' order). This is a
// hand-ported TS mirror per FERN DESIGN section 5 ("core emits, JS
// asserts") -- fixture-backed round-trip tests belong on jyhk.9/.11; this
// file is the typed decoder those tests exercise.
//
// Requested over `iface 6`'s CLASS `GET_TELEMETRY` (`PL_CFG_REQ_GET_TELEMETRY
// = 0x03`, `firmware/src/usb_config_itf.h`), `wValue` = page id. Only page 0
// ("Home") exists today.

export const TELEMETRY_PROTO = 1;
export const TELEMETRY_PAGE_HOME = 0;
/**
 * Proto 1's minimum page-0 length -- what `decodeHomeSnapshot` requires to
 * decode at all. Proto 1 is append-only (core/src/app/telemetry.rs's module
 * doc comment): older firmware may still send exactly this many bytes, so
 * this stays the decode floor even as the wire grows past it.
 */
export const HOME_SNAPSHOT_LEN = 163;
/**
 * The current full page-0 length: the `pico-link-jyhk.18` append (library
 * revision, preview/editor-open flags, editor effect id, codec-fallback
 * byte -- `core/src/app/telemetry.rs`'s `163..169` table) plus the
 * `pico-link-jyhk.27` append (`radio_rev`, `169..171`). Checked against
 * `fixtures/telemetry/constants.json`'s `HOME_SNAPSHOT_LEN` in
 * `constants.fixture.test.ts`. A snapshot shorter than this but at least
 * `HOME_SNAPSHOT_LEN` still decodes -- `extras` is `undefined` on it.
 */
export const HOME_SNAPSHOT_EXTRAS_LEN = 172;
/**
 * The current full page-0 length, with the `pico-link-1q4u.14` voice append
 * (`172..200`). Shorter snapshots (older firmware) decode without `voice`.
 */
export const HOME_SNAPSHOT_FULL_LEN = 200;

const CODEC_WORD_CAP = 8;
const DEVICE_NAME_CAP = 32;
const FX_NAME_CAP = 16;
const FAULT_SLOT_COUNT = 6;
const FAULT_SLOT_LEN = 13;

const OFF_PROTO = 0;
const OFF_PAGE = 1;
const OFF_LEN = 2;
const OFF_UPTIME_MS = 4;
const OFF_SNAP_SEQ = 8;
const OFF_LINK = 12;
const OFF_FLAGS = 13;
const OFF_KBPS = 14;
const OFF_CODEC_LEN = 16;
const OFF_CODEC_BYTES = OFF_CODEC_LEN + 1;
const OFF_NAME_LEN = OFF_CODEC_BYTES + CODEC_WORD_CAP;
const OFF_NAME_BYTES = OFF_NAME_LEN + 1;
const OFF_FX_LEN = OFF_NAME_BYTES + DEVICE_NAME_CAP;
const OFF_FX_BYTES = OFF_FX_LEN + 1;
const OFF_VOL_LEVEL = OFF_FX_BYTES + FX_NAME_CAP;
const OFF_VOL_SOURCE = OFF_VOL_LEVEL + 1;
const OFF_PEAK_L = OFF_VOL_SOURCE + 1;
const OFF_PEAK_R = OFF_PEAK_L + 1;
const OFF_RMS_L = OFF_PEAK_R + 1;
const OFF_RMS_R = OFF_RMS_L + 1;
const OFF_RECEIVED_MS = OFF_RMS_R + 1;
const OFF_FAULTS = OFF_RECEIVED_MS + 4;
const OFF_LIBRARY_REV = OFF_FAULTS + FAULT_SLOT_COUNT * FAULT_SLOT_LEN; // 163
const OFF_FLAGS2 = OFF_LIBRARY_REV + 2;
const OFF_DEVICE_EDITOR_EFFECT_ID = OFF_FLAGS2 + 1;
const OFF_CODEC_FALLBACK_REASON = OFF_DEVICE_EDITOR_EFFECT_ID + 2;
// The `pico-link-jyhk.27` append (design sec 13.4): `GET_RADIO`'s
// `radio_rev` counter, mirrored here so the page can react to a radio
// session change (a scan, a connect attempt) within one telemetry poll
// without a separate `GET_RADIO` round trip -- see core/src/app/
// telemetry.rs's `169..171` table.
const OFF_RADIO_REV = OFF_CODEC_FALLBACK_REASON + 1;
// `pico-link-6cd0.4` append (`171..172`): headphone battery percent, 0xFF = absent.
const OFF_BATTERY = OFF_RADIO_REV + 2;
const BATTERY_ABSENT = 0xff;
// `pico-link-1q4u.14` append: voice state + detail, then two mic fault slots.
const OFF_VOICE_STATE = HOME_SNAPSHOT_EXTRAS_LEN;
const OFF_VOICE_DETAIL = OFF_VOICE_STATE + 1;
const OFF_MIC_FAULTS = OFF_VOICE_DETAIL + 1;

const FLAG2_HOST_PREVIEW_ACTIVE = 1 << 0;
const FLAG2_DEVICE_EDITOR_OPEN = 1 << 1;
const FLAG2_PRESETS_READY = 1 << 2;
/** The Bluetooth controller chip is not responding (bead pico-link-ltvh). */
const FLAG2_CONTROLLER_UNRESPONSIVE = 1 << 3;

const FLAG_ADAPTIVE = 1 << 0;
const FLAG_KBPS_IS_LIVE = 1 << 1;
const FLAG_VOLUME_PRESENT = 1 << 2;
const FLAG_MUTED = 1 << 3;
const FLAG_LEVEL_PRESENT = 1 << 4;

const VALUE_KIND_NONE = 0;
const VALUE_KIND_RATIO = 1;
const VALUE_KIND_COUNT = 2;
const VALUE_KIND_MILLIS = 3;

/** `FaultKey::ALL` order (`core/src/app/fault.rs`). Append-only ordinals. */
export const FAULT_KEYS = ["buf_starved", "buf_overflow", "usb_supply_low", "air_congested", "air_link_lost", "enc_resync"] as const;

/** The two microphone faults, carried separately after the voice bytes. */
export const MIC_FAULT_KEYS = ["mic_start_failed", "mic_link_dropped"] as const;
export const ALL_FAULT_KEYS = [...FAULT_KEYS, ...MIC_FAULT_KEYS] as const;

type BaseFaultKey = (typeof FAULT_KEYS)[number];
type MicFaultKey = (typeof MIC_FAULT_KEYS)[number];
export type FaultKey = BaseFaultKey | MicFaultKey;
/** Every base key is present; a mic key only when that fault was raised. */
export type Faults = Record<BaseFaultKey, DecodedFault | null> & Partial<Record<MicFaultKey, DecodedFault | null>>;

/**
 * HD voice as the dongle reports it. "Not offered" (Pimoroni, no headset, no
 * HFP) and older firmware are both an absent value: the page shows nothing.
 */
export type VoiceStatus =
  | { state: "off" }
  | { state: "starting" }
  | { state: "on"; codec: "mSBC" | "CVSD" }
  | { state: "stopping" }
  | { state: "failed"; reason: "didNotStart" | "linkDropped" };

function decodeVoice(state: number, detail: number): VoiceStatus | undefined {
  switch (state) {
    case 1:
      return { state: "off" };
    case 2:
      return { state: "starting" };
    case 3:
      return { state: "on", codec: detail === 1 ? "CVSD" : "mSBC" };
    case 4:
      return { state: "stopping" };
    case 5:
      return { state: "failed", reason: detail === 1 ? "linkDropped" : "didNotStart" };
    default:
      return undefined;
  }
}

function encodeVoice(voice: VoiceStatus | undefined): [number, number] {
  switch (voice?.state) {
    case "off":
      return [1, 0];
    case "starting":
      return [2, 0];
    case "on":
      return [3, voice.codec === "CVSD" ? 1 : 0];
    case "stopping":
      return [4, 0];
    case "failed":
      return [5, voice.reason === "linkDropped" ? 1 : 0];
    default:
      return [0, 0];
  }
}

/** The microphone could be hearing the user (stays true while stopping). */
export function micLive(voice: VoiceStatus | undefined): boolean {
  return voice?.state === "on" || voice?.state === "stopping";
}

export type FaultValue = { kind: "ratio"; value: number } | { kind: "count"; value: number } | { kind: "millis"; value: number } | { kind: "none" };

function decodeFaultValue(kind: number, value: number): FaultValue {
  switch (kind) {
    case VALUE_KIND_RATIO:
      return { kind: "ratio", value };
    case VALUE_KIND_COUNT:
      return { kind: "count", value };
    case VALUE_KIND_MILLIS:
      return { kind: "millis", value };
    default:
      // Unknown kind (VALUE_KIND_NONE or a future proto's ordinal) decodes
      // to "no value" -- never matched as a discriminant. Mirrors
      // `value_from_kind` in telemetry.rs.
      return { kind: "none" };
  }
}

export interface DecodedFault {
  count: number;
  firstSeenMs: number;
  lastSeenMs: number;
  value: FaultValue;
}

export type VolumeSource = "host" | "sink" | "device";

function decodeVolumeSource(source: number): VolumeSource {
  switch (source) {
    case 1:
      return "sink";
    case 2:
      return "device";
    default:
      return "host";
  }
}

/**
 * The `163..169` append (bead `pico-link-jyhk.18`) -- mirrors core's
 * `HomeSnapshotExtras`/its round trip back off the wire. `undefined` on
 * `HomeSnapshot.extras` when the payload is exactly `HOME_SNAPSHOT_LEN`
 * (163) bytes, i.e. older firmware that predates this append.
 */
export interface HomeSnapshotExtras {
  libraryRev: number;
  hostPreviewActive: boolean;
  deviceEditorOpen: boolean;
  deviceEditorEffectId: number;
  presetsReady: boolean;
  /** `0` = none. */
  codecFallbackReason: number;
  /**
   * `GET_RADIO`'s revision counter, as of the `pico-link-jyhk.27`
   * `169..171` append. `0` on a snapshot exactly `HOME_SNAPSHOT_EXTRAS_LEN`
   * bytes long that predates this append is indistinguishable from "never
   * encoded" -- same convention `libraryRev` follows.
   */
  radioRev: number;
  /** Headphone battery 0..=100, `null` when absent (`pico-link-6cd0.4`, `171..172`). */
  batteryPercent: number | null;
  /** flags2 bit3: the device cannot bring Bluetooth up (blank or dead controller). Absent counts as false. */
  controllerUnresponsive?: boolean;
}

export interface HomeSnapshot {
  uptimeMs: number;
  /** `0` means "not ready" (design section 3, flow step (c)). */
  snapSeq: number;
  linkConnected: boolean;
  codecWord: string;
  kbps: number;
  kbpsAdaptive: boolean;
  kbpsIsLive: boolean;
  deviceName: string;
  /** Empty means Off. */
  fxPresetName: string;
  volumeLevel: number;
  volumeMuted: boolean;
  volumeSource: VolumeSource;
  volumePresent: boolean;
  peakL: number;
  peakR: number;
  rmsL: number;
  rmsR: number;
  receivedMs: number;
  levelPresent: boolean;
  /** `FAULT_KEYS` order, `null` for a key never raised. */
  faults: Faults;
  /** `undefined` when voice is not offered or the firmware predates it. */
  voice?: VoiceStatus;
  /** The `163..169` append; `undefined` on a pre-append (163-byte) snapshot. */
  extras: HomeSnapshotExtras | undefined;
}

const utf8Decoder = new TextDecoder("utf-8");

function readFixedStr(view: DataView, lenOff: number, bytesOff: number, cap: number): string {
  const len = Math.min(view.getUint8(lenOff), cap);
  const bytes = new Uint8Array(view.buffer, view.byteOffset + bytesOff, len);
  return utf8Decoder.decode(bytes);
}

function decodeBattery(raw: number): number | null {
  return raw <= 100 && raw !== BATTERY_ABSENT ? raw : null;
}

/**
 * Decodes a page-0 payload `encode_home_snapshot` (core/src/app/
 * telemetry.rs) produced. Returns `null` if `bytes` is too short, or if
 * `proto`/`page` don't match -- the design's "on an unknown proto, show
 * update-needed and stop polling" rule starts here.
 */
export function decodeHomeSnapshot(bytes: ArrayBuffer | Uint8Array): HomeSnapshot | null {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (u8.byteLength < HOME_SNAPSHOT_LEN) {
    return null;
  }
  const view = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);

  if (view.getUint8(OFF_PROTO) !== TELEMETRY_PROTO || view.getUint8(OFF_PAGE) !== TELEMETRY_PAGE_HOME) {
    return null;
  }

  const uptimeMs = view.getUint32(OFF_UPTIME_MS, true);
  const snapSeq = view.getUint32(OFF_SNAP_SEQ, true);
  const linkConnected = view.getUint8(OFF_LINK) !== 0;
  const flags = view.getUint8(OFF_FLAGS);
  const kbps = view.getUint16(OFF_KBPS, true);
  const codecWord = readFixedStr(view, OFF_CODEC_LEN, OFF_CODEC_BYTES, CODEC_WORD_CAP);
  const deviceName = readFixedStr(view, OFF_NAME_LEN, OFF_NAME_BYTES, DEVICE_NAME_CAP);
  const fxPresetName = readFixedStr(view, OFF_FX_LEN, OFF_FX_BYTES, FX_NAME_CAP);
  const volumeLevel = view.getUint8(OFF_VOL_LEVEL);
  const volumeSource = decodeVolumeSource(view.getUint8(OFF_VOL_SOURCE));
  const peakL = view.getUint8(OFF_PEAK_L);
  const peakR = view.getUint8(OFF_PEAK_R);
  const rmsL = view.getUint8(OFF_RMS_L);
  const rmsR = view.getUint8(OFF_RMS_R);
  const receivedMs = view.getUint32(OFF_RECEIVED_MS, true);

  const faults = {} as Faults;
  FAULT_KEYS.forEach((key, i) => {
    faults[key] = readFaultSlot(view, OFF_FAULTS + i * FAULT_SLOT_LEN);
  });

  let voice: VoiceStatus | undefined;
  if (u8.byteLength >= HOME_SNAPSHOT_FULL_LEN) {
    voice = decodeVoice(view.getUint8(OFF_VOICE_STATE), view.getUint8(OFF_VOICE_DETAIL));
    MIC_FAULT_KEYS.forEach((key, i) => {
      const entry = readFaultSlot(view, OFF_MIC_FAULTS + i * FAULT_SLOT_LEN);
      if (entry) faults[key] = entry;
    });
  }

  let extras: HomeSnapshotExtras | undefined;
  if (u8.byteLength >= HOME_SNAPSHOT_EXTRAS_LEN) {
    const flags2 = view.getUint8(OFF_FLAGS2);
    extras = {
      libraryRev: view.getUint16(OFF_LIBRARY_REV, true),
      hostPreviewActive: (flags2 & FLAG2_HOST_PREVIEW_ACTIVE) !== 0,
      deviceEditorOpen: (flags2 & FLAG2_DEVICE_EDITOR_OPEN) !== 0,
      deviceEditorEffectId: view.getUint16(OFF_DEVICE_EDITOR_EFFECT_ID, true),
      presetsReady: (flags2 & FLAG2_PRESETS_READY) !== 0,
      controllerUnresponsive: (flags2 & FLAG2_CONTROLLER_UNRESPONSIVE) !== 0,
      codecFallbackReason: view.getUint8(OFF_CODEC_FALLBACK_REASON),
      // `HOME_SNAPSHOT_EXTRAS_LEN` (172) already covers `OFF_BATTERY`,
      // so this branch (gated on `u8.byteLength >= HOME_SNAPSHOT_EXTRAS_LEN`
      // above) always has the bytes for this field.
      radioRev: view.getUint16(OFF_RADIO_REV, true),
      batteryPercent: decodeBattery(view.getUint8(OFF_BATTERY)),
    };
  }

  return {
    uptimeMs,
    snapSeq,
    linkConnected,
    codecWord,
    kbps,
    kbpsAdaptive: (flags & FLAG_ADAPTIVE) !== 0,
    kbpsIsLive: (flags & FLAG_KBPS_IS_LIVE) !== 0,
    deviceName,
    fxPresetName,
    volumeLevel,
    volumeMuted: (flags & FLAG_MUTED) !== 0,
    volumeSource,
    volumePresent: (flags & FLAG_VOLUME_PRESENT) !== 0,
    peakL,
    peakR,
    rmsL,
    rmsR,
    receivedMs,
    levelPresent: (flags & FLAG_LEVEL_PRESENT) !== 0,
    faults,
    ...(voice ? { voice } : {}),
    extras,
  };
}

function readFaultSlot(view: DataView, slotOff: number): DecodedFault | null {
  const count = view.getUint16(slotOff, true);
  if (count === 0) return null;
  return {
    count,
    firstSeenMs: view.getUint32(slotOff + 2, true),
    lastSeenMs: view.getUint32(slotOff + 6, true),
    value: decodeFaultValue(view.getUint8(slotOff + 10), view.getUint16(slotOff + 11, true)),
  };
}

function writeFaultSlot(view: DataView, slotOff: number, entry: DecodedFault): void {
  view.setUint16(slotOff, entry.count, true);
  view.setUint32(slotOff + 2, entry.firstSeenMs, true);
  view.setUint32(slotOff + 6, entry.lastSeenMs, true);
  const kind = entry.value.kind === "ratio" ? VALUE_KIND_RATIO : entry.value.kind === "count" ? VALUE_KIND_COUNT : entry.value.kind === "millis" ? VALUE_KIND_MILLIS : VALUE_KIND_NONE;
  view.setUint8(slotOff + 10, kind);
  view.setUint16(slotOff + 11, entry.value.kind === "none" ? 0 : entry.value.value, true);
}

function writeFixedStr(u8: Uint8Array, view: DataView, lenOff: number, bytesOff: number, cap: number, s: string) {
  const encoded = new TextEncoder().encode(s).slice(0, cap);
  view.setUint8(lenOff, encoded.length);
  u8.set(encoded, bytesOff);
  u8.fill(0, bytesOff + encoded.length, bytesOff + cap);
}

/**
 * Test/fixture helper: encodes a snapshot's fields into the same wire
 * layout `decodeHomeSnapshot` reads, for round-trip tests and for
 * `FakeTransport`'s synthesized replies. Not a port of `encode_
 * home_snapshot` (that stays Rust-only, reading `BtModel`/`PresetStore`) --
 * this takes already-decoded fields, the inverse of `decodeHomeSnapshot`.
 */
export function encodeHomeSnapshotForTest(input: HomeSnapshot): Uint8Array {
  const wireLen = input.extras === undefined ? HOME_SNAPSHOT_LEN : HOME_SNAPSHOT_FULL_LEN;
  const u8 = new Uint8Array(wireLen);
  const view = new DataView(u8.buffer);

  view.setUint8(OFF_PROTO, TELEMETRY_PROTO);
  view.setUint8(OFF_PAGE, TELEMETRY_PAGE_HOME);
  view.setUint16(OFF_LEN, wireLen, true);
  view.setUint32(OFF_UPTIME_MS, input.uptimeMs, true);
  view.setUint32(OFF_SNAP_SEQ, input.snapSeq, true);
  view.setUint8(OFF_LINK, input.linkConnected ? 1 : 0);

  let flags = 0;
  if (input.kbpsAdaptive) flags |= FLAG_ADAPTIVE;
  if (input.kbpsIsLive) flags |= FLAG_KBPS_IS_LIVE;
  if (input.volumePresent) flags |= FLAG_VOLUME_PRESENT;
  if (input.volumeMuted) flags |= FLAG_MUTED;
  if (input.levelPresent) flags |= FLAG_LEVEL_PRESENT;
  view.setUint8(OFF_FLAGS, flags);

  view.setUint16(OFF_KBPS, input.kbps, true);
  writeFixedStr(u8, view, OFF_CODEC_LEN, OFF_CODEC_BYTES, CODEC_WORD_CAP, input.codecWord);
  writeFixedStr(u8, view, OFF_NAME_LEN, OFF_NAME_BYTES, DEVICE_NAME_CAP, input.deviceName);
  writeFixedStr(u8, view, OFF_FX_LEN, OFF_FX_BYTES, FX_NAME_CAP, input.fxPresetName);
  view.setUint8(OFF_VOL_LEVEL, input.volumeLevel);
  view.setUint8(OFF_VOL_SOURCE, input.volumeSource === "sink" ? 1 : input.volumeSource === "device" ? 2 : 0);
  view.setUint8(OFF_PEAK_L, input.peakL);
  view.setUint8(OFF_PEAK_R, input.peakR);
  view.setUint8(OFF_RMS_L, input.rmsL);
  view.setUint8(OFF_RMS_R, input.rmsR);
  view.setUint32(OFF_RECEIVED_MS, input.receivedMs, true);

  FAULT_KEYS.forEach((key, i) => {
    const entry = input.faults[key];
    if (entry) writeFaultSlot(view, OFF_FAULTS + i * FAULT_SLOT_LEN, entry);
  });

  if (wireLen >= HOME_SNAPSHOT_FULL_LEN) {
    const [state, detail] = encodeVoice(input.voice);
    view.setUint8(OFF_VOICE_STATE, state);
    view.setUint8(OFF_VOICE_DETAIL, detail);
    MIC_FAULT_KEYS.forEach((key, i) => {
      const entry = input.faults[key];
      if (entry) writeFaultSlot(view, OFF_MIC_FAULTS + i * FAULT_SLOT_LEN, entry);
    });
  }

  if (input.extras !== undefined) {
    view.setUint16(OFF_LIBRARY_REV, input.extras.libraryRev, true);
    let flags2 = 0;
    if (input.extras.hostPreviewActive) flags2 |= FLAG2_HOST_PREVIEW_ACTIVE;
    if (input.extras.deviceEditorOpen) flags2 |= FLAG2_DEVICE_EDITOR_OPEN;
    if (input.extras.presetsReady) flags2 |= FLAG2_PRESETS_READY;
    if (input.extras.controllerUnresponsive) flags2 |= FLAG2_CONTROLLER_UNRESPONSIVE;
    view.setUint8(OFF_FLAGS2, flags2);
    view.setUint8(OFF_BATTERY, input.extras.batteryPercent ?? BATTERY_ABSENT);
    view.setUint16(OFF_DEVICE_EDITOR_EFFECT_ID, input.extras.deviceEditorEffectId, true);
    view.setUint8(OFF_CODEC_FALLBACK_REASON, input.extras.codecFallbackReason);
    // Bug found on pico-link-jyhk.30: this write was missing entirely --
    // `encodeHomeSnapshotForTest` always emitted `radio_rev` as `0`
    // regardless of `input.extras.radioRev`, silently defeating every
    // radio_rev-driven refresh test (`RadioController.checkForRadioChange`)
    // built against `FakeTransport`. `decodeHomeSnapshot`'s read side
    // (`OFF_RADIO_REV`) was already correct.
    view.setUint16(OFF_RADIO_REV, input.extras.radioRev, true);
  }

  return u8;
}

/** A snapshot with every field absent/zeroed -- "not ready" (`snapSeq === 0`). */
export function emptyHomeSnapshot(): HomeSnapshot {
  const faults = {} as Faults;
  for (const key of FAULT_KEYS) faults[key] = null;
  return {
    uptimeMs: 0,
    snapSeq: 0,
    linkConnected: false,
    codecWord: "",
    kbps: 0,
    kbpsAdaptive: false,
    kbpsIsLive: false,
    deviceName: "",
    fxPresetName: "",
    volumeLevel: 0,
    volumeMuted: false,
    volumeSource: "host",
    volumePresent: false,
    peakL: 0,
    peakR: 0,
    rmsL: 0,
    rmsR: 0,
    receivedMs: 0,
    levelPresent: false,
    faults,
    extras: undefined,
  };
}

/** Levels arrive only while audio is sent; one this fresh means something is playing (whatever the codec). */
const LEVEL_FRESH_MS = 2000;

export function soundFlowing(s: HomeSnapshot): boolean {
  return s.levelPresent && s.uptimeMs - s.receivedMs < LEVEL_FRESH_MS;
}
