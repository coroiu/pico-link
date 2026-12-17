// HOST_OP (0x06) request encoders + GET_OP_STATUS (0x07) reply decoder, per
// ADA DESIGN on pico-link-jyhk.17 (`.planning/design/
// 2026-09-27-iface6-eq-management-protocol.md` section 4) and core's write
// side (bead pico-link-jyhk.19, `core/src/app/host_op.rs`). Every layout
// and ordinal below is cross-checked against `fixtures/host_op/*` by
// `ops.fixture.test.ts` -- `OpError`'s values in particular are core's,
// emitted verbatim into `fixtures/host_op/op-errors.json`
// (`core/src/app/host_op_fixtures.rs`); do not hand-edit them without
// re-running that check.
import { BLOB_LEN } from "./library";
import type { ButtonMap } from "./library";

export const OP_PROTO = 1;

export const HOST_OP_SAVE_EFFECT = 1;
export const HOST_OP_DELETE_EFFECT = 2;
export const HOST_OP_ASSIGN = 3;
export const HOST_OP_PREVIEW = 4;
export const HOST_OP_PREVIEW_END = 5;
export const HOST_OP_PARSE_APO = 6;
// Backup/restore (bead pico-link-vu67.4; `.planning/design/2026-12-06-backup-wire-protocol.md`).
export const HOST_OP_BACKUP_PREPARE = 14;
export const HOST_OP_RESTORE_BEGIN = 15;
export const HOST_OP_RESTORE_CHUNK = 16;
export const HOST_OP_RESTORE_PLAN = 17;
export const HOST_OP_RESTORE_APPLY = 18;
export const HOST_OP_RESTORE_ABORT = 19;
export const HOST_OP_RESTORE_STATUS = 20;
/** Global screen brightness (bead pico-link-3eic). Mirrors core; this page never sends it (screen settings are device-only). */
export const HOST_OP_SET_BRIGHTNESS = 21;
/** Headset microphone on/off (bead pico-link-1q4u.14). */
export const HOST_OP_SET_VOICE_MODE = 22;
export const HOST_OP_SET_DEVICE_CODEC = 23;
/** The hardware button's action per gesture. */
export const HOST_OP_SET_BUTTON_MAP = 24;
/** Settings "Buffer" (`CUSHION_OPTIONS` ids). */
export const HOST_OP_SET_CUSHION_POLICY = 25;
/** Settings "LDAC min", the lowest Adaptive quality (`ABR_FLOOR_OPTIONS` ids). */
export const HOST_OP_SET_ABR_FLOOR = 26;
/** USB audio class switch: starts a trial of the class and reboots the dongle (`USB_CLASS_OPTIONS` ids). 28 and up belong to BLE. */
export const HOST_OP_SET_USB_CLASS = 27;
/** "Allow the next phone": opens the 60 s window in which the next phone that pairs needs no confirm on the dongle. `NotReady` while Phone control is Off. Four phones do not refuse it: approving the next replaces the one used longest ago. */
export const HOST_OP_PHONE_ALLOW = 28;
/** Forgets one bonded phone by slot, or every phone (`PHONE_FORGET_ALL`). `NotFound` for an empty slot. */
export const HOST_OP_PHONE_FORGET = 29;
/** The `PHONE_FORGET` slot value for "every phone". */
export const PHONE_FORGET_ALL = 0xff;
/** "Hide USB audio": remove the sound card from the computer while no headphones are connected. Allowed over BLE; never restarts the dongle. */
export const HOST_OP_SET_USB_HIDE = 30;
/** "Phone control": On lets phones find and pair with the dongle, Off stops advertising and drops the phone link (bonds are kept). Allowed over BLE, where only Off matters; only a cable turns it back on. */
export const HOST_OP_SET_PHONE_CONTROL = 31;
/**
 * "96 kHz USB audio": starts a trial of the toggle (composed with any pending class trial) and reboots the dongle.
 * Allowed over BLE under op 27's 60 s uptime rule. Not in `op_mask` (a u32); offered iff GET_INFO `usbHires.supported`.
 * TODO(f1rf.16.5 / H4): the card does not send it yet.
 */
