// Dev-only (`import.meta.env.DEV`): `?fakeBackup=<scenario>` drives the real
// Backup / Restore UI against a scripted `FakeBackupDevice`, so every state
// of the UX spec (sec 5-6) can be screenshotted headlessly. `auto` says how
// far the page should drive the flow by itself on load (a one-shot headless
// load cannot click). Not part of the shipped bundle: CompanionApp reaches this
// file only through a dynamic import behind `import.meta.env.DEV`.
import { BACKUP_FAKE_OP_MASK, FakeBackupDevice } from "../transport/fakeBackup";
import type { FakeBackupOptions } from "../transport/fakeBackup";
import { HOST_OP_RESTORE_STATUS, OpError, encodeRestoreAbortRequest } from "../proto/ops";
import { HOST_OP_RESTORE_APPLY, HOST_OP_SET_BRIGHTNESS, HOST_OP_SET_DEVICE_CODEC } from "../proto/ops";
import type { HomeSnapshot } from "../proto/telemetry";
import { emptyLibrarySnapshot } from "../proto/library";
import type { LibrarySnapshot, Preset } from "../proto/library";
import { base64ToBytes, buildBackupFile, serializeBackupFile } from "../proto/backupFile";
import { BACKUP_GOLDEN_B64 } from "./backupGoldenImage";

export const SCENARIOS = [
  "idle",
  "cards",
  "button",
  "old",
  "review",
  "reviewMixed",
  "emptyBoard",
  "editor",
  "newerFirmware",
  "upToDate",
  "storeFull",
  "deviceBusy",
  "invalid",
  "applying",
  "done",
  "partial",
  "conflictOnce",
  "noSessionOnce",
  "transportMidApply",
] as const;
export type Scenario = (typeof SCENARIOS)[number];

export interface ScenarioSetup {
  device: FakeBackupDevice;
  library: LibrarySnapshot;
  /** `deviceEditorOpen` telemetry flag. */
  editorOpen: boolean;
  /** How far to drive the flow after the Settings view mounts. */
  auto: "none" | "review" | "confirm";
  /** A backup file's text to feed the picker path. */
  fileText: () => Promise<string>;
}

const WARM: Preset = { name: "Warm", crossfeed: "weak", preamp: { kind: "auto" }, eqLocked: true, bands: [{ kind: "lowShelf", freqHalfHz: 200, gainCdb: 200, qMilli: 700 }] };

/** RESTORE_PLAN payload: counts, decisions, token (see `decodeRestorePlan`). */
export function planPayload(o: { settings: number; create: number; overwrite: number; devNew: number; devUpd: number; needPair: number; skipped?: number; decisions: number[]; token?: number }): Uint8Array {
  const token = o.token ?? 0xbde6;
  return Uint8Array.from([o.settings, o.create, o.overwrite, o.devNew, o.devUpd, o.needPair, o.skipped ?? 0, 0, o.decisions.length, ...o.decisions, token & 0xff, token >> 8]);
}

class ScenarioDevice extends FakeBackupDevice {
  private failApply: "conflict" | "noSession" | null;
  private opReads = 0;
  private readonly stallAfterStatusReads: number | null;

  constructor(opts: FakeBackupOptions, extra: { failApplyOnce?: "conflict" | "noSession"; stallAfterStatusReads?: number }) {
    super(opts);
    this.failApply = extra.failApplyOnce ?? null;
    this.stallAfterStatusReads = extra.stallAfterStatusReads ?? null;
  }

  override async controlOut(bRequest: number, wValue: number, bytes: Uint8Array): Promise<void> {
    if (bytes[1] === HOST_OP_RESTORE_APPLY && this.failApply) {
      const kind = this.failApply;
      this.failApply = null;
      if (kind === "conflict") {
        const b = bytes.slice();
        b[4] ^= 1; // wrong plan token -> CONFLICT
        return super.controlOut(bRequest, wValue, b);
      }
      await super.controlOut(bRequest, wValue, encodeRestoreAbortRequest(bytes[2]!)); // lease expiry: staging gone
      return super.controlOut(bRequest, wValue, bytes); // -> NO_SESSION
    }
    if (bytes[1] === HOST_OP_RESTORE_STATUS && this.stallAfterStatusReads !== null && ++this.opReads > this.stallAfterStatusReads) {
      this.setStalled(true);
    }
    return super.controlOut(bRequest, wValue, bytes);
  }
}

export function parseScenario(value: string | null): Scenario | null {
  return (SCENARIOS as readonly string[]).includes(value ?? "") ? (value as Scenario) : null;
}

