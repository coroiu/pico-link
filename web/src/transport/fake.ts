import { encodeHomeSnapshotForTest, emptyHomeSnapshot, TELEMETRY_PAGE_HOME } from "../proto/telemetry";
import type { HomeSnapshot } from "../proto/telemetry";
import { encodeDeviceInfoForTest, INFO_FEATURE_ESP_UPDATER, INFO_FEATURE_HEADLESS, INFO_FEATURE_HW_BUTTON, INFO_FEATURE_VOICE } from "../proto/info";
import type { DeviceInfoInput, EspInfo, PhoneControlInfo, UsbClassInfo, UsbHideInfo, UsbHiresInfo } from "../proto/info";
import { decodePresetBlob, emptyLibrarySnapshot, encodeLibrarySnapshotForTest, encodePresetBlob } from "../proto/library";
import type { LibraryDevice, LibraryEffect, LibraryPhones, LibrarySnapshot, Preset } from "../proto/library";
import { encodeOpStatusForTest, encodeParseApoResultForTest, HOST_OP_ASSIGN, HOST_OP_DELETE_EFFECT, HOST_OP_PARSE_APO, HOST_OP_PREVIEW, HOST_OP_PREVIEW_END, HOST_OP_SAVE_EFFECT, HOST_OP_SET_BRIGHTNESS, HOST_OP_SET_BUTTON_MAP, HOST_OP_SET_DEVICE_CODEC, HOST_OP_SET_CUSHION_POLICY, HOST_OP_SET_ABR_FLOOR, HOST_OP_SET_USB_CLASS, HOST_OP_SET_USB_HIDE, HOST_OP_SET_USB_HIRES, HOST_OP_SET_PHONE_CONTROL, HOST_OP_PHONE_ALLOW, HOST_OP_PHONE_FORGET, PHONE_FORGET_ALL, CUSHION_OPTIONS, ABR_FLOOR_OPTIONS, HOST_OP_SET_VOICE_MODE, OpError } from "../proto/ops";
import type { OpStatus } from "../proto/ops";
import { encodeRadioSnapshotForTest } from "../proto/radio";
import type { ConnectFailureReason, ConnectOutcomeResult, RadioScanEntry, RadioSnapshot } from "../proto/radio";
import { createStore } from "../session/store";
import type { Store } from "../session/store";
import { BleRefusedError } from "./ble";
import { FakeRadio, RADIO_OP_MASK } from "./fakeRadio";
import type { FakeRadioScript } from "./fakeRadio";
import { PL_CFG_REQ_GET_INFO, PL_CFG_REQ_GET_LIBRARY, PL_CFG_REQ_GET_OP_STATUS, PL_CFG_REQ_GET_RADIO, PL_CFG_REQ_GET_TELEMETRY, PL_CFG_REQ_HOST_OP, TransportError } from "./types";
import type { Transport, TransportKind, Unsubscribe } from "./types";

const DEFAULT_INFO: DeviceInfoInput = {
  infoVer: 1,
  importProto: 1,
  statusVer: 1,
  telemetryProto: 1,
  telemetryPageMask: 1 << TELEMETRY_PAGE_HOME,
  version: "dev",
};

/**
 * `op_mask` bits `enableLibrary: true` advertises via `GET_INFO` v2 --
 * matches the real firmware's `PL_CFG_OP_MASK` (`usb_config_itf.h`): bit N
 * is `HOST_OP` op N (SAVE_EFFECT=1 .. PARSE_APO=6), NOT the `GET_LIBRARY`/
 * `HOST_OP`/`GET_OP_STATUS` control-request codes 5/6/7 -- those three are
 * control requests every v2 device answers, not individual op_mask bits
 * (design section 8). Bits 5-7 here were a copy of the wrong contract and
 * masked `library.ts`'s `opsAvailable()` bug (bead pico-link-q28y): a fake
 * that never encoded real hardware's bits couldn't catch a gate checking
 * the wrong bits either.
 */
const LIBRARY_OP_MASK =
  (1 << HOST_OP_SAVE_EFFECT) | (1 << HOST_OP_DELETE_EFFECT) | (1 << HOST_OP_ASSIGN) | (1 << HOST_OP_PREVIEW) | (1 << HOST_OP_PREVIEW_END) | (1 << HOST_OP_PARSE_APO) | (1 << HOST_OP_SET_BRIGHTNESS) | (1 << HOST_OP_SET_VOICE_MODE) | (1 << HOST_OP_SET_DEVICE_CODEC) | (1 << HOST_OP_SET_CUSHION_POLICY) | (1 << HOST_OP_SET_ABR_FLOOR);