export const HOST_OP_SET_USB_HIRES = 32;
export const USB_CLASS_OPTIONS = [
  { id: 1, name: "UAC1" },
  { id: 2, name: "UAC2" },
] as const;
export const CUSHION_OPTIONS = [
  { id: 1, name: "Low latency" },
  { id: 2, name: "Stable" },
] as const;
export const ABR_FLOOR_OPTIONS = [
  { id: 1, name: "330 kbps" },
  { id: 2, name: "246 kbps" },
  { id: 3, name: "198 kbps" },
] as const;
/** Codec ids in the automatic preference order, with the dongle's own names. */
export const CODECS = [
  { id: 2, name: "LDAC" },
  { id: 4, name: "aptX HD" },
  { id: 3, name: "aptX" },
  { id: 1, name: "SBC" },
] as const;
/** Largest data block one RESTORE_CHUNK may carry (the 1 KB mailbox minus the 6 B header+offset). */
export const RESTORE_CHUNK_MAX = 1000;

/**
 * Ops 7..13 -- design section 13.3's device-management table
 * (`core/src/app/host_op_radio.rs`). Each is gated by its own `op_mask` bit;
 * op 13 (`CONNECT_CANCEL`) may be absent where 7..12 are present.
 */
export const HOST_OP_SCAN_START = 7;
export const HOST_OP_SCAN_STOP = 8;
export const HOST_OP_CONNECT = 9;
export const HOST_OP_DISCONNECT = 10;
export const HOST_OP_FORGET = 11;
export const HOST_OP_SET_DEVICE_QUALITY = 12;
export const HOST_OP_CONNECT_CANCEL = 13;

const FLAG_PREVIEW_BYPASS = 1 << 0;

const REQ_HEADER_LEN = 4; // op_proto, op, seq, flags

function parseAddr(addr: string): Uint8Array {
  return new Uint8Array(addr.split(":").map((h) => parseInt(h, 16)));
}

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8");

function writeReqHeader(out: Uint8Array, op: number, seq: number, flags: number): void {
  out[0] = OP_PROTO;
  out[1] = op;
  out[2] = seq;
  out[3] = flags;
}

/** `id: 0` means create. `blob` must be exactly `BLOB_LEN` (80) bytes -- see `encodePresetBlob` in `library.ts`. */
export function encodeSaveEffectRequest(seq: number, id: number, baseSeq: number, blob: Uint8Array): Uint8Array {
  if (blob.length !== BLOB_LEN) throw new RangeError(`SAVE_EFFECT blob must be ${BLOB_LEN} bytes, got ${blob.length}`);
  const out = new Uint8Array(REQ_HEADER_LEN + 4 + BLOB_LEN);
  const view = new DataView(out.buffer);
  writeReqHeader(out, HOST_OP_SAVE_EFFECT, seq, 0);
  view.setUint16(4, id, true);
  view.setUint16(6, baseSeq, true);
  out.set(blob, 8);
  return out;
}

export function encodeDeleteEffectRequest(seq: number, id: number, baseSeq: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 4);
  const view = new DataView(out.buffer);
  writeReqHeader(out, HOST_OP_DELETE_EFFECT, seq, 0);
  view.setUint16(4, id, true);
  view.setUint16(6, baseSeq, true);
  return out;
}

/** `effectId: 0` means Off. */
export function encodeAssignRequest(seq: number, addr: string, effectId: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 8);
  const view = new DataView(out.buffer);
  writeReqHeader(out, HOST_OP_ASSIGN, seq, 0);
  out.set(parseAddr(addr), 4);
  view.setUint16(10, effectId, true);
  return out;
}

/** `effectId: 0` means an unsaved draft. `blob` must be exactly `BLOB_LEN` bytes. */
export function encodePreviewRequest(seq: number, effectId: number, blob: Uint8Array, bypass: boolean): Uint8Array {
  if (blob.length !== BLOB_LEN) throw new RangeError(`PREVIEW blob must be ${BLOB_LEN} bytes, got ${blob.length}`);
  const out = new Uint8Array(REQ_HEADER_LEN + 2 + BLOB_LEN);
  const view = new DataView(out.buffer);
  writeReqHeader(out, HOST_OP_PREVIEW, seq, bypass ? FLAG_PREVIEW_BYPASS : 0);
  view.setUint16(4, effectId, true);
  out.set(blob, 6);
  return out;
}

export function encodePreviewEndRequest(seq: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN);
  writeReqHeader(out, HOST_OP_PREVIEW_END, seq, 0);
  return out;
}

