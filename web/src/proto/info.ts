// GET_INFO (0x04) decoder. Mirrors `pl_cfg_info_wire_t`
// (firmware/src/usb_config_itf.h:199-207) -- this struct has no Rust
// owner (that file's comment), so this is a hand-written fixture-backed
// mirror per FERN DESIGN section 5's "GET_INFO has no Rust owner" note.
//
// v1 layout (packed, little-endian, `INFO_WIRE_LEN` = 41 B):
//   0..1  info_ver       (u8)
//   1..2  import_proto   (u8)
//   2..3  status_ver     (u8)
//   3..4  telemetry_proto(u8)
//   4..8  telemetry_page_mask (u32)
//   8..9  version_len    (u8)
//   9..41 version        ([u8; 32], zero-padded past version_len)
//
// v2 appends (ADA DESIGN on pico-link-jyhk.17, `.planning/design/
// 2026-09-27-iface6-eq-management-protocol.md` section 8), `INFO_WIRE_LEN_V2`
// = 51 B total:
//   41..42 lib_proto      (u8, `1`)
//   42..43 op_proto       (u8, `1`)
//   43..45 mailbox_len    (u16, `1024`)
//   45..49 op_mask        (u32, bit N = HOST_OP `N` implemented)
//   49..51 library_max_len(u16)
//
// FIRMWARE STATUS: v2 has not landed on either side yet -- neither C
// (usb_config_itf.c, that design's task 4) nor a fixture generator (info-v1
// is hand-written; there's no Rust owner to emit info-v2 either). This
// decoder is coded directly from the design doc; `info.test.ts`'s v2 tests
// are marked "(design-derived)". Callers MUST check `infoVer >= 2` before
// trusting any v2 field (a v1 device never sets them; `decodeDeviceInfo`
// leaves them `undefined` on a payload shorter than `INFO_WIRE_LEN_V2`).
export const INFO_WIRE_LEN = 41;
export const INFO_WIRE_LEN_V2 = 51;
// info_ver 3 appends backup_max_len (51..53, unread here); info_ver 4 appends:
//   53..54 features       (u8, bit 0 = the board has a headset microphone)
export const INFO_WIRE_LEN_V4 = 54;
// info_ver 5 appends radio_proto (54..55) and radio_max_len (55..57), unread here; info_ver 6 appends the
// USB audio class state:
//   57..58 usb_class_active     (u8, 1 UAC1 / 2 UAC2: the class this boot enumerated as)
//   58..59 usb_class_committed  (u8, the class kept across reboots)
//   59..60 usb_class_trial      (u8, 0 = none, else the class being tried)
//   60..61 usb_class_last_result(u8, 0 none, 1 committed, 2 reverted; one-shot, cleared once read)
//   61..62 usb_modes_supported  (u8 bitmask, bit N = this firmware accepts class value N; UAC1|UAC2 = 0x06.
//                                Appended to v6 before v6 shipped, so a 61 byte v6 reply exists only on dev builds)
export const INFO_WIRE_LEN_V6_BASE = 61;
export const INFO_WIRE_LEN_V6 = 62;
// info_ver 8 (bead pico-link-l9py.3) is one linear 99-byte layout that every build emits (zeros where a field does
// not apply); bytes 0..61 are unchanged and these follow:
//   62 transport (u8, 0 USB / 1 BLE)    63 ble_proto (0 = BLE not built)    64 phone_max (0 = BLE not built)
//   65 esp_state (u8, 0 no ESP32 on this board / 1 still reading / 2 version valid / 3 not reported; 4,5 reserved)
//   66 esp_version_len (u8, 0..31, 0 unless state 2)    67..98 esp_version (ASCII, zero padded)
// v6 and v7 never shipped (v0.18.0 speaks v5) but their prefixes decode identically.
export const INFO_WIRE_LEN_V8 = 99;
// info_ver 9 (bead pico-link-dag6.6) appends one byte:
//   99 usb_hide (u8; bit 0 = "Hide USB audio" is On, bit 1 = the hidden USB personality is being presented now)
export const INFO_WIRE_LEN_V9 = 100;
// info_ver 10 (bead pico-link-f1rf.6) appends one byte:
//   100 usb_class_last_trial (u8; the class whose trial last reverted: 1/2/3, 0 = unknown; non-zero only while last_result is 2)
export const INFO_WIRE_LEN_V10 = 101;
// info_ver 11 (bead pico-link-l838.22.4) appends one byte:
//   101 phone_control (u8; bit 0 = "Phone control" is On, bit 1 = a phone request is waiting for a person at the dongle; 0 without BLE)
export const INFO_WIRE_LEN_V11 = 102;
// info_ver 12 (bead pico-link-f1rf.16.8) appends one byte:
//   102 usb_hires (u8; the 96 kHz USB toggle: bit 0 supported, 1 on (committed), 2 offered this boot, 3 change pending, 4 the last revert was the 96 kHz change; 0 on an image without it)
export const INFO_WIRE_LEN_V12 = 103;
/** `usb_modes_supported` of a v6 reply without the byte: UAC1 and UAC2, the only classes that firmware had. */
export const USB_MODES_LEGACY = (1 << 1) | (1 << 2);
export const INFO_FEATURE_VOICE = 1 << 0;
/** The board has an ESP32 controller that the firmware can reboot into its updater mode for (custom board). */
export const INFO_FEATURE_ESP_UPDATER = 1 << 1;
/** The board has one configurable hardware button: `SET_BUTTON_MAP` and the GET_LIBRARY button-map tail. */
export const INFO_FEATURE_HW_BUTTON = 1 << 2;
/** The board has no screen: the headless Raspberry Pi Pico 2 W. */
export const INFO_FEATURE_HEADLESS = 1 << 3;

