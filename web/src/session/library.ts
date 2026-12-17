// The EQ library/ops session API: `GET_LIBRARY` refresh driven by
// telemetry's `library_rev`, a `HOST_OP`/`GET_OP_STATUS` queue, preview
// keepalive, and save confirmation -- per ADA DESIGN on pico-link-jyhk.17
// (`.planning/design/2026-09-27-iface6-eq-management-protocol.md`, this
// task is its section 11 task 5). Firmware does not implement 0x05-0x07
// yet; every network call here is gated on `DeviceInfo.v2.opMask` (design
// section 8) so this never issues a request real hardware can't answer --
// `FakeTransport({ enableLibrary: true })` emulates the device for tests
// and the dev page.
//
// Every network call goes through `Session.enqueueCommand` (FERN DESIGN
// section 4: "commands ... FIFO and served first") so library reads/writes
// always jump ahead of the next telemetry poll, the same as any future
// IMPORT_PRESET-style command.
import type { Session } from "./session";
import { sendHostOp } from "./hostOp";
import { createStore } from "./store";
import type { Store } from "./store";
import { decodeLibrarySnapshot, encodePresetBlob } from "../proto/library";
import type { ButtonMap, LibrarySnapshot, Preset } from "../proto/library";
import { INFO_FEATURE_HW_BUTTON, INFO_FEATURE_VOICE, opMaskSupports } from "../proto/info";
import {
  encodeAssignRequest,
  encodeDeleteEffectRequest,
  encodeParseApoRequest,
  encodePreviewEndRequest,
  encodePreviewRequest,
  encodeSaveEffectRequest,
  encodeSetDeviceCodecRequest,
  encodeSetButtonMapRequest,
  encodeSetCushionPolicyRequest,
  encodeSetAbrFloorRequest,
  encodeSetUsbClassRequest,
  encodeSetUsbHiresRequest,
  encodeSetUsbHideRequest,
  encodeSetPhoneControlRequest,
  encodePhoneAllowRequest,
  encodePhoneForgetRequest,
  HOST_OP_SET_PHONE_CONTROL,
  HOST_OP_PHONE_ALLOW,
  HOST_OP_PHONE_FORGET,
  PHONE_FORGET_ALL,
  encodeSetVoiceModeRequest,
  HOST_OP_SET_VOICE_MODE,
  HOST_OP_SET_DEVICE_CODEC,
  HOST_OP_SET_BUTTON_MAP,
  HOST_OP_SET_CUSHION_POLICY,
  HOST_OP_SET_ABR_FLOOR,
  HOST_OP_SET_USB_CLASS,
  HOST_OP_SET_USB_HIRES,
  HOST_OP_SET_USB_HIDE,
  HOST_OP_ASSIGN,
  HOST_OP_DELETE_EFFECT,
  HOST_OP_PARSE_APO,
  HOST_OP_PREVIEW,
  HOST_OP_PREVIEW_END,
  HOST_OP_SAVE_EFFECT,
  OpError,
} from "../proto/ops";
import type { OpStatus } from "../proto/ops";
import { PL_CFG_REQ_GET_LIBRARY } from "../transport/types";
import { BleRefusedError } from "../transport/ble";

export type LibraryPhase = "unavailable" | "loading" | "ready" | "error";

export interface LibraryState {
  phase: LibraryPhase;
  snapshot: LibrarySnapshot | null;
}

export type OpOutcome =
  | { kind: "done"; status: OpStatus }
  | { kind: "conflict"; currentPersistedSeq: number }
  | { kind: "editorOpen" }
  | { kind: "rejected"; error: OpError }
  | { kind: "timeout" }
  /** The dongle declined over Bluetooth for now (op 27 refused): nothing was applied. */
  | { kind: "tryLater" }
  | { kind: "unavailable" }
  /** `previewStart`/`previewEnd` refused to send because `document.hidden` -- not a real failure, just nothing sent this call. */
  | { kind: "hidden" };