/** Body `single, double, hold` (action ids, `library.ts`'s `ButtonMap`). */
export function encodeSetButtonMapRequest(seq: number, map: ButtonMap): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 3);
  writeReqHeader(out, HOST_OP_SET_BUTTON_MAP, seq, 0);
  out.set([map.single, map.double, map.hold], REQ_HEADER_LEN);
  return out;
}

export function encodeSetCushionPolicyRequest(seq: number, policy: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_SET_CUSHION_POLICY, seq, 0);
  out[REQ_HEADER_LEN] = policy;
  return out;
}

export function encodeSetAbrFloorRequest(seq: number, floor: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_SET_ABR_FLOOR, seq, 0);
  out[REQ_HEADER_LEN] = floor;
  return out;
}

export function encodeSetUsbClassRequest(seq: number, usbClass: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_SET_USB_CLASS, seq, 0);
  out[REQ_HEADER_LEN] = usbClass;
  return out;
}

/** `codecId: 0` means Automatic. */
export function encodeSetDeviceCodecRequest(seq: number, addr: string, codecId: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 7);
  writeReqHeader(out, HOST_OP_SET_DEVICE_CODEC, seq, 0);
  out.set(parseAddr(addr), REQ_HEADER_LEN);
  out[REQ_HEADER_LEN + 6] = codecId;
  return out;
}

/** Sets a state, never toggles. */
export function encodeSetUsbHideRequest(seq: number, on: boolean): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_SET_USB_HIDE, seq, 0);
  out[REQ_HEADER_LEN] = on ? 1 : 0;
  return out;
}

/** Opens the 60 s window (no body). */
export function encodePhoneAllowRequest(seq: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN);
  writeReqHeader(out, HOST_OP_PHONE_ALLOW, seq, 0);
  return out;
}

/** `slot` is a bonded phone's slot from the library tail; `PHONE_FORGET_ALL` forgets every phone. */
export function encodePhoneForgetRequest(seq: number, slot: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_PHONE_FORGET, seq, 0);
  out[REQ_HEADER_LEN] = slot;
  return out;
}

/** Sets a state, never toggles. */
export function encodeSetUsbHiresRequest(seq: number, on: boolean): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_SET_USB_HIRES, seq, 0);
  out[REQ_HEADER_LEN] = on ? 1 : 0;
  return out;
}

/** Sets a state, never toggles. */
export function encodeSetPhoneControlRequest(seq: number, on: boolean): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_SET_PHONE_CONTROL, seq, 0);
  out[REQ_HEADER_LEN] = on ? 1 : 0;
  return out;
}

/** Sets a state, never toggles. */
export function encodeSetVoiceModeRequest(seq: number, on: boolean): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 1);
  writeReqHeader(out, HOST_OP_SET_VOICE_MODE, seq, 0);
  out[REQ_HEADER_LEN] = on ? 1 : 0;
  return out;
}

/** `name` and `apoText` are both encoded as UTF-8; total request size is `5 + name.length + apoText.length` in bytes -- see design section 5's ~1000 B practical limit on `apoText`. */
export function encodeParseApoRequest(seq: number, name: string, apoText: string): Uint8Array {
  const nameBytes = utf8Encoder.encode(name);
  const textBytes = utf8Encoder.encode(apoText);
  if (nameBytes.length > 255) throw new RangeError("PARSE_APO name must fit a u8 length prefix");
  const out = new Uint8Array(REQ_HEADER_LEN + 1 + nameBytes.length + textBytes.length);
  writeReqHeader(out, HOST_OP_PARSE_APO, seq, 0);
  out[4] = nameBytes.length;
  out.set(nameBytes, 5);
  out.set(textBytes, 5 + nameBytes.length);
  return out;
}

export function encodeScanStartRequest(seq: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN);
  writeReqHeader(out, HOST_OP_SCAN_START, seq, 0);
  return out;
}

export function encodeScanStopRequest(seq: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN);
  writeReqHeader(out, HOST_OP_SCAN_STOP, seq, 0);
  return out;
}

/** `addr` resolved by core against `paired`/the scan list -- design sec 13.3's `CONNECT` semantics. Result payload (`OpStatus.effectId`) carries `attempt_seq`. */
export function encodeConnectRequest(seq: number, addr: string): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 6);
  writeReqHeader(out, HOST_OP_CONNECT, seq, 0);
  out.set(parseAddr(addr), REQ_HEADER_LEN);
  return out;
}

