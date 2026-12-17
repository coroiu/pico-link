// Backup image codec (backup_proto 1), mirroring `core/src/app/backup.rs`'s
// `decode_backup` byte-for-byte; validated against every
// `fixtures/backup/*.bin` + `.json` golden by `backup.fixture.test.ts`.
// Layout: `.planning/design/2026-12-06-device-state-export-import.md` 4.1.
// The device's PLAN is the authority on validity (strict setting ranges,
// blob validation); this decoder is structural (magic, proto, length, crc,
// section framing) plus the display summary. Unknown sections / settings
// keys / record tails are skipped and counted (forward compatibility).
import { BLOB_LEN, decodePresetBlob } from "./library";

export const BACKUP_PROTO = 1;
export const BACKUP_MAGIC = "PLBK";
export const BACKUP_HEADER_LEN = 24;
export const BACKUP_MAX_LEN = 1119;
/** The restore mailbox cap (`RESTORE_BEGIN.total_len` 1..=4096). */
export const RESTORE_MAX_TOTAL_LEN = 4096;

const SECTION_SETTINGS = 1;
const SECTION_EFFECTS = 2;
const SECTION_DEVICES = 3;
const KEY_DISPLAY = 1;
const KEY_CUSHION = 2;
const KEY_ABR_FLOOR = 3;
const KEY_NP_SETTINGS = 4;
const KEY_BRIGHTNESS = 5;
// Exact screensaver settings; key 1 carries a legacy projection of them.
// 7 bytes now: [mode (disconnected type), secs, bright, reserved, speed, connected type]. Older
// images carry 5 or 6 bytes with a scope at [4]; they migrate to one type per link state.
const KEY_SCREENSAVER = 6;
/** "Audio warnings", present only when On. */
const KEY_AUDIO_WARNINGS = 7;
/** The committed USB audio class (1 UAC1, 2 UAC2); a restore applies it as a trial. Absent from older images. */
/** Hardware button map `[single, double, hold]`; always written, read here only so it is not counted unknown. */
const KEY_BUTTON_MAP = 8;
const KEY_USB_CLASS = 9;
/** "Hide USB audio": one byte `1`, written only when On (bead pico-link-dag6.6). */
const KEY_USB_HIDE = 10;
const KEY_PHONE_CONTROL = 11;
/** The 96 kHz USB toggle (bead pico-link-f1rf.16.8): one byte 0 or 1, always written by current firmware. */
const KEY_USB_HIRES = 12;
const DEVICE_NAME_CAP = 32;
const EFFECT_REC_LEN = 2 + BLOB_LEN;
const DEVICE_REC_LEN = 6 + 1 + DEVICE_NAME_CAP + 4 + 1 + 2 + 1;

let crcTable: Uint32Array | undefined;

/** IEEE CRC-32 (reflected, poly 0xEDB88320), same as core's `crc32`. */
export function crc32(data: Uint8Array): number {
  if (!crcTable) {
    crcTable = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      crcTable[n] = c >>> 0;
    }
  }
  let crc = 0xffffffff;
  for (let i = 0; i < data.length; i++) crc = crcTable[(crc ^ data[i]!) & 0xff]! ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

export type BackupDecodeErrorCode = "length" | "badMagic" | "unsupportedProto" | "badCrc" | "malformed" | "duplicateSection";

export class BackupDecodeError extends Error {
  readonly code: BackupDecodeErrorCode;
  constructor(code: BackupDecodeErrorCode, message: string) {
    super(message);
    this.code = code;
    this.name = "BackupDecodeError";
  }
}

export type BackupBoard = "unknown" | "pimoroni_pico_plus2_w" | "pico_link_hw";

export function boardFromWire(b: number): BackupBoard {
  return b === 1 ? "pimoroni_pico_plus2_w" : b === 2 ? "pico_link_hw" : "unknown";
}

export interface BackupEffect {
  sourceId: number;
  /** The raw 80 B `Preset::to_wire` blob, uploaded verbatim. */
  blob: Uint8Array;
}