export interface FakeTransportOptions {
  /** The link this fake pretends to be (default "usb"). A "ble" fake exercises the USB-only gating. */
  kind?: TransportKind;
  /** Passed through as `Transport.minPollIntervalMs`. */
  minPollIntervalMs?: number;
  /** Starts a `kind: "ble"` fake with the link slowed for audio (hello bit 3). */
  slowedForAudio?: boolean;
  /** Called each time GET_TELEMETRY page 0 is polled; return the live snapshot. */
  snapshot?: () => HomeSnapshot;
  /** Called for each `SET_VOICE_MODE` op (needs `enableLibrary`, like every op). */
  onVoiceMode?: (on: boolean) => void;
  info?: DeviceInfoInput;
  /**
   * Report GET_INFO v6 USB class fields and take `SET_USB_CLASS` (needs `enableLibrary`). With no `onUsbClass` the
   * fake plays a switch in place: a trial of the class at once, committed 3 s later (`?fake=1`). Like the firmware,
   * a full GET_INFO read clears `lastResult`.
   */
  usbClass?: UsbClassInfo;
  /**
   * Report GET_INFO v9's `usb_hide` byte and take `SET_USB_HIDE` (needs `enableLibrary`). The fake keeps the saved flag
   * and, like the firmware, presents the card again at once when it is turned Off while hidden.
   */
  usbHide?: UsbHideInfo;
  /**
   * Report GET_INFO v12's `usb_hires` byte and take `SET_USB_HIRES` (op 32; needs `enableLibrary` and `usbClass`). With no
   * `onUsbHires` the fake plays the change in place: a pending trial at once, committed 3 s later. `supported: false` is a
   * dongle that reports the byte but not the setting (the op answers UnknownOp).
   */
  usbHires?: UsbHiresInfo;
  /** Called for each accepted op 32; tests drive `setUsbHiresState` themselves. Replaces the in-place play. */
  onUsbHires?: (on: boolean) => void;
  /** A `kind: "ble"` fake refuses op 27 and op 32 like a dongle that just started (the 60 s uptime rule). */
  refuseUsbSwitchOverBle?: boolean;
  /** Report GET_INFO v11's `phone_control` byte and take `SET_PHONE_CONTROL` (needs `enableLibrary`). Like the firmware, op 31 sets the saved flag and nothing else. */
  phoneControl?: PhoneControlInfo;
  /**
   * The library's phones tail (needs `enableLibrary`, and `phoneControl` to carry the setting): the bonded phones, the pre-approval window,
   * and `pending` for a request waiting at the dongle. Ops 28 and 29 act on it; op 28 is `NotReady` while Phone control is Off.
   */
  phones?: LibraryPhones;
  /** The GET_INFO v6 `usb_modes_supported` byte; omitted = a 61-byte reply (legacy: UAC1 + UAC2). */
  usbModesSupported?: number;
  /** Called for each accepted `SET_USB_CLASS`; tests drive `setUsbClassState` themselves. Replaces the in-place play. */
  onUsbClass?: (cls: number) => void;
  /** With `enableLibrary`: report `lib_proto` 2 and the voice feature, like the custom board. */
  micBoost?: boolean;
  /** Report INFO_FEATURE_ESP_UPDATER (the custom board). Needs `micBoost` or `enableLibrary` to carry features. */
  espUpdater?: boolean;
  /** GET_INFO v8 `esp_state` / `esp_version` (needs `enableLibrary`, like the other v2+ fields); omitted = a pre-v8 reply with no `esp`. Change it later with `setEsp`. */
  esp?: EspInfo;
  /**
   * DEMO: turns on the `GET_LIBRARY`/`HOST_OP`/`GET_OP_STATUS` (0x05-0x07)
   * emulation (design section 3-4 on pico-link-jyhk.17) for tests and the
   * dev page against firmware that doesn't exist yet -- e.g.
   * `new FakeTransport({ enableLibrary: true })` paired with a
   * `LibraryController` (`session/library.ts`) exercises the full
   * save/delete/assign/preview flow with no hardware and no firmware
   * changes. Advertised via `GET_INFO`'s v2 `op_mask` -- a caller must
   * still check it before issuing these requests, same as it would
   * against real hardware.
   */
  enableLibrary?: boolean;
  /** Seeds the emulated library (only meaningful with `enableLibrary: true`). Defaults to an empty, `presetsReady: true` library. */
  library?: LibrarySnapshot;
  /**
   * With `enableLibrary`: a board with one configurable button (headless Pico
   * 2 W): the feature bit, op 24 and the GET_LIBRARY button-map tail.
   */
  hwButton?: boolean;
  /** A board without a screen: the HEADLESS feature bit. Needs `enableLibrary` or `enableRadio`. */
  headless?: boolean;
  /**
   * DEMO: adds `GET_RADIO` and ops 7..13 (see `fakeRadio.ts`). Telemetry's
   * revisions and link fields then follow this model instead of `snapshot`.
   */
  enableRadio?: boolean;
  /** With `enableRadio`: play scans and connects forward in time. */
  radioScript?: FakeRadioScript;
  /** Injected reply latency in ms (design section 3: "injectable latency"). */
  latencyMs?: number;
  /** If true, every controlIn/controlOut rejects with a stall (design: "stalls"). */
  stalled?: boolean;
}