export function buildScenario(scenario: Scenario, makeSnapshot: (editorOpen: boolean) => HomeSnapshot): ScenarioSetup {
  const image = base64ToBytes(BACKUP_GOLDEN_B64);
  const lib: LibrarySnapshot = {
    ...emptyLibrarySnapshot(1),
    presetsReady: true,
    effects: [{ id: 1, persistedSeq: 1, preset: WARM }],
    devices: [{ addr: "02:00:00:00:00:FE", presetId: 1, connected: true, name: "Sony WH-1000XM5" }],
  };
  // `cards`: the Screen and Codec cards, which show only when the board reports a brightness and per-device codec lists.
  const cardsLib: LibrarySnapshot = { ...lib, brightness: 70, devices: lib.devices.map((d) => ({ ...d, codecPin: 0, codecs: 0b11110 })) };
  const library = scenario === "emptyBoard" ? { ...lib, effects: [], devices: [] } : scenario === "cards" ? cardsLib : lib;
  const migrate = planPayload({ settings: 3, create: 1, overwrite: 1, devNew: 2, devUpd: 0, needPair: 2, decisions: [1, 1] });
  const base: FakeBackupOptions = { image, planStatus: { payload: migrate }, latencyMs: 20, library, snapshot: () => makeSnapshot(scenario === "editor") };
  const extra: { failApplyOnce?: "conflict" | "noSession"; stallAfterStatusReads?: number } = {};
  let auto: ScenarioSetup["auto"] = "review";
  const slow = [Uint8Array.of(3, 1, 7, 0, 0, 0)];
  switch (scenario) {
    case "idle":
    case "cards":
    case "button":
    case "old":
      auto = "none";
      break;
    case "reviewMixed":
      base.planStatus = { payload: planPayload({ settings: 0, create: 1, overwrite: 1, devNew: 1, devUpd: 1, needPair: 1, decisions: [1, 2] }) };
      break;
    case "newerFirmware":
      base.planStatus = { payload: planPayload({ settings: 3, create: 1, overwrite: 1, devNew: 2, devUpd: 0, needPair: 2, skipped: 3, decisions: [1, 1] }) };
      break;
    case "upToDate":
      base.planStatus = { payload: planPayload({ settings: 0, create: 0, overwrite: 0, devNew: 0, devUpd: 0, needPair: 0, decisions: [2, 2] }) };
      break;
    case "storeFull":
      base.planStatus = { error: OpError.StoreFull, payload: Uint8Array.of(2, 1) };
      break;
    case "deviceBusy":
      base.planStatus = { error: OpError.DeviceBusy };
      break;
    case "invalid":
      base.planStatus = { error: OpError.GainRange, effectId: 2, line: 1, band: 0, value: 99 };
      break;
    case "applying":
      base.restoreStatuses = slow;
      auto = "confirm";
      break;
    case "done":
      base.restoreStatuses = [Uint8Array.of(4, 7, 7, 0, 0, 0)];
      auto = "confirm";
      break;
    case "partial":
      base.restoreStatuses = [Uint8Array.of(4, 7, 7, 1, 2, 1)];
      auto = "confirm";
      break;
    case "conflictOnce":
      extra.failApplyOnce = "conflict";
      base.restoreStatuses = [Uint8Array.of(4, 7, 7, 0, 0, 0)];
      auto = "confirm";
      break;
    case "noSessionOnce":
      extra.failApplyOnce = "noSession";
      base.restoreStatuses = [Uint8Array.of(4, 7, 7, 0, 0, 0)];
      auto = "confirm";
      break;
    case "transportMidApply":
      base.restoreStatuses = slow;
      extra.stallAfterStatusReads = 2;
      auto = "confirm";
      break;
    default:
      break;
  }
  if (scenario === "old") base.withoutBackupOps = true;
  // `button`: the headless board with one configurable button.
  if (scenario === "button") base.hwButton = true;
  // The two ops the cards need are not in the backup fake's default mask.
  if (scenario === "cards") {
    const opMask = BACKUP_FAKE_OP_MASK | (1 << HOST_OP_SET_BRIGHTNESS) | (1 << HOST_OP_SET_DEVICE_CODEC);
    base.info = { infoVer: 2, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "fake-1.0", v2: { libProto: 1, opProto: 1, mailboxLen: 1024, opMask, libraryMaxLen: 1536 } };
  }
  return {
    device: new ScenarioDevice(base, extra),
    library,
    editorOpen: scenario === "editor",
    auto,
    fileText: async () => serializeBackupFile(await buildBackupFile(image, { firmware: "0.9.3", now: new Date("2026-12-06T10:00:00Z") })),
  };
}