export interface BackupDevice {
  /** `AA:BB:CC:DD:EE:FF`, upper-case. */
  addr: string;
  name: string;
  mruSeq: number;
  ldacQuality: number;
  /** `0` = Off. */
  presetSourceId: number;
  bondedOnSource: boolean;
  /** Pinned codec id, `0` = Automatic. */
  codecId: number;
}

export interface BackupImage {
  /** Total image length in bytes. */
  wireLen: number;
  /** The header's own crc32 field (computed with that field zeroed). */
  headerCrc32: number;
  sourceBoard: BackupBoard;
  sourceBoardWire: number;
  sourceLocalAddr: string;
  fwBuild: number;
  /** `null` = the key is absent from the image (leave the destination's value). */
  /** `mode` is the saver type while disconnected, `connectedMode` while connected (ScreensaverMode wire 1..3). */
  display: { mode: number; connectedMode: number; timeoutS: number } | null;
  cushion: number | null;
  abrFloor: number | null;
  npSettings: number | null;
  /** Screen brightness percent; absent from images older than the setting. */
  brightness: number | null;
  /** 1 when "Audio warnings" is On; null otherwise (absent means Off). */
  audioWarnings: number | null;
  usbHide: number | null;
  /** 0 or 1 when the image carries key 11 ("Phone control", always written by current firmware); null for older images (leave unchanged). */
  phoneControl: number | null;
  /** 0 or 1 when the image carries key 12 (the 96 kHz USB toggle); null for older images (leave unchanged). An old key 9 = 3 is not translated here. */
  usbHires: number | null;
  /** The committed USB audio class (1 or 2); null when the image has no key 9. */
  usbClass: number | null;
  effects: BackupEffect[];
  devices: BackupDevice[];
  /** Unknown sections + unknown settings keys + lists with a newer record tail. */
  skippedUnknown: number;
}

function hexAddr(b: Uint8Array): string {
  return Array.from(b, (x) => x.toString(16).toUpperCase().padStart(2, "0")).join(":");
}

const strictUtf8 = new TextDecoder("utf-8", { fatal: true });

/** Decodes and structurally validates an image; throws `BackupDecodeError`. */
export function decodeBackupImage(bytes: Uint8Array): BackupImage {
  if (bytes.length < BACKUP_HEADER_LEN) throw new BackupDecodeError("length", "image shorter than the header");
  for (let i = 0; i < 4; i++) if (bytes[i] !== BACKUP_MAGIC.charCodeAt(i)) throw new BackupDecodeError("badMagic", "not a backup image");
  if (bytes[4] !== BACKUP_PROTO) throw new BackupDecodeError("unsupportedProto", `backup_proto ${bytes[4]} is not supported`);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (view.getUint16(6, true) !== bytes.length) throw new BackupDecodeError("length", "total_len does not match the image length");
  const storedCrc = view.getUint32(8, true);
  const scratch = bytes.slice();
  scratch.fill(0, 8, 12);
  if (crc32(scratch) !== storedCrc) throw new BackupDecodeError("badCrc", "image crc32 mismatch");

  const img: BackupImage = {
    wireLen: bytes.length,
    headerCrc32: storedCrc,
    sourceBoard: boardFromWire(bytes[12]!),
    sourceBoardWire: bytes[12]!,
    sourceLocalAddr: hexAddr(bytes.subarray(14, 20)),
    fwBuild: view.getUint16(22, true),
    display: null,
    cushion: null,
    abrFloor: null,
    npSettings: null,
    brightness: null,
    audioWarnings: null,
    usbHide: null,
    phoneControl: null,
    usbHires: null,
    usbClass: null,
    effects: [],
    devices: [],
    skippedUnknown: 0,
  };

  const sectionCount = bytes[13]!;
  const seen = new Set<number>();
  let pos = BACKUP_HEADER_LEN;
  for (let s = 0; s < sectionCount; s++) {
    if (pos + 4 > bytes.length) throw new BackupDecodeError("malformed", "truncated section header");
    const type = bytes[pos]!;
    const len = view.getUint16(pos + 2, true);
    if (pos + 4 + len > bytes.length) throw new BackupDecodeError("malformed", "section overruns the image");
    const payload = bytes.subarray(pos + 4, pos + 4 + len);
    pos += 4 + len;
    if (type >= SECTION_SETTINGS && type <= SECTION_DEVICES) {
      if (seen.has(type)) throw new BackupDecodeError("duplicateSection", `duplicate section ${type}`);
      seen.add(type);
    }
    switch (type) {
      case SECTION_SETTINGS:
        decodeSettings(payload, img);
        break;
      case SECTION_EFFECTS:
        decodeEffects(payload, img);
        break;
      case SECTION_DEVICES:
        decodeDevices(payload, img);
        break;
      default:
        img.skippedUnknown++;
    }
  }
  if (pos !== bytes.length) throw new BackupDecodeError("malformed", "trailing bytes after the last section");
  return img;
}