/**
 * What GET_INFO says about the board's identity. There is no board id on the wire; the evidence is `features`
 * (info_ver 4, firmware v0.8.0+) and, for one case, the version:
 * - HEADLESS: the Pico 2 W.
 * - ESP_UPDATER (v0.10.0+): the custom board.
 * - VOICE without ESP_UPDATER: the custom board on v0.8/v0.9; on v0.16.0+ the CYW43 boards set VOICE too.
 * - otherwise a CYW43 board with a screen (Pimoroni); no features word (before v0.8.0) = unknown.
 */
export type BoardKind = "custom" | "other" | "pico2w" | "unknown";
export function boardKindFromFeatures(features: number | undefined, version?: string): BoardKind {
  if (features === undefined) return "unknown";
  if ((features & INFO_FEATURE_HEADLESS) !== 0) return "pico2w";
  if ((features & INFO_FEATURE_ESP_UPDATER) !== 0) return "custom";
  if ((features & INFO_FEATURE_VOICE) !== 0 && /^v0\.[89]\./.test((version ?? "").trim())) return "custom";
  return "other";
}

/** The v2 op_mask's bit-per-HOST_OP contract (design section 8: "bit N = op N"). */
export function opMaskSupports(opMask: number, op: number): boolean {
  return (opMask & (1 << op)) !== 0;
}

export interface UsbClassInfo {
  active: number;
  committed: number;
  trial: number;
  /** 0 none, 1 committed, 2 reverted. */
  lastResult: number;
  /** The class whose trial last reverted (1/2/3), 0 unknown; `undefined` before info_ver 10 or on a reply shorter than `INFO_WIRE_LEN_V10`. */
  lastTrial?: number;
}

export interface DeviceInfoV2Fields {
  libProto: number;
  opProto: number;
  mailboxLen: number;
  opMask: number;
  libraryMaxLen: number;
}

export interface BleInfo {
  /** 0 USB, 1 BLE: the transport this reply travelled on. */
  transport: number;
  /** BLE framing version; 0 = BLE not built into this firmware. */
  bleProto: number;
  /** Phone slot count; 0 = BLE not built. */
  phoneMax: number;
}

/** The ESP32 controller version as the firmware read it from the chip's boot log. */
export interface EspInfo {
  /** 0 no ESP32 on this board, 1 still reading, 2 version valid, 3 not reported. Any other wire value (including the reserved 4, 5) is surfaced as 3. */
  state: number;
  /** Empty unless `state` is 2. */
  version: string;
}

/** The "Hide USB audio" setting (info_ver 9): `enabled` is the saved setting, `hidden` is whether the sound card is hidden right now. */
export interface UsbHideInfo {
  enabled: boolean;
  hidden: boolean;
}

/** The "Phone control" setting (info_ver 11): `enabled` is the saved setting, `confirmPending` is whether a phone is asking to pair right now. */
export interface PhoneControlInfo {
  enabled: boolean;
  confirmPending: boolean;
}

/**
 * The 96 kHz USB toggle (info_ver 12). TODO(f1rf.16.5 / H4): the web card does not use it yet; this is
 * only the decode, so a v12 reply parses and the state is available to H4.
 */
export interface UsbHiresInfo {
  supported: boolean;
  on: boolean;
  offered: boolean;
  pending: boolean;
  lastRevert: boolean;
}