/** `addr` is an intent guard only -- design sec 13.3: core rejects `NOT_CONNECTED` unless it equals `connected_addr`. */
export function encodeDisconnectRequest(seq: number, addr: string): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 6);
  writeReqHeader(out, HOST_OP_DISCONNECT, seq, 0);
  out.set(parseAddr(addr), REQ_HEADER_LEN);
  return out;
}

export function encodeForgetRequest(seq: number, addr: string): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 6);
  writeReqHeader(out, HOST_OP_FORGET, seq, 0);
  out.set(parseAddr(addr), REQ_HEADER_LEN);
  return out;
}

/** `ldacQuality`: 1..3, `4` = Adaptive -- design sec 13.3. `0` ("never chosen") is a stored-only value; a host can never request it (rejected `INVALID_REQUEST`). */
export function encodeSetDeviceQualityRequest(seq: number, addr: string, ldacQuality: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 7);
  writeReqHeader(out, HOST_OP_SET_DEVICE_QUALITY, seq, 0);
  out.set(parseAddr(addr), REQ_HEADER_LEN);
  out[REQ_HEADER_LEN + 6] = ldacQuality;
  return out;
}

/** Cancels a host-started connect attempt to `addr` (core: a no-op if there is none, `DEVICE_BUSY` if the dongle owns it). */
export function encodeConnectCancelRequest(seq: number, addr: string): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 6);
  writeReqHeader(out, HOST_OP_CONNECT_CANCEL, seq, 0);
  out.set(parseAddr(addr), REQ_HEADER_LEN);
  return out;
}

// --- GET_OP_STATUS (0x07) -------------------------------------------------

export type OpStatusState = "none" | "done" | "rejected";

/**
 * `core::app::host_op::OpError`'s ordinals verbatim -- design section 4:
 * "Error enum lives in core and is emitted to fixtures/ as constants".
 * Cross-checked byte-for-byte against `fixtures/host_op/op-errors.json`
 * (`core/src/app/host_op_fixtures.rs`) by `ops.fixture.test.ts`; a
 * renumbering in core fails that test rather than silently drifting here
 * the way this table once did (bead pico-link-jyhk.22 review finding).
 */
export const OpError = {
  None: 0,
  InvalidRequest: 1,
  UnknownOp: 2,
  NotReady: 3,
  StoreFull: 4,
  NotFound: 5,
  Conflict: 6,
  EditorOpen: 7,
  NameTaken: 8,
  NameInvalid: 9,
  BlobVersion: 10,
  BandCount: 11,
  ReservedBandKind: 12,
  GainRange: 13,
  FreqRange: 14,
  QRange: 15,
  PreampRange: 16,
  UnknownDevice: 17,
  ParseError: 18,
  ApoTooLarge: 19,
  DeviceBusy: 20,
  RadioBusy: 21,
  NotConnected: 22,
  PairedFull: 23,
  NoSession: 24,
} as const;

export type OpError = (typeof OpError)[keyof typeof OpError];

const STATUS_HEADER_LEN = 21;

function stateFromWire(state: number): OpStatusState {
  switch (state) {
    case 1:
      return "done";
    case 2:
      return "rejected";
    default:
      return "none";
  }
}

export interface OpStatus {
  opProto: number;
  seq: number;
  op: number;
  state: OpStatusState;
  error: OpError;
  effectId: number;
  libraryRev: number;
  persistedSeq: number;
  line: number;
  band: number;
  value: number;
  payload: Uint8Array;
}

/**
 * Decodes a `GET_OP_STATUS` (0x07) reply (design section 4's ~101 B
 * layout). Returns `null` if `bytes` is shorter than the fixed header or
 * shorter than the header plus its own declared `payload_len` -- same
 * "bail on malformed/short" discipline as `decodeLibrarySnapshot`/
 * `decodeHomeSnapshot`.
 */
export function decodeOpStatus(bytes: ArrayBuffer | Uint8Array): OpStatus | null {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (u8.byteLength < STATUS_HEADER_LEN) return null;
  const view = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);

  const opProto = view.getUint8(0);
  const seq = view.getUint8(1);
  const op = view.getUint8(2);
  const state = stateFromWire(view.getUint8(3));
  const error = view.getUint8(4) as OpError;
  const effectId = view.getUint16(6, true);
  const libraryRev = view.getUint16(8, true);
  const persistedSeq = view.getUint16(10, true);
  const line = view.getUint16(12, true);
  const band = view.getUint16(14, true);
  const value = view.getFloat32(16, true);
  const payloadLen = view.getUint8(20);

  if (u8.byteLength < STATUS_HEADER_LEN + payloadLen) return null;
  const payload = u8.slice(STATUS_HEADER_LEN, STATUS_HEADER_LEN + payloadLen);

  return { opProto, seq, op, state, error, effectId, libraryRev, persistedSeq, line, band, value, payload };
}