/** Key 6: 7+ bytes carry the connected type; 5 or 6 are the old scope forms, migrated like core's `migrate_scope`. */
function decodeScreensaver(value: Uint8Array): { mode: number; connectedMode: number; timeoutS: number } {
  const timeoutS = value[1]! | (value[2]! << 8);
  if (value.length >= 7) return { mode: value[0]!, connectedMode: value[6]!, timeoutS };
  // The scope only ever applied to Aurora (3); out of scope it becomes Dim (2).
  const aurora = value[0] === 3;
  const scope = value[4]!;
  return {
    mode: aurora && scope === 2 ? 2 : value[0]!,
    connectedMode: aurora && scope === 1 ? 2 : value[0]!,
    timeoutS,
  };
}

function decodeSettings(p: Uint8Array, img: BackupImage): void {
  let i = 0;
  while (i < p.length) {
    if (p.length - i < 2) throw new BackupDecodeError("malformed", "truncated settings entry");
    const key = p[i]!;
    const len = p[i + 1]!;
    if (i + 2 + len > p.length) throw new BackupDecodeError("malformed", "settings value overruns the section");
    const value = p.subarray(i + 2, i + 2 + len);
    i += 2 + len;
    switch (key) {
      case KEY_DISPLAY:
        if (value.length < 3) throw new BackupDecodeError("malformed", "display setting too short");
        img.display = { mode: value[0]!, connectedMode: value[0]!, timeoutS: value[1]! | (value[2]! << 8) };
        break;
      case KEY_CUSHION:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty cushion setting");
        img.cushion = value[0]!;
        break;
      case KEY_ABR_FLOOR:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty abr_floor setting");
        img.abrFloor = value[0]!;
        break;
      case KEY_NP_SETTINGS:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty np_settings setting");
        img.npSettings = value[0]!;
        break;
      case KEY_BRIGHTNESS:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty brightness setting");
        img.brightness = value[0]!;
        break;
      case KEY_AUDIO_WARNINGS:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty audio_warnings setting");
        img.audioWarnings = value[0]!;
        break;
      case KEY_USB_HIDE:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty usb_hide setting");
        img.usbHide = value[0]!;
        break;
      case KEY_PHONE_CONTROL:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty phone_control setting");
        img.phoneControl = value[0]!;
        break;
      case KEY_USB_HIRES:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty usb_hires setting");
        img.usbHires = value[0]!;
        break;
      case KEY_BUTTON_MAP:
        if (value.length < 3) throw new BackupDecodeError("malformed", "button map too short");
        break;
      case KEY_USB_CLASS:
        if (value.length < 1) throw new BackupDecodeError("malformed", "empty usb_class setting");
        // A class from newer firmware (3 = Hi-res) is "no change": skipped, never a failure.
        if (value[0] === 1 || value[0] === 2) img.usbClass = value[0];
        else img.skippedUnknown++;
        break;
      case KEY_SCREENSAVER:
        // Wins over key 1 (written first); the bright/speed bytes are not summarised here.
        if (value.length < 5) throw new BackupDecodeError("malformed", "screensaver setting too short");
        img.display = decodeScreensaver(value);
        break;
      default:
        img.skippedUnknown++;
    }
  }
}

function records(p: Uint8Array, known: number, img: BackupImage): Uint8Array[] {
  if (p.length < 2) throw new BackupDecodeError("malformed", "truncated record list");
  const count = p[0]!;
  const recLen = p[1]!;
  if (recLen < known || p.length !== 2 + count * recLen) throw new BackupDecodeError("malformed", "bad record list framing");
  if (recLen > known) img.skippedUnknown++;
  const out: Uint8Array[] = [];
  for (let i = 0; i < count; i++) out.push(p.subarray(2 + i * recLen, 2 + i * recLen + known));
  return out;
}