export type SaveOutcome =
  | Exclude<OpOutcome, { kind: "done" }>
  | {
      kind: "queued";
      effectId: number;
      persistedSeq: number;
      confirmed: boolean;
      /**
       * Present only with `saveEffect(..., { deferConfirm: true })`: the save returned on the op ack, and this settles
       * once the persisted check has run (`true` = confirmed). `confirmed` is `false` until then.
       */
      confirmation?: Promise<boolean>;
    };

export interface LibraryControllerOptions {
  /** How often `HOST_OP`'s in-flight `GET_OP_STATUS` is repolled while waiting for `state != none`. Default 15ms. */
  opStatusPollMs?: number;
  /** How long to wait for a `HOST_OP` to leave `state == none` before giving up (design section 9: a flash write can NAK EP0 for "tens of ms"). Default 3000ms. */
  opStatusTimeoutMs?: number;
  /** How often `checkForLibraryChange` should be called by a caller-driven interval; this class does not start its own timer -- see `start()`'s doc comment. Default 100ms. */
  changeCheckIntervalMs?: number;
  /** How long `saveEffect` waits for `persisted_seq` to confirm before reporting `confirmed: false` (design section 6: "a 5s timeout reads 'not confirmed'"). Default 5000ms. */
  saveConfirmTimeoutMs?: number;
  /** How often to re-check confirmation while waiting. Default 100ms. */
  confirmPollMs?: number;
  /** Re-send interval for an active host preview -- must stay comfortably under the device's 2s auto-revert lease (design section 7). Default 800ms. */
  previewKeepaliveMs?: number;
  /** Injectable for tests; defaults to `performance.now`. */
  now?: () => number;
  /** Injectable for tests; defaults to the global `document` if present. */
  visibilityDocument?: Document;
  /** Injectable for tests. */
  setIntervalFn?: typeof setInterval;
  clearIntervalFn?: typeof clearInterval;
}

const DEFAULTS: Required<Omit<LibraryControllerOptions, "now" | "visibilityDocument" | "setIntervalFn" | "clearIntervalFn">> = {
  opStatusPollMs: 15,
  opStatusTimeoutMs: 3_000,
  changeCheckIntervalMs: 100,
  saveConfirmTimeoutMs: 5_000,
  confirmPollMs: 100,
  previewKeepaliveMs: 800,
};

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

interface ActivePreview {
  effectId: number;
  preset: Preset;
  bypass: boolean;
}

/**
 * Owns the `GET_LIBRARY`/`HOST_OP`/`GET_OP_STATUS` traffic for one
 * `Session`. Construct after the session reaches `"ready"`; `start()`/
 * `stop()` bracket its lifetime the same as `Session.start()`/`stop()`.
 *
 * This class does not run its own polling timer for `library_rev` changes
 * -- unlike `Session`'s telemetry loop, there is no `setInterval` inside
 * this file driving `checkForLibraryChange()`. A caller (the dev page,
 * `CompanionApp`, or a test) is expected to invoke it on the same cadence it
 * already reads `session.snapshotRef` (design section 6: "the page polls
 * at 30Hz already"), which keeps this class synchronously testable without
 * fake timers for the read path. The preview keepalive (a genuine
 * background repeat, not tied to a snapshot arriving) DOES own a real
 * `setInterval`, injectable via `setIntervalFn`/`clearIntervalFn`.
 */
export class LibraryController {
  readonly store: Store<LibraryState> = createStore<LibraryState>({ phase: "unavailable", snapshot: null });

  private readonly session: Session;
  private readonly opts: Required<Omit<LibraryControllerOptions, "now" | "visibilityDocument" | "setIntervalFn" | "clearIntervalFn">>;
  private readonly now: () => number;
  private readonly visibilityDocument: Document | undefined;
  private readonly setIntervalFn: typeof setInterval;
  private readonly clearIntervalFn: typeof clearInterval;

  private lastKnownRev: number | null = null;
  private activePreview: ActivePreview | null = null;
  private previewTimer: ReturnType<typeof setInterval> | undefined;
  private visibilityHandler: (() => void) | undefined;
  private started = false;