/** `PARSE_APO`'s result payload: `blob[80], u16 collides_with, u8 copy_name_len, copy_name[16]` (design section 4). */
export interface ParseApoResult {
  blob: Uint8Array;
  /** `0` = no same-name collision. */
  collidesWith: number;
  copyName: string;
}

/** Test/`FakeTransport` helper: the inverse of `decodeOpStatus` -- encodes a device's `GET_OP_STATUS` reply. */
export function encodeOpStatusForTest(status: Omit<OpStatus, "opProto">): Uint8Array {
  const out = new Uint8Array(STATUS_HEADER_LEN + status.payload.length);
  const view = new DataView(out.buffer);
  out[0] = OP_PROTO;
  out[1] = status.seq;
  out[2] = status.op;
  out[3] = status.state === "done" ? 1 : status.state === "rejected" ? 2 : 0;
  out[4] = status.error;
  view.setUint16(6, status.effectId, true);
  view.setUint16(8, status.libraryRev, true);
  view.setUint16(10, status.persistedSeq, true);
  view.setUint16(12, status.line, true);
  view.setUint16(14, status.band, true);
  view.setFloat32(16, status.value, true);
  out[20] = status.payload.length;
  out.set(status.payload, STATUS_HEADER_LEN);
  return out;
}

export function decodeParseApoResult(payload: Uint8Array): ParseApoResult | null {
  const MIN_LEN = BLOB_LEN + 2 + 1;
  if (payload.length < MIN_LEN) return null;
  const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
  const blob = payload.slice(0, BLOB_LEN);
  const collidesWith = view.getUint16(BLOB_LEN, true);
  const copyNameLenOff = BLOB_LEN + 2;
  const copyNameLen = Math.min(view.getUint8(copyNameLenOff), 16);
  const copyName = utf8Decoder.decode(payload.subarray(copyNameLenOff + 1, copyNameLenOff + 1 + copyNameLen));
  return { blob, collidesWith, copyName };
}

/** Test/`FakeTransport` helper: the inverse of `decodeParseApoResult`. */
export function encodeParseApoResultForTest(result: ParseApoResult): Uint8Array {
  const out = new Uint8Array(BLOB_LEN + 2 + 1 + 16);
  out.set(result.blob, 0);
  new DataView(out.buffer).setUint16(BLOB_LEN, result.collidesWith, true);
  const copyNameLenOff = BLOB_LEN + 2;
  const copyName = utf8Encoder.encode(result.copyName).slice(0, 16);
  out[copyNameLenOff] = copyName.length;
  out.set(copyName, copyNameLenOff + 1);
  return out;
}

// --- Backup/restore (ops 14-20) ----------------------------------------------

function emptyRequest(op: number, seq: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN);
  writeReqHeader(out, op, seq, 0);
  return out;
}

export function encodeBackupPrepareRequest(seq: number): Uint8Array {
  return emptyRequest(HOST_OP_BACKUP_PREPARE, seq);
}

/** `totalLen` 1..=4096; `crc32` is the IEEE CRC of the whole staged image. */
export function encodeRestoreBeginRequest(seq: number, totalLen: number, crc32: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 6);
  const view = new DataView(out.buffer);
  writeReqHeader(out, HOST_OP_RESTORE_BEGIN, seq, 0);
  view.setUint16(4, totalLen, true);
  view.setUint32(6, crc32 >>> 0, true);
  return out;
}

export function encodeRestoreChunkRequest(seq: number, offset: number, data: Uint8Array): Uint8Array {
  if (data.length < 1 || data.length > RESTORE_CHUNK_MAX) throw new RangeError(`RESTORE_CHUNK data must be 1..=${RESTORE_CHUNK_MAX} bytes, got ${data.length}`);
  const out = new Uint8Array(REQ_HEADER_LEN + 2 + data.length);
  writeReqHeader(out, HOST_OP_RESTORE_CHUNK, seq, 0);
  new DataView(out.buffer).setUint16(4, offset, true);
  out.set(data, 6);
  return out;
}