export interface DeviceInfo {
  infoVer: number;
  importProto: number;
  statusVer: number;
  telemetryProto: number;
  telemetryPageMask: number;
  version: string;
  /** `undefined` on a pre-v2 (41-byte) reply -- design section 8: "info_ver 1 -> Home only". */
  v2: DeviceInfoV2Fields | undefined;
  /** `undefined` before info_ver 4. */
  features?: number;
  /** `undefined` before info_ver 6. */
  usbClass?: UsbClassInfo;
  /** Bitmask of accepted USB class values (bit N = class N); `undefined` before info_ver 6 or on a reply that stops before the byte (read as `USB_MODES_LEGACY`). A class is offered only when its bit is set, e.g. Hi-res (3) needs bit 3. */
  usbModesSupported?: number;
  /** `undefined` before info_ver 8 or on a reply shorter than `INFO_WIRE_LEN_V8`. */
  ble?: BleInfo;
  /** `undefined` before info_ver 8 or on a reply shorter than `INFO_WIRE_LEN_V8`. */
  esp?: EspInfo;
  /** `undefined` before info_ver 9 or on a reply shorter than `INFO_WIRE_LEN_V9`. */
  usbHide?: UsbHideInfo;
  /** `undefined` before info_ver 11 or on a reply shorter than `INFO_WIRE_LEN_V11`. */
  phoneControl?: PhoneControlInfo;
  /** `undefined` before info_ver 12 or on a reply shorter than `INFO_WIRE_LEN_V12`. */
  usbHires?: UsbHiresInfo;
}

/** True when the device accepts USB class `id`. Older replies without the byte accept UAC1 and UAC2 only. */
export function usbModeSupported(info: DeviceInfo, id: number): boolean {
  return id >= 0 && id < 8 && ((info.usbModesSupported ?? USB_MODES_LEGACY) & (1 << id)) !== 0;
}

const utf8Decoder = new TextDecoder("utf-8");

function decodeV8Tail(u8: Uint8Array, view: DataView): { ble: BleInfo; esp: EspInfo } {
  const rawState = view.getUint8(65);
  const state = rawState <= 3 ? rawState : 3;
  const len = Math.min(view.getUint8(66), 31);
  const version = state === 2 ? utf8Decoder.decode(new Uint8Array(u8.buffer, u8.byteOffset + 67, len)) : "";
  return {
    ble: { transport: view.getUint8(62), bleProto: view.getUint8(63), phoneMax: view.getUint8(64) },
    esp: { state, version },
  };
}

export function decodeDeviceInfo(bytes: ArrayBuffer | Uint8Array): DeviceInfo | null {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (u8.byteLength < INFO_WIRE_LEN) {
    return null;
  }
  const view = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
  const versionLen = Math.min(view.getUint8(8), 32);
  const version = utf8Decoder.decode(new Uint8Array(u8.buffer, u8.byteOffset + 9, versionLen));

  let v2: DeviceInfoV2Fields | undefined;
  if (u8.byteLength >= INFO_WIRE_LEN_V2) {
    v2 = {
      libProto: view.getUint8(41),
      opProto: view.getUint8(42),
      mailboxLen: view.getUint16(43, true),
      opMask: view.getUint32(45, true),
      libraryMaxLen: view.getUint16(49, true),
    };
  }

  return {
    infoVer: view.getUint8(0),
    importProto: view.getUint8(1),
    statusVer: view.getUint8(2),
    telemetryProto: view.getUint8(3),
    telemetryPageMask: view.getUint32(4, true),
    version,
    v2,
    ...(u8.byteLength >= INFO_WIRE_LEN_V4 ? { features: view.getUint8(53) } : {}),
    ...(view.getUint8(0) >= 6 && u8.byteLength >= INFO_WIRE_LEN_V6_BASE
      ? {
          usbClass: {
            active: view.getUint8(57),
            committed: view.getUint8(58),
            trial: view.getUint8(59),
            lastResult: view.getUint8(60),
            ...(view.getUint8(0) >= 10 && u8.byteLength >= INFO_WIRE_LEN_V10 ? { lastTrial: view.getUint8(100) } : {}),
          },
        }
      : {}),
    ...(view.getUint8(0) >= 6 && u8.byteLength >= INFO_WIRE_LEN_V6 ? { usbModesSupported: view.getUint8(61) } : {}),
    ...(view.getUint8(0) >= 8 && u8.byteLength >= INFO_WIRE_LEN_V8 ? decodeV8Tail(u8, view) : {}),
    ...(view.getUint8(0) >= 12 && u8.byteLength >= INFO_WIRE_LEN_V12 ? { usbHires: decodeUsbHires(view.getUint8(102)) } : {}),
    ...(view.getUint8(0) >= 11 && u8.byteLength >= INFO_WIRE_LEN_V11 ? { phoneControl: { enabled: (view.getUint8(101) & 1) !== 0, confirmPending: (view.getUint8(101) & 2) !== 0 } } : {}),
    ...(view.getUint8(0) >= 9 && u8.byteLength >= INFO_WIRE_LEN_V9 ? { usbHide: { enabled: (view.getUint8(99) & 1) !== 0, hidden: (view.getUint8(99) & 2) !== 0 } } : {}),
  };
}