  constructor(session: Session, options: LibraryControllerOptions = {}) {
    this.session = session;
    this.opts = { ...DEFAULTS, ...options };
    this.now = options.now ?? (() => performance.now());
    this.visibilityDocument = options.visibilityDocument ?? (typeof document !== "undefined" ? document : undefined);
    // Wrapped, not stored bare: a browser throws "Illegal invocation" when a native timer is called as a method of this object.
    this.setIntervalFn = options.setIntervalFn ?? (((...args: Parameters<typeof setInterval>) => setInterval(...args)) as typeof setInterval);
    this.clearIntervalFn = options.clearIntervalFn ?? ((id) => clearInterval(id));
  }

  /** Registers the visibility handler that pauses/resumes the preview keepalive. Call once, after the session is ready. */
  start(): void {
    if (this.started) return;
    this.started = true;
    if (this.visibilityDocument) {
      this.visibilityHandler = () => this.onVisibilityChange();
      this.visibilityDocument.addEventListener("visibilitychange", this.visibilityHandler);
    }
  }

  /** Stops the preview keepalive and unregisters listeners. Does not send `PREVIEW_END` -- design section 7: on close/hidden the device's own 2s lease reverts audio; explicit `previewEnd()` is a caller decision ("leaving the editor"). */
  stop(): void {
    this.started = false;
    this.stopKeepalive();
    if (this.visibilityDocument && this.visibilityHandler) {
      this.visibilityDocument.removeEventListener("visibilitychange", this.visibilityHandler);
      this.visibilityHandler = undefined;
    }
  }

  /**
   * `true` once `GET_INFO` reports `info_ver >= 2` (v2 fields -- `lib_proto`/
   * `op_proto`/`op_mask` -- present). `GET_LIBRARY`/`HOST_OP`/`GET_OP_STATUS`
   * are control requests every v2 device answers, not individual `op_mask`
   * bits -- `op_mask`'s bit N is `HOST_OP` op N (design section 8: "u32
   * op_mask (bit N = op N)"), so bits 5/6/7 don't correspond to anything a
   * v2 firmware sets (firmware sets bits 1..6 for SAVE_EFFECT..PARSE_APO --
   * `usb_config_itf.h`'s `PL_CFG_OP_MASK`) and gating overall availability on
   * them made Effects permanently "needs newer firmware" on real hardware.
   * Each Effects action still gates on its own `HOST_OP` op bit via
   * `opAvailable()` below.
   */
  opsAvailable(): boolean {
    const info = this.session.statusStore.getSnapshot().info;
    const v2 = info?.v2;
    return !!v2 && v2.libProto > 0 && v2.opProto > 0;
  }

  /** `true` once `opsAvailable()` and this specific `HOST_OP` op is set in `op_mask` (design section 8). */
  private opAvailable(op: number): boolean {
    if (!this.opsAvailable()) return false;
    const info = this.session.statusStore.getSnapshot().info;
    // Op 32 is past the u32 `op_mask`: it is offered iff GET_INFO says the 96 kHz setting is supported.
    if (op === HOST_OP_SET_USB_HIRES) return info?.usbHires?.supported === true;
    const v2 = info?.v2;
    return !!v2 && opMaskSupports(v2.opMask, op);
  }

  /** `true` when the firmware reads v3 effect blobs (`lib_proto` 2). */
  private micBoostStorable(): boolean {
    return (this.session.statusStore.getSnapshot().info?.v2?.libProto ?? 0) >= 2;
  }

  /** `true` when the boost can be stored AND this board has a headset mic: only then is the control shown. */
  micBoostAvailable(): boolean {
    return this.micBoostStorable() && ((this.session.statusStore.getSnapshot().info?.features ?? 0) & INFO_FEATURE_VOICE) !== 0;
  }

  /** The blob this firmware accepts: older firmware never sees v3. A board without a mic still keeps the stored boost. */
  private encodeForDevice(preset: Preset): Uint8Array {
    return encodePresetBlob(this.micBoostStorable() ? preset : { ...preset, micBoost: 0 });
  }

  /** `true` when the firmware lets the host set "Buffer"; the value is `snapshot.cushionPolicy`. */
  cushionPolicyAvailable(): boolean {
    return this.opAvailable(HOST_OP_SET_CUSHION_POLICY);
  }