function decodeEffects(p: Uint8Array, img: BackupImage): void {
  for (const rec of records(p, EFFECT_REC_LEN, img)) {
    img.effects.push({ sourceId: rec[0]! | (rec[1]! << 8), blob: rec.slice(2, 2 + BLOB_LEN) });
  }
}

function decodeDevices(p: Uint8Array, img: BackupImage): void {
  for (const rec of records(p, DEVICE_REC_LEN, img)) {
    const nameLen = rec[6]!;
    if (nameLen > DEVICE_NAME_CAP) throw new BackupDecodeError("malformed", "device name too long");
    let name: string;
    try {
      name = strictUtf8.decode(rec.subarray(7, 7 + nameLen));
    } catch {
      throw new BackupDecodeError("malformed", "device name is not UTF-8");
    }
    const o = 7 + DEVICE_NAME_CAP;
    img.devices.push({
      addr: hexAddr(rec.subarray(0, 6)),
      name,
      mruSeq: (rec[o]! | (rec[o + 1]! << 8) | (rec[o + 2]! << 16) | (rec[o + 3]! << 24)) >>> 0,
      ldacQuality: rec[o + 4]!,
      presetSourceId: rec[o + 5]! | (rec[o + 6]! << 8),
      bondedOnSource: (rec[o + 7]! & 1) !== 0,
      codecId: knownCodecId((rec[o + 7]! >> 1) & 0b111),
    });
  }
}

/** An id this build does not know reads as Automatic (core does the same). */
function knownCodecId(id: number): number {
  return id <= 4 ? id : 0;
}

// --- Display summary -----------------------------------------------------

export interface BackupSummary {
  board: BackupBoard;
  sourceLocalAddr: string;
  fwBuild: number;
  effects: { sourceId: number; name: string }[];
  devices: { name: string; addr: string; effect: string | null; bondedOnSource: boolean }[];
  /** Which settings keys the image carries. Absent ones are left untouched on restore, except
   * `audioWarnings`: its key is written only when On, so absent restores as Off. */
  settings: { display?: { mode: number; connectedMode: number; timeoutS: number }; cushion?: number; abrFloor?: number; npSettings?: number; brightness?: number; audioWarnings?: number; usbHide?: number; phoneControl?: number; usbHires?: number; usbClass?: number };
  skippedUnknown: number;
}

/** What a UI shows before/after a restore: names, not ids. Effect names come from the blob (`decodePresetBlob`). */
export function summariseBackup(img: BackupImage): BackupSummary {
  const effects = img.effects.map((e) => ({ sourceId: e.sourceId, name: decodePresetBlob(e.blob).name }));
  const settings: BackupSummary["settings"] = {};
  if (img.display) settings.display = { ...img.display };
  if (img.cushion !== null) settings.cushion = img.cushion;
  if (img.abrFloor !== null) settings.abrFloor = img.abrFloor;
  if (img.npSettings !== null) settings.npSettings = img.npSettings;
  if (img.brightness !== null) settings.brightness = img.brightness;
  if (img.audioWarnings !== null) settings.audioWarnings = img.audioWarnings;
  if (img.usbHide !== null) settings.usbHide = img.usbHide;
  if (img.phoneControl !== null) settings.phoneControl = img.phoneControl;
  if (img.usbHires !== null) settings.usbHires = img.usbHires;
  if (img.usbClass !== null) settings.usbClass = img.usbClass;
  return {
    board: img.sourceBoard,
    sourceLocalAddr: img.sourceLocalAddr,
    fwBuild: img.fwBuild,
    effects,
    devices: img.devices.map((d) => ({
      name: d.name,
      addr: d.addr,
      effect: d.presetSourceId === 0 ? null : (effects.find((e) => e.sourceId === d.presetSourceId)?.name ?? null),
      bondedOnSource: d.bondedOnSource,
    })),
    settings,
    skippedUnknown: img.skippedUnknown,
  };
}