/** `DeviceInfo` with `v2` optional -- what a caller builds (`FakeTransport`'s options, test fixtures) before `encodeDeviceInfoForTest` fills in the "not present" case as a shorter wire length rather than an explicit `undefined` field. */
export type DeviceInfoInput = Omit<DeviceInfo, "v2"> & { v2?: DeviceInfoV2Fields };

/** Test helper: the inverse of `decodeDeviceInfo`, for `FakeTransport`. Omitting `v2` produces a v1-length (41-byte) reply. */
export function encodeDeviceInfoForTest(input: DeviceInfoInput): Uint8Array {
  const wireLen = input.v2 && input.usbHires ? INFO_WIRE_LEN_V12 : input.v2 && input.phoneControl ? INFO_WIRE_LEN_V11 : input.v2 && input.usbClass?.lastTrial !== undefined ? INFO_WIRE_LEN_V10 : input.v2 && input.usbHide ? INFO_WIRE_LEN_V9 : input.v2 && (input.esp || input.ble) ? INFO_WIRE_LEN_V8 : !input.v2 ? INFO_WIRE_LEN : input.usbClass ? (input.usbModesSupported !== undefined ? INFO_WIRE_LEN_V6 : INFO_WIRE_LEN_V6_BASE) : input.features === undefined ? INFO_WIRE_LEN_V2 : INFO_WIRE_LEN_V4;
  const u8 = new Uint8Array(wireLen);
  const view = new DataView(u8.buffer);
  view.setUint8(0, input.infoVer);
  view.setUint8(1, input.importProto);
  view.setUint8(2, input.statusVer);
  view.setUint8(3, input.telemetryProto);
  view.setUint32(4, input.telemetryPageMask, true);
  const encoded = new TextEncoder().encode(input.version).slice(0, 32);
  view.setUint8(8, encoded.length);
  u8.set(encoded, 9);

  if (input.v2) {
    view.setUint8(41, input.v2.libProto);
    view.setUint8(42, input.v2.opProto);
    view.setUint16(43, input.v2.mailboxLen, true);
    view.setUint32(45, input.v2.opMask, true);
    view.setUint16(49, input.v2.libraryMaxLen, true);
    if (input.features !== undefined || input.usbClass) view.setUint8(53, input.features ?? 0);
    if (input.usbClass) {
      view.setUint8(57, input.usbClass.active);
      view.setUint8(58, input.usbClass.committed);
      view.setUint8(59, input.usbClass.trial);
      view.setUint8(60, input.usbClass.lastResult);
      if (input.usbModesSupported !== undefined) view.setUint8(61, input.usbModesSupported);
      else if (wireLen >= INFO_WIRE_LEN_V8) view.setUint8(61, USB_MODES_LEGACY); // a longer reply always carries the byte; absent means both modes
    }
    if (wireLen >= INFO_WIRE_LEN_V10) view.setUint8(100, input.usbClass?.lastTrial ?? 0);
    if (wireLen >= INFO_WIRE_LEN_V12) view.setUint8(102, encodeUsbHires(input.usbHires));
    if (wireLen >= INFO_WIRE_LEN_V11) view.setUint8(101, (input.phoneControl?.enabled ? 1 : 0) | (input.phoneControl?.confirmPending ? 2 : 0));
    if (wireLen >= INFO_WIRE_LEN_V9) view.setUint8(99, (input.usbHide?.enabled ? 1 : 0) | (input.usbHide?.hidden ? 2 : 0));
    if (wireLen >= INFO_WIRE_LEN_V8) {
      if (input.ble) {
        view.setUint8(62, input.ble.transport);
        view.setUint8(63, input.ble.bleProto);
        view.setUint8(64, input.ble.phoneMax);
      }
      if (input.esp) {
        view.setUint8(65, input.esp.state);
        const ev = new TextEncoder().encode(input.esp.state === 2 ? input.esp.version : "").slice(0, 31);
        view.setUint8(66, ev.length);
        u8.set(ev, 67);
      }
    }
  }

  return u8;
}

function decodeUsbHires(b: number): UsbHiresInfo {
  return { supported: (b & 1) !== 0, on: (b & 2) !== 0, offered: (b & 4) !== 0, pending: (b & 8) !== 0, lastRevert: (b & 16) !== 0 };
}

function encodeUsbHires(h: UsbHiresInfo | undefined): number {
  return h ? (h.supported ? 1 : 0) | (h.on ? 2 : 0) | (h.offered ? 4 : 0) | (h.pending ? 8 : 0) | (h.lastRevert ? 16 : 0) : 0;
}
