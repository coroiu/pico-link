// Shared fixtures for the Backup / Restore tests: core's real golden image
// (2 effects Warm/Bright, 2 devices XM5/Pixel Buds), a loaded-file helper,
// and plan payload builders.
import { readFileSync } from "node:fs";
import path from "node:path";
import { buildBackupFile, parseBackupFile, serializeBackupFile } from "../proto/backupFile";
import type { LoadedBackup } from "../proto/backupFile";
import { FIXTURES_ROOT } from "./fixtures";
import { Session } from "../session/session";
import { FakeBackupDevice } from "../transport/fakeBackup";
import type { FakeBackupOptions } from "../transport/fakeBackup";
import { emptyHomeSnapshot } from "../proto/telemetry";
import { emptyLibrarySnapshot } from "../proto/library";
import type { LibrarySnapshot } from "../proto/library";
import { planPayload } from "../dev/backupScenarios";
import type { RestorePlanSummary } from "../session/backup";
import { decodeRestorePlan } from "../proto/ops";

export { planPayload };
export const golden = new Uint8Array(readFileSync(path.join(FIXTURES_ROOT, "backup", "backup-golden.bin")));
export const FAST = { opStatusPollMs: 0, applyPollMs: 0 };

export async function goldenFileText(): Promise<string> {
  return serializeBackupFile(await buildBackupFile(golden, { firmware: "0.9.3", now: new Date("2026-12-06T10:00:00Z") }));
}

export async function loadedGolden() {
  const l: LoadedBackup = await parseBackupFile(await goldenFileText());
  if (!l.ok) throw new Error("golden load");
  return l;
}

export const MIGRATE = planPayload({ settings: 3, create: 1, overwrite: 1, devNew: 2, devUpd: 0, needPair: 2, decisions: [1, 1] });

export function libraryWith(effectNames: string[], deviceCount = 0): LibrarySnapshot {
  return {
    ...emptyLibrarySnapshot(1),
    presetsReady: true,
    effects: effectNames.map((name, i) => ({ id: i + 1, persistedSeq: 1, preset: { name, crossfeed: "off" as const, preamp: { kind: "auto" as const }, eqLocked: false, bands: [] } })),
    devices: Array.from({ length: deviceCount }, (_, i) => ({ addr: `94:DB:56:54:7C:0${i}`, presetId: 0, connected: false, name: `D${i}` })),
  };
}

export function homeSnapshot(editorOpen = false, libraryRev = 1) {
  return { ...emptyHomeSnapshot(), snapSeq: 1, extras: { libraryRev, hostPreviewActive: false, deviceEditorOpen: editorOpen, deviceEditorEffectId: 0, presetsReady: true, codecFallbackReason: 0, radioRev: 0, batteryPercent: null } };
}

export async function startSession(dev: FakeBackupDevice): Promise<Session> {
  const session = new Session(dev, { now: () => 0, visibilityDocument: undefined });
  await session.start();
  return session;
}

export function fakeDevice(opts: FakeBackupOptions = {}): FakeBackupDevice {
  return new FakeBackupDevice({ image: golden, planStatus: { payload: MIGRATE }, library: libraryWith(["Warm"], 1), snapshot: () => homeSnapshot(), ...opts });
}

export function summaryOf(payload: Uint8Array, names: [string, string] = ["XM5", "Pixel Buds"]): RestorePlanSummary {
  const plan = decodeRestorePlan(payload)!;
  const devices = plan.deviceDecisions.map((decision, i) => ({ name: names[i]!, addr: `A${i}`, effect: null, decision, needsPairing: decision !== "updateBonded" }));
  return { plan, planToken: plan.planToken, devices, needPairing: devices.filter((d) => d.needsPairing).map((d) => d.name), skippedUnknown: plan.skippedUnknown };
}