/** `core::app::hw_button::ButtonMap::default()`: Voice mode, Play/pause, Pair new. */
const DEFAULT_BUTTON_MAP = { single: 3, double: 1, hold: 4 };
const MAX_BUTTON_ACTION = 7;

interface HostPreview {
  effectId: number;
  preset: Preset;
  bypass: boolean;
}

/**
 * A scripted device model answering 0x02/0x03/0x04, per FERN DESIGN
 * section 3, plus (with `enableLibrary: true`) 0x05/0x06/0x07 per ADA
 * DESIGN on pico-link-jyhk.17. Backs the dev page's default run mode -- no
 * hardware, no capture file, just a live-generated snapshot (or a fixed
 * one) and an in-memory preset library.
 */
export class FakeTransport implements Transport {
  readonly kind: TransportKind;
  readonly minPollIntervalMs?: number;
  /** Present for `kind: "ble"`: flip it with {@link setSlowedForAudio}. */
  readonly slowedForAudio?: Store<boolean>;
  private disconnectCbs: Array<() => void> = [];
  private opened = false;

  private options: FakeTransportOptions;

  // --- Library/ops emulation state (only touched when `enableLibrary`). --
  private library: LibrarySnapshot;
  private nextEffectId: number;
  private lastStatus: OpStatus | null = null;
  private hostPreview: HostPreview | null = null;
  private radio: FakeRadio;
  private readonly seededConnectedAddr: string | null;
  private usbClass: UsbClassInfo | null;
  private usbHide: UsbHideInfo | null;
  private usbHires: UsbHiresInfo | null;
  private phoneControl: PhoneControlInfo | null;

  setSlowedForAudio(on: boolean): void {
    this.slowedForAudio?.set(on);
  }

  constructor(options: FakeTransportOptions = {}) {
    this.options = options;
    this.kind = options.kind ?? "usb";
    this.minPollIntervalMs = options.minPollIntervalMs;
    if (this.kind === "ble") this.slowedForAudio = createStore(options.slowedForAudio ?? false);
    this.usbClass = options.usbClass ?? null;
    this.usbHide = options.usbHide ?? null;
    this.usbHires = options.usbHires ?? null;
    this.phoneControl = options.phoneControl ?? null;
    this.esp = options.esp;
    this.library = { cushionPolicy: 1, abrFloor: 1, ...(options.library ?? { ...emptyLibrarySnapshot(1), presetsReady: true }) };
    if (options.phones) this.library = { ...this.library, phones: options.phones };
    if (options.hwButton && !this.library.buttonMap) this.library = { ...this.library, buttonMap: DEFAULT_BUTTON_MAP };
    this.nextEffectId = 1 + this.library.effects.reduce((max, e) => Math.max(max, e.id), 0);
    this.radio = new FakeRadio(
      {
        get: () => this.library,
        setDevices: (devices) => {
          this.library = { ...this.library, devices, libraryRev: this.library.libraryRev + 1 };
        },
      },
      options.radioScript,
    );
    this.seededConnectedAddr = this.radio.connectedAddr();
  }