export function encodeRestorePlanRequest(seq: number): Uint8Array {
  return emptyRequest(HOST_OP_RESTORE_PLAN, seq);
}

export function encodeRestoreApplyRequest(seq: number, planToken: number): Uint8Array {
  const out = new Uint8Array(REQ_HEADER_LEN + 2);
  writeReqHeader(out, HOST_OP_RESTORE_APPLY, seq, 0);
  new DataView(out.buffer).setUint16(4, planToken, true);
  return out;
}

export function encodeRestoreAbortRequest(seq: number): Uint8Array {
  return emptyRequest(HOST_OP_RESTORE_ABORT, seq);
}

export function encodeRestoreStatusRequest(seq: number): Uint8Array {
  return emptyRequest(HOST_OP_RESTORE_STATUS, seq);
}

/** BACKUP_PREPARE result payload: `u16 len, u32 crc32, u16 backup_seq`. */
export interface BackupPrepareResult {
  len: number;
  /** IEEE CRC32 of the whole image (not the header's zeroed-field crc). */
  crc32: number;
  backupSeq: number;
}

export function decodeBackupPrepareResult(payload: Uint8Array): BackupPrepareResult | null {
  if (payload.length < 8) return null;
  const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
  return { len: view.getUint16(0, true), crc32: view.getUint32(2, true), backupSeq: view.getUint16(6, true) };
}

/** Per image device, in image order: how restore will treat it. */
export type DeviceDecision = "newKeyless" | "updateBonded" | "updateKeyless";

/** RESTORE_PLAN result payload (13..19 B). */
export interface RestorePlan {
  settingsChanged: number;
  effectsCreate: number;
  effectsOverwrite: number;
  devicesNew: number;
  devicesUpdate: number;
  devicesNeedPairing: number;
  skippedUnknown: number;
  storeFull: number;
  deviceDecisions: DeviceDecision[];
  planToken: number;
}

export function decodeRestorePlan(payload: Uint8Array): RestorePlan | null {
  if (payload.length < 9) return null;
  const deviceCount = payload[8]!;
  if (payload.length < 9 + deviceCount + 2) return null;
  const deviceDecisions: DeviceDecision[] = [];
  for (let i = 0; i < deviceCount; i++) {
    switch (payload[9 + i]) {
      case 1:
        deviceDecisions.push("newKeyless");
        break;
      case 2:
        deviceDecisions.push("updateBonded");
        break;
      case 3:
        deviceDecisions.push("updateKeyless");
        break;
      default:
        return null;
    }
  }
  const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
  return {
    settingsChanged: payload[0]!,
    effectsCreate: payload[1]!,
    effectsOverwrite: payload[2]!,
    devicesNew: payload[3]!,
    devicesUpdate: payload[4]!,
    devicesNeedPairing: payload[5]!,
    skippedUnknown: payload[6]!,
    storeFull: payload[7]!,
    deviceDecisions,
    planToken: view.getUint16(9 + deviceCount, true),
  };
}

/** STORE_FULL (error 4) payload on RESTORE_PLAN: how many to delete / forget before retrying. */
export interface StoreFullCounts {
  effectsOver: number;
  devicesOver: number;
}

export function decodeStoreFullCounts(payload: Uint8Array): StoreFullCounts | null {
  if (payload.length < 2) return null;
  return { effectsOver: payload[0]!, devicesOver: payload[1]! };
}

export type RestoreState = "idle" | "receiving" | "planned" | "applying" | "complete";

/** RESTORE_STATUS result payload: `u8 state, done, total, failed, failed_kind, failed_index`. */
export interface RestoreStatus {
  state: RestoreState;
  done: number;
  total: number;
  failed: number;
  /** `1` effect, `2` device, `0` none. */
  failedKind: "none" | "effect" | "device";
  /** Image index of the FIRST failure. */
  failedIndex: number;
}

const RESTORE_STATES: RestoreState[] = ["idle", "receiving", "planned", "applying", "complete"];

export function decodeRestoreStatus(payload: Uint8Array): RestoreStatus | null {
  if (payload.length < 6) return null;
  const state = RESTORE_STATES[payload[0]!];
  if (!state) return null;
  const kind = payload[4] === 1 ? "effect" : payload[4] === 2 ? "device" : "none";
  return { state, done: payload[1]!, total: payload[2]!, failed: payload[3]!, failedKind: kind, failedIndex: payload[5]! };
}