  /** Stores "Buffer", then re-reads the library, which carries it. */
  async setCushionPolicy(policy: number): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_SET_CUSHION_POLICY, (seq) => encodeSetCushionPolicyRequest(seq, policy));
    if (outcome.kind === "done") await this.refreshLibrary();
    return outcome;
  }

  /** `true` when the firmware lets the host set "LDAC min"; the value is `snapshot.abrFloor`. */
  abrFloorAvailable(): boolean {
    return this.opAvailable(HOST_OP_SET_ABR_FLOOR);
  }

  /** Stores the lowest Adaptive LDAC quality, then re-reads the library, which carries it. */
  async setAbrFloor(floor: number): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_SET_ABR_FLOOR, (seq) => encodeSetAbrFloorRequest(seq, floor));
    if (outcome.kind === "done") await this.refreshLibrary();
    return outcome;
  }

  /** `true` when GET_INFO carries the USB class fields and the firmware takes SET_USB_CLASS. */
  usbClassAvailable(): boolean {
    return this.session.statusStore.getSnapshot().info?.usbClass !== undefined && this.opAvailable(HOST_OP_SET_USB_CLASS);
  }

  /** Asks for a USB audio class (1 = UAC1, 2 = UAC2). The dongle starts a trial and restarts; there is no library re-read. */
  async setUsbClass(cls: number): Promise<OpOutcome> {
    return this.runOp(HOST_OP_SET_USB_CLASS, (seq) => encodeSetUsbClassRequest(seq, cls));
  }

  /** `true` when GET_INFO says the dongle has the 96 kHz setting (info_ver 12, `usbHires.supported`). */
  usbHiresAvailable(): boolean {
    return this.opAvailable(HOST_OP_SET_USB_HIRES);
  }

  /** Turns 96 kHz audio on or off (op 32). Like op 27 it starts a trial and restarts the dongle; over Bluetooth it can be `tryLater`. */
  async setUsbHires(on: boolean): Promise<OpOutcome> {
    return this.runOp(HOST_OP_SET_USB_HIRES, (seq) => encodeSetUsbHiresRequest(seq, on));
  }

  /** `true` when GET_INFO carries the hide state (info_ver 9) and the firmware takes SET_USB_HIDE. */
  usbHideAvailable(): boolean {
    return this.session.statusStore.getSnapshot().info?.usbHide !== undefined && this.opAvailable(HOST_OP_SET_USB_HIDE);
  }

  /**
   * Turns "Hide USB audio" on or off, then re-reads GET_INFO so the page sees the saved value. Turning it off while the card
   * is hidden brings it back at once: the cable drops for a moment, which the page's reconnect grace expects.
   */
  async setUsbHide(on: boolean): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_SET_USB_HIDE, (seq) => encodeSetUsbHideRequest(seq, on));
    if (outcome.kind === "done") await this.session.refreshInfo();
    return outcome;
  }

  /** `true` when GET_INFO carries the Phone control byte (info_ver 11) and the firmware takes SET_PHONE_CONTROL: BLE control is built. */
  phoneControlAvailable(): boolean {
    return this.session.statusStore.getSnapshot().info?.phoneControl !== undefined && this.opAvailable(HOST_OP_SET_PHONE_CONTROL);
  }

  /**
   * Turns Phone control on or off, then re-reads GET_INFO. Over Bluetooth only Off is accepted (On is refused with `tryLater`),
   * and a successful Off drops this very link, so the caller must expect the session to end.
   */
  async setPhoneControl(on: boolean): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_SET_PHONE_CONTROL, (seq) => encodeSetPhoneControlRequest(seq, on));
    // Off over Bluetooth drops this very link as the dongle answers: a re-read would wait for a link that is not coming back.
    const endsLink = !on && this.session.transport.kind === "ble";
    if (outcome.kind === "done" && !endsLink) await this.session.refreshInfo();
    return outcome;
  }

  /** `true` when the library carries the phones tail and the firmware takes the pre-approval op. */
  phoneAllowAvailable(): boolean {
    return this.store.getSnapshot().snapshot?.phones !== undefined && this.opAvailable(HOST_OP_PHONE_ALLOW);
  }

  /** Opens the 60 s window in which the next phone that pairs needs no confirm on the dongle; refused while Phone control is Off. */
  async allowNextPhone(): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_PHONE_ALLOW, (seq) => encodePhoneAllowRequest(seq));
    if (outcome.kind === "done") await this.refreshLibrary();
    return outcome;
  }

  /** `true` when the firmware takes `PHONE_FORGET`. */
  phoneForgetAvailable(): boolean {
    return this.store.getSnapshot().snapshot?.phones !== undefined && this.opAvailable(HOST_OP_PHONE_FORGET);
  }

  /** Forgets one phone by its slot. Forgetting the phone this page runs on ends this link. */
  async forgetPhone(slot: number): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_PHONE_FORGET, (seq) => encodePhoneForgetRequest(seq, slot));
    if (outcome.kind === "done") await this.refreshLibrary();
    return outcome;
  }

  /** Forgets every phone, this one included when the page is on Bluetooth. */
  forgetAllPhones(): Promise<OpOutcome> {
    return this.forgetPhone(PHONE_FORGET_ALL);
  }

  /** `true` when the board advertises a configurable hardware button. */
  buttonAvailable(): boolean {
    return ((this.session.statusStore.getSnapshot().info?.features ?? 0) & INFO_FEATURE_HW_BUTTON) !== 0 && this.opAvailable(HOST_OP_SET_BUTTON_MAP);
  }

  /** `true` when the board can run the voice mode action (it has a headset mic). */
  voiceBoard(): boolean {
    return ((this.session.statusStore.getSnapshot().info?.features ?? 0) & INFO_FEATURE_VOICE) !== 0;
  }

  /** Stores the button's actions, then re-reads the library, which carries them. */
  async setButtonMap(map: ButtonMap): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_SET_BUTTON_MAP, (seq) => encodeSetButtonMapRequest(seq, map));
    if (outcome.kind === "done") await this.refreshLibrary();
    return outcome;
  }

  /** `true` when the firmware lets a headphone's codec be chosen. */
  deviceCodecAvailable(): boolean {
    return this.opAvailable(HOST_OP_SET_DEVICE_CODEC);
  }

  /** Stores a headphone's codec (`0` = Automatic); the dongle reconnects it if that changes the live codec. */
  async setDeviceCodec(addr: string, codecId: number): Promise<OpOutcome> {
    const outcome = await this.runOp(HOST_OP_SET_DEVICE_CODEC, (seq) => encodeSetDeviceCodecRequest(seq, addr, codecId));
    if (outcome.kind === "done") await this.refreshLibrary();
    return outcome;
  }

  /** `true` when the firmware accepts the microphone switch. */
  voiceSwitchAvailable(): boolean {
    return this.opAvailable(HOST_OP_SET_VOICE_MODE);
  }

  /**
   * Turns the headset microphone on or off. Only ever called from a user's
   * click: sent once, never retried, re-sent on reconnect or remembered.
   */
  async setVoiceMode(on: boolean): Promise<OpOutcome> {
    return this.runOp(HOST_OP_SET_VOICE_MODE, (seq) => encodeSetVoiceModeRequest(seq, on));
  }

  /**
   * Call on the same cadence the caller already reads
   * `session.snapshotRef` (design section 6). Compares the latest
   * telemetry `extras.libraryRev` against what this controller already
   * fetched, and refreshes only on a change (or on the very first call) --
   * the whole point of a caller-provided revision rather than polling
   * `GET_LIBRARY` at 30Hz "just in case".
   */
  async checkForLibraryChange(): Promise<void> {
    if (!this.opsAvailable()) {
      if (this.store.getSnapshot().phase !== "unavailable") this.store.set({ phase: "unavailable", snapshot: null });
      return;
    }
    const rev = this.session.snapshotRef.current?.extras?.libraryRev;
    if (rev === undefined) return;
    if (this.lastKnownRev !== null && rev === this.lastKnownRev) return;
    await this.refreshLibrary();
  }

  /** Unconditionally re-fetches `GET_LIBRARY` and updates `store`. */
  async refreshLibrary(): Promise<void> {
    if (!this.opsAvailable()) return;
    if (this.store.getSnapshot().phase !== "ready") this.store.set({ phase: "loading", snapshot: this.store.getSnapshot().snapshot });
    try {
      const bytes = await this.session.enqueueCommand(async () => {
        const view = await this.session.transport.controlIn(PL_CFG_REQ_GET_LIBRARY, 0, 1536);
        return new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
      });
      const snapshot = decodeLibrarySnapshot(bytes);
      if (!snapshot) {
        this.store.set({ phase: "error", snapshot: this.store.getSnapshot().snapshot });
        return;
      }
      this.lastKnownRev = snapshot.libraryRev;
      this.store.set({ phase: "ready", snapshot });
    } catch {
      this.store.set({ phase: "error", snapshot: this.store.getSnapshot().snapshot });
    }
  }

  /**
   * Creates (`existing` omitted) or updates (`existing` given) an effect.
   * `confirmed` in a `"queued"` result is `true` only once a subsequent
   * `GET_LIBRARY` shows `persisted_seq` has advanced to (at least) what
   * this save produced -- design section 6: "DONE on SAVE means queued,
   * not persisted... Saved when that id's persisted_seq in the library
   * passes the op status's persisted_seq." A `false` after
   * `saveConfirmTimeoutMs` reads as "not confirmed" per that same section,
   * not as a failure -- the save may still land.
   */
  async saveEffect(preset: Preset, existing?: { id: number; baseSeq: number }, opts?: { deferConfirm?: boolean }): Promise<SaveOutcome> {
    const blob = this.encodeForDevice(preset);
    const id = existing?.id ?? 0;
    const baseSeq = existing?.baseSeq ?? 0;
    const outcome = await this.runOp(HOST_OP_SAVE_EFFECT, (seq) => encodeSaveEffectRequest(seq, id, baseSeq, blob));
    if (outcome.kind !== "done") return outcome;

    const effectId = outcome.status.effectId;
    const persistedSeq = outcome.status.persistedSeq;
    if (opts?.deferConfirm) {
      // Over Bluetooth every read costs connection intervals (a library read is several), and the op ack already says
      // "queued": hand the page its answer now and run the persisted check behind it.
      const confirmation = this.waitForPersisted(effectId, persistedSeq, blob).catch(() => false);
      return { kind: "queued", effectId, persistedSeq, confirmed: false, confirmation };
    }
    const confirmed = await this.waitForPersisted(effectId, persistedSeq, blob);
    return { kind: "queued", effectId, persistedSeq, confirmed };
  }

  async deleteEffect(id: number, baseSeq: number): Promise<OpOutcome> {
    return this.runOp(HOST_OP_DELETE_EFFECT, (seq) => encodeDeleteEffectRequest(seq, id, baseSeq));
  }

  /** `effectId: 0` unassigns (Off). No `base_seq` -- design section 4: "Last writer wins, no base_seq (a pick is idempotent)." */
  async assign(addr: string, effectId: number): Promise<OpOutcome> {
    return this.runOp(HOST_OP_ASSIGN, (seq) => encodeAssignRequest(seq, addr, effectId));
  }

  /**
   * `effectId: 0` previews an unsaved draft. Arms the keepalive on success
   * (design section 7: coalesced at the caller's own rate, at most ~10/s --
   * this class does not itself rate-limit calls to `previewStart`, only the
   * background keepalive).
   *
   * While the document is hidden this refuses to send at all -- it records
   * `activePreview` so a return to the tab can resume it (`onVisibilityChange`),
   * but issues no `PREVIEW` traffic. This is the single gate every preview
   * send in the app must go through; a caller running its own resend loop
   * around this method would bypass it (see `EffectsTab`'s review fix on
   * this bead -- it used to run a parallel `setInterval` with no visibility
   * check at all).
   */
  async previewStart(effectId: number, preset: Preset, bypass: boolean): Promise<OpOutcome> {
    this.activePreview = { effectId, preset, bypass };
    if (this.isHidden()) {
      this.stopKeepalive();
      return { kind: "hidden" };
    }
    const outcome = await this.sendActivePreview();
    if (outcome.kind === "done" && !this.isHidden()) this.armKeepalive();
    return outcome;
  }

  /** Ends the host preview (design section 7: "leaving the editor sends PREVIEW_END"). */
  async previewEnd(): Promise<OpOutcome> {
    this.stopKeepalive();
    this.activePreview = null;
    return this.runOp(HOST_OP_PREVIEW_END, (seq) => encodePreviewEndRequest(seq));
  }

  /** `HOST_OP` `PARSE_APO` -- core does the parsing; this only round-trips the request/response (design section 4: "so JS implements neither the parser nor the suffix rule"). */
  async parseApo(name: string, apoText: string): Promise<OpOutcome> {
    return this.runOp(HOST_OP_PARSE_APO, (seq) => encodeParseApoRequest(seq, name, apoText));
  }

  // --- Preview keepalive ---------------------------------------------

  private armKeepalive(): void {
    this.stopKeepalive();
    this.previewTimer = this.setIntervalFn(() => {
      if (this.activePreview && !this.isHidden()) void this.sendActivePreview();
    }, this.opts.previewKeepaliveMs);
  }

  private stopKeepalive(): void {
    if (this.previewTimer !== undefined) {
      this.clearIntervalFn(this.previewTimer);
      this.previewTimer = undefined;
    }
  }

  private async sendActivePreview(): Promise<OpOutcome> {
    const preview = this.activePreview;
    if (!preview) return { kind: "unavailable" };
    const blob = this.encodeForDevice(preview.preset);
    return this.runOp(HOST_OP_PREVIEW, (seq) => encodePreviewRequest(seq, preview.effectId, blob, preview.bypass));
  }

  private onVisibilityChange(): void {
    if (this.isHidden()) {
      // Design section 7: "tab hidden (polling stops) ... audio reverts
      // within 2s. The draft stays in the page." Stop sending, but keep
      // `activePreview` so a return to the tab can resume it.
      this.stopKeepalive();
      return;
    }
    if (this.activePreview) {
      void this.sendActivePreview().then((outcome) => {
        if (outcome.kind === "done") this.armKeepalive();
      });
    }
  }

  private isHidden(): boolean {
    return this.visibilityDocument?.hidden ?? false;
  }

  // --- HOST_OP / GET_OP_STATUS plumbing -------------------------------

  private async runOp(op: number, buildRequest: (seq: number) => Uint8Array): Promise<OpOutcome> {
    if (!this.opAvailable(op)) return { kind: "unavailable" };
    let result;
    try {
      result = await sendHostOp(this.session, op, buildRequest, { ...this.opts, now: this.now });
    } catch (err) {
      if (err instanceof BleRefusedError) return { kind: "tryLater" };
      throw err;
    }

    if (result === "timeout") return { kind: "timeout" };
    if (result.state === "rejected") {
      if (result.error === OpError.Conflict) return { kind: "conflict", currentPersistedSeq: result.persistedSeq };
      if (result.error === OpError.EditorOpen) return { kind: "editorOpen" };
      return { kind: "rejected", error: result.error };
    }
    return { kind: "done", status: result };
  }

  private async waitForPersisted(effectId: number, expectedSeq: number, expectedBlob: Uint8Array): Promise<boolean> {
    const deadline = this.now() + this.opts.saveConfirmTimeoutMs;
    for (;;) {
      await this.refreshLibrary();
      const snap = this.store.getSnapshot().snapshot;
      const effect = snap?.effects.find((e) => e.id === effectId);
      if (effect && effect.persistedSeq >= expectedSeq) {
        // Belt-and-braces per design section 6: "A refusal arrives as the
        // truth echo (old blob...)". If persisted_seq is at least what we
        // expect but the encoded blob differs, treat as not-yet-confirmed
        // (a later save may have already advanced it further, which is
        // fine -- that's still confirmation of THIS controller's write
        // only when the content matches).
        const encoded = encodePresetBlob(effect.preset);
        if (bytesEqual(encoded, expectedBlob)) return true;
      }
      if (this.now() >= deadline) return false;
      await sleep(this.opts.confirmPollMs);
    }
  }
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}