  /** Test/dev-page hook: what the next `SCAN_START` finds. */
  setScanCandidates(entries: RadioScanEntry[]): void {
    this.radio.setCandidates(entries);
  }

  /** Test/dev-page hook: override radio state, e.g. a dongle-owned wizard or attempt. */
  patchRadio(partial: Partial<RadioSnapshot>): void {
    this.radio.patch(partial);
  }

  /** Test/dev-page hook: conclude the in-flight connect attempt. */
  resolveConnectAttempt(result: ConnectOutcomeResult, reason?: ConnectFailureReason): void {
    this.radio.resolve(result, reason);
  }

  currentLibrarySnapshotForTest(): LibrarySnapshot {
    return this.library;
  }

  /** The telemetry a real dongle would report for the radio model's state. */
  private radioTelemetry(snapshot: HomeSnapshot): HomeSnapshot {
    const radio = this.radio.snapshot();
    const connected = this.library.devices.find((d) => d.connected);
    const extras = snapshot.extras ?? { libraryRev: 0, hostPreviewActive: false, deviceEditorOpen: false, deviceEditorEffectId: 0, presetsReady: this.library.presetsReady, codecFallbackReason: 0, radioRev: 0, batteryPercent: null };
    // While the seeded headphones stay connected the caller's own link fields stand.
    const link = connected
      ? connected.addr === this.seededConnectedAddr
        ? {}
        : { linkConnected: true, deviceName: connected.name }
      : { linkConnected: false, deviceName: "", codecWord: "", kbps: 0, kbpsAdaptive: false, kbpsIsLive: false, levelPresent: false, volumePresent: false, fxPresetName: "" };
    return { ...snapshot, ...link, extras: { ...extras, radioRev: radio.radioRev, libraryRev: this.library.libraryRev } };
  }

  async open(): Promise<void> {
    await this.delay();
    this.opened = true;
  }

  async close(): Promise<void> {
    this.opened = false;
  }

  onDisconnect(cb: () => void): Unsubscribe {
    this.disconnectCbs.push(cb);
    return () => {
      this.disconnectCbs = this.disconnectCbs.filter((registered) => registered !== cb);
    };
  }

  /** Test/dev-page hook: simulates the device unplugging. */
  simulateDisconnect(): void {
    this.opened = false;
    for (const cb of this.disconnectCbs) cb();
  }

  setStalled(stalled: boolean): void {
    this.options.stalled = stalled;
  }

  /** Test/dev-page hook: the current host preview, if any (`null` once `PREVIEW_END`d or auto-reverted -- this fake never auto-reverts on its own; the session layer's 2s lease is what a real device enforces). */
  currentHostPreview(): HostPreview | null {
    return this.hostPreview;
  }

  async controlIn(bRequest: number, wValue: number, length: number): Promise<DataView> {
    await this.delay();
    if (!this.opened) {
      throw new TransportError("fake device not open");
    }
    if (this.options.stalled) {
      throw new TransportError("stall (fake)");
    }

    if (bRequest === PL_CFG_REQ_GET_INFO) {
      const bytes = encodeDeviceInfoForTest(this.infoInput());
      // The firmware acks the one-shot `last_result` on a full-length reply.
      if (this.usbClass && length >= bytes.length && this.usbClass.lastResult !== 0) this.usbClass = { ...this.usbClass, lastResult: 0 };
      if (this.usbHires?.lastRevert && length >= bytes.length) this.usbHires = { ...this.usbHires, lastRevert: false };
      return sliceView(bytes, length);
    }

    if (bRequest === PL_CFG_REQ_GET_TELEMETRY && wValue === TELEMETRY_PAGE_HOME) {
      let snapshot = this.options.snapshot ? this.options.snapshot() : emptyHomeSnapshot();
      if (this.options.enableRadio) snapshot = this.radioTelemetry(snapshot);
      const bytes = encodeHomeSnapshotForTest(snapshot);
      return sliceView(bytes, length);
    }

    if (bRequest === PL_CFG_REQ_GET_LIBRARY && this.options.enableLibrary) {
      const bytes = encodeLibrarySnapshotForTest(this.library);
      return sliceView(bytes, length);
    }

    if (bRequest === PL_CFG_REQ_GET_RADIO && this.options.enableRadio) {
      return sliceView(encodeRadioSnapshotForTest(this.radio.snapshot()), length);
    }

    if (bRequest === PL_CFG_REQ_GET_OP_STATUS && (this.options.enableLibrary || this.options.enableRadio)) {
      const status: OpStatus = this.lastStatus ?? { opProto: 1, seq: 0, op: 0, state: "none", error: OpError.None, effectId: 0, libraryRev: this.library.libraryRev, persistedSeq: 0, line: 0, band: 0, value: 0, payload: new Uint8Array(0) };
      const bytes = encodeOpStatusForTest(status);
      return sliceView(bytes, length);
    }

    throw new TransportError(`FakeTransport: no scripted answer for bRequest 0x${bRequest.toString(16)} wValue ${wValue}`);
  }

  async controlOut(bRequest: number, _wValue: number, bytes: Uint8Array): Promise<void> {
    await this.delay();
    if (!this.opened) {
      throw new TransportError("fake device not open");
    }
    if (this.options.stalled) {
      throw new TransportError("stall (fake)");
    }

    if (bRequest === PL_CFG_REQ_HOST_OP && (this.options.enableLibrary || this.options.enableRadio)) {
      this.handleHostOp(bytes);
      return;
    }
    // No IMPORT_PRESET scripting yet -- jyhk.11+ territory.
  }

  private infoInput(): DeviceInfoInput {
    const base = { ...this.baseInfoInput() };
    if (this.usbClass && base.v2) {
      base.infoVer = Math.max(base.infoVer, 6);
      base.usbClass = this.usbClass;
      if (this.usbClass.lastTrial !== undefined) base.infoVer = Math.max(base.infoVer, 10);
      if (this.options.usbModesSupported !== undefined) base.usbModesSupported = this.options.usbModesSupported;
      base.v2 = { ...base.v2, opMask: (base.v2.opMask | (1 << HOST_OP_SET_USB_CLASS)) >>> 0 };
    }
    if (this.usbHide && base.v2) {
      base.infoVer = Math.max(base.infoVer, 9);
      base.usbHide = this.usbHide;
      base.v2 = { ...base.v2, opMask: (base.v2.opMask | (1 << HOST_OP_SET_USB_HIDE)) >>> 0 };
    }
    if (this.usbHires && base.v2 && this.usbClass) {
      base.infoVer = Math.max(base.infoVer, 12);
      base.usbHires = this.usbHires;
    }
    if (this.phoneControl && base.v2) {
      base.infoVer = Math.max(base.infoVer, 11);
      base.phoneControl = this.phoneControl;
      base.v2 = { ...base.v2, opMask: (base.v2.opMask | (1 << HOST_OP_SET_PHONE_CONTROL)) >>> 0 };
    }
    if (this.library.phones && base.v2) base.v2 = { ...base.v2, opMask: (base.v2.opMask | (1 << HOST_OP_PHONE_ALLOW) | (1 << HOST_OP_PHONE_FORGET)) >>> 0 };
    if (this.options.headless) base.features = (base.features ?? 0) | INFO_FEATURE_HEADLESS;
    if (!this.options.hwButton || !base.v2) return base;
    return { ...base, features: (base.features ?? 0) | INFO_FEATURE_HW_BUTTON, v2: { ...base.v2, opMask: base.v2.opMask | (1 << HOST_OP_SET_BUTTON_MAP) } };
  }

  private baseInfoInput(): DeviceInfoInput {
    const info = this.options.info ?? DEFAULT_INFO;
    if ((!this.options.enableLibrary && !this.options.enableRadio) || info.v2) return info;
    const v2 = { libProto: this.options.micBoost ? 2 : 1, opProto: 1, mailboxLen: 1024, opMask: (this.options.enableLibrary ? LIBRARY_OP_MASK : 0) | (this.options.enableRadio ? RADIO_OP_MASK : 0), libraryMaxLen: 1536 };
    const features = (this.options.micBoost ? INFO_FEATURE_VOICE : 0) | (this.options.espUpdater ? INFO_FEATURE_ESP_UPDATER : 0);
    const esp = this.esp;
    return { ...info, v2, ...(this.options.micBoost || this.options.espUpdater ? { features } : {}), ...(esp ? { esp } : {}) };
  }

  private esp: EspInfo | undefined;

  /** Test and demo seam: what GET_INFO reports for the ESP32 controller from now on. */
  setEsp(next: EspInfo | undefined): void {
    this.esp = next;
  }

  /** Test and demo seam: what GET_INFO reports for the hide setting from now on (for example `hidden` after the 30 s). */
  setUsbHideState(next: UsbHideInfo): void {
    this.usbHide = next;
  }

  /** Test and demo seam: what GET_INFO reports for Phone control from now on (for example `confirmPending`). */
  setPhoneControlState(next: PhoneControlInfo): void {
    this.phoneControl = next;
  }

  /** Test and demo seam: what GET_INFO reports for the USB class from now on. */
  setUsbClassState(next: UsbClassInfo): void {
    this.usbClass = next;
  }

  /** Test and demo seam: what GET_INFO reports for the 96 kHz toggle from now on. */
  setUsbHiresState(next: UsbHiresInfo): void {
    this.usbHires = next;
  }

  private playUsbHires(on: boolean): void {
    const h = this.usbHires;
    const u = this.usbClass;
    if (!h || !u || on === h.on) return;
    this.usbHires = { ...h, pending: true };
    this.usbClass = { ...u, trial: u.committed };
    setTimeout(() => {
      this.usbHires = { ...h, on, offered: on, pending: false };
      this.usbClass = { active: u.committed, committed: u.committed, trial: 0, lastResult: 1 };
    }, 3000);
  }

  private playUsbSwitch(cls: number): void {
    const u = this.usbClass;
    if (!u || (cls === u.committed && u.trial === 0)) return;
    this.usbClass = { ...u, active: cls, trial: cls };
    setTimeout(() => {
      this.usbClass = { active: cls, committed: cls, trial: 0, lastResult: 1 };
    }, 3000);
  }

  /** Emulates the device's `HOST_OP` handling (design section 4) -- bumps `libraryRev` on any mutation, publishes a `GET_OP_STATUS` result `lastStatus` polls immediately (this fake has no async ACK/BUSY window). */
  private handleHostOp(req: Uint8Array): void {
    const view = new DataView(req.buffer, req.byteOffset, req.byteLength);
    const op = req[1];
    const seq = req[2];
    const flags = req[3];
    const base: Omit<OpStatus, "state" | "error" | "effectId" | "persistedSeq" | "line" | "band" | "value" | "payload"> = { opProto: 1, seq, op, libraryRev: this.library.libraryRev };
    const done = (extra: Partial<OpStatus> = {}): void => {
      this.lastStatus = { ...base, state: "done", error: OpError.None, effectId: 0, persistedSeq: 0, line: 0, band: 0, value: 0, payload: new Uint8Array(0), libraryRev: this.library.libraryRev, ...extra };
    };
    const rejected = (error: OpError, extra: Partial<OpStatus> = {}): void => {
      this.lastStatus = { ...base, state: "rejected", error, effectId: 0, persistedSeq: 0, line: 0, band: 0, value: 0, payload: new Uint8Array(0), libraryRev: this.library.libraryRev, ...extra };
    };
    const bumpRev = (): void => {
      this.library = { ...this.library, libraryRev: this.library.libraryRev + 1 };
    };

    switch (op) {
      case HOST_OP_SAVE_EFFECT: {
        const id = view.getUint16(4, true);
        const baseSeq = view.getUint16(6, true);
        const preset = decodePresetBlob(req.subarray(8, 8 + 80));
        if (id === 0) {
          const newId = this.nextEffectId++;
          const effect: LibraryEffect = { id: newId, persistedSeq: 1, preset };
          this.library = { ...this.library, effects: [...this.library.effects, effect] };
          bumpRev();
          done({ effectId: newId, persistedSeq: 1 });
          return;
        }
        const existing = this.library.effects.find((e) => e.id === id);
        if (!existing) {
          rejected(OpError.NotFound);
          return;
        }
        if (existing.persistedSeq !== baseSeq) {
          rejected(OpError.Conflict, { effectId: id, persistedSeq: existing.persistedSeq });
          return;
        }
        const nextSeq = existing.persistedSeq + 1;
        this.library = { ...this.library, effects: this.library.effects.map((e) => (e.id === id ? { id, persistedSeq: nextSeq, preset } : e)) };
        bumpRev();
        done({ effectId: id, persistedSeq: nextSeq });
        return;
      }
      case HOST_OP_DELETE_EFFECT: {
        const id = view.getUint16(4, true);
        const baseSeq = view.getUint16(6, true);
        const existing = this.library.effects.find((e) => e.id === id);
        if (!existing) {
          rejected(OpError.NotFound);
          return;
        }
        if (existing.persistedSeq !== baseSeq) {
          rejected(OpError.Conflict, { effectId: id, persistedSeq: existing.persistedSeq });
          return;
        }
        this.library = { ...this.library, effects: this.library.effects.filter((e) => e.id !== id) };
        bumpRev();
        done({ effectId: id });
        return;
      }
      case HOST_OP_ASSIGN: {
        const addr = formatAddrForFake(req.subarray(4, 10));
        const effectId = view.getUint16(10, true);
        const device = this.library.devices.find((d) => d.addr === addr);
        if (!device) {
          rejected(OpError.UnknownDevice);
          return;
        }
        const devices: LibraryDevice[] = this.library.devices.map((d) => (d.addr === addr ? { ...d, presetId: effectId } : d));
        this.library = { ...this.library, devices };
        bumpRev();
        done();
        return;
      }
      case HOST_OP_SET_DEVICE_CODEC: {
        const addr = formatAddrForFake(req.subarray(4, 10));
        if (!this.library.devices.some((d) => d.addr === addr)) {
          rejected(OpError.UnknownDevice);
          return;
        }
        this.library = { ...this.library, devices: this.library.devices.map((d) => (d.addr === addr ? { ...d, codecPin: req[10] } : d)) };
        bumpRev();
        done();
        return;
      }
      case HOST_OP_PREVIEW: {
        const effectId = view.getUint16(4, true);
        const preset = decodePresetBlob(req.subarray(6, 6 + 80));
        this.hostPreview = { effectId, preset, bypass: (flags & 1) !== 0 };
        done();
        return;
      }
      case HOST_OP_PREVIEW_END: {
        this.hostPreview = null;
        done();
        return;
      }
      case HOST_OP_SET_VOICE_MODE: {
        this.options.onVoiceMode?.(req[4] === 1);
        done({});
        return;
      }
      case HOST_OP_SET_BRIGHTNESS: {
        this.library = { ...this.library, brightness: req[4] };
        bumpRev();
        done();
        return;
      }
      case HOST_OP_SET_CUSHION_POLICY:
      case HOST_OP_SET_ABR_FLOOR: {
        const options: ReadonlyArray<{ id: number }> = op === HOST_OP_SET_CUSHION_POLICY ? CUSHION_OPTIONS : ABR_FLOOR_OPTIONS;
        if (!options.some((o) => o.id === req[4])) {
          rejected(OpError.InvalidRequest);
          return;
        }
        this.library = { ...this.library, ...(op === HOST_OP_SET_CUSHION_POLICY ? { cushionPolicy: req[4] } : { abrFloor: req[4] }) };
        bumpRev();
        done();
        return;
      }
      case HOST_OP_SET_USB_HIRES: {
        if (!this.usbHires?.supported || !this.usbClass) {
          rejected(OpError.UnknownOp);
          return;
        }
        if (this.kind === "ble" && this.options.refuseUsbSwitchOverBle) throw new BleRefusedError("request 0x20 declined for now");
        if (req.length < 5 || (req[4] !== 0 && req[4] !== 1)) {
          rejected(OpError.InvalidRequest);
          return;
        }
        if (this.options.onUsbHires) this.options.onUsbHires(req[4] === 1);
        else this.playUsbHires(req[4] === 1);
        done();
        return;
      }
      case HOST_OP_SET_USB_HIDE: {
        if (!this.usbHide) {
          rejected(OpError.UnknownOp);
          return;
        }
        if (req.length < 5 || (req[4] !== 0 && req[4] !== 1)) {
          rejected(OpError.InvalidRequest);
          return;
        }
        this.usbHide = { enabled: req[4] === 1, hidden: req[4] === 1 && this.usbHide.hidden };
        done();
        return;
      }
      case HOST_OP_PHONE_ALLOW: {
        const phones = this.library.phones;
        if (!phones) {
          rejected(OpError.UnknownOp);
          return;
        }
        if (this.phoneControl && !this.phoneControl.enabled) {
          rejected(OpError.NotReady);
          return;
        }
        if (phones.phones.length >= 4) {
          rejected(OpError.StoreFull);
          return;
        }
        this.library = { ...this.library, phones: { ...phones, windowOpen: true } };
        bumpRev();
        done();
        return;
      }
      case HOST_OP_PHONE_FORGET: {
        const phones = this.library.phones;
        if (!phones) {
          rejected(OpError.UnknownOp);
          return;
        }
        const slot = req[4];
        if (slot !== PHONE_FORGET_ALL && !phones.phones.some((p) => p.slot === slot)) {
          rejected(OpError.NotFound);
          return;
        }
        this.library = { ...this.library, phones: { ...phones, phones: slot === PHONE_FORGET_ALL ? [] : phones.phones.filter((p) => p.slot !== slot) } };
        bumpRev();
        done();
        return;
      }
      case HOST_OP_SET_PHONE_CONTROL: {
        if (!this.phoneControl) {
          rejected(OpError.UnknownOp);
          return;
        }
        // The firmware refuses On over Bluetooth (a phone can only be linked while it is On): the BLE transport raises REFUSED.
        if (this.kind === "ble" && req[4] === 1) throw new BleRefusedError("request 0x6 declined for now");
        if (req.length < 5 || (req[4] !== 0 && req[4] !== 1)) {
          rejected(OpError.InvalidRequest);
          return;
        }
        this.phoneControl = { enabled: req[4] === 1, confirmPending: req[4] === 1 && this.phoneControl.confirmPending };
        if (req[4] === 0 && this.library.phones) this.library = { ...this.library, phones: { ...this.library.phones, windowOpen: false, pending: false } };
        done();
        // Over Bluetooth the dongle drops the link once it has answered.
        if (this.kind === "ble" && req[4] === 0) setTimeout(() => this.simulateDisconnect(), 0);
        return;
      }
      case HOST_OP_SET_USB_CLASS: {
        if (!this.usbClass) {
          rejected(OpError.UnknownOp);
          return;
        }
        if (this.kind === "ble" && this.options.refuseUsbSwitchOverBle) throw new BleRefusedError("request 0x1b declined for now");
        if (req[4] !== 1 && req[4] !== 2 && !(req[4] === 3 && ((this.options.usbModesSupported ?? 0) & (1 << 3)) !== 0)) {
          rejected(OpError.InvalidRequest);
          return;
        }
        if (this.options.onUsbClass) this.options.onUsbClass(req[4]);
        else this.playUsbSwitch(req[4]);
        done();
        return;
      }
      case HOST_OP_SET_BUTTON_MAP: {
        const [single, double, hold] = req.subarray(4, 7);
        if (!this.options.hwButton) {
          rejected(OpError.UnknownOp);
          return;
        }
        if (req.length < 7 || [single, double, hold].some((a) => a > MAX_BUTTON_ACTION)) {
          rejected(OpError.InvalidRequest);
          return;
        }
        this.library = { ...this.library, buttonMap: { single, double, hold } };
        bumpRev();
        done();
        return;
      }
      case HOST_OP_PARSE_APO: {
        const nameLen = req[4];
        const name = new TextDecoder().decode(req.subarray(5, 5 + nameLen));
        const preset: Preset = { name, crossfeed: "off", bands: [], preamp: { kind: "auto" }, eqLocked: false };
        const collidesWith = this.library.effects.find((e) => e.preset.name === name)?.id ?? 0;
        const payload = encodeParseApoResultForTest({ blob: encodePresetBlob(preset), collidesWith, copyName: collidesWith ? `${name} 2` : "" });
        done({ payload });
        return;
      }
      default: {
        const result = this.options.enableRadio ? this.radio.handle(op, req) : { ok: false as const, error: OpError.UnknownOp };
        if (result.ok) done({ effectId: result.word });
        else rejected(result.error);
      }
    }
  }

  private delay(): Promise<void> {
    const ms = this.options.latencyMs ?? 0;
    if (ms <= 0) return Promise.resolve();
    return new Promise((resolve) => setTimeout(resolve, ms));
  }
}

function sliceView(bytes: Uint8Array, length: number): DataView {
  const capped = bytes.subarray(0, Math.min(length, bytes.length));
  return new DataView(capped.buffer, capped.byteOffset, capped.byteLength);
}

function formatAddrForFake(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).toUpperCase().padStart(2, "0"))
    .join(":");
}
