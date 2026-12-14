// Pure state machine for the Backup / Restore flow (UX spec sec 4-5), plus
// selectors. No IO: `BackupController` runs the S6 session functions and
// dispatches events here. Same split as `effects/importFlow.ts`.
import type { BackupFile, BackupFileError, LoadedBackup } from "../../proto/backupFile";
import type { RestoreStatus } from "../../proto/ops";
import type { BackupFailure, RestorePlanSummary } from "../../session/backup";
import type { FailurePhase } from "./backupCopy";

export type LoadedOk = Extract<LoadedBackup, { ok: true }>;
export interface HeldBackup {
  filename: string;
  loaded: LoadedOk;
}

export type RestoreState =
  | { kind: "idle" }
  | { kind: "fileError"; error: BackupFileError }
  | { kind: "checking"; filename: string }
  | { kind: "staging"; held: HeldBackup; forceNoBackup: boolean }
  | { kind: "review"; held: HeldBackup; plan: RestorePlanSummary; notice: boolean; backupFirst: boolean; forceNoBackup: boolean }
  | { kind: "storeFull"; held: HeldBackup; effectsOver: number; devicesOver: number }
  | { kind: "upToDate"; held: HeldBackup; plan: RestorePlanSummary }
  | { kind: "backingUp"; held: HeldBackup; plan: RestorePlanSummary }
  | { kind: "backupFailed"; held: HeldBackup; plan: RestorePlanSummary; failure: BackupFailure }
  | { kind: "applying"; held: HeldBackup | null; plan: RestorePlanSummary | null; done: number; total: number }
  | { kind: "done"; held: HeldBackup | null; plan: RestorePlanSummary | null; status: RestoreStatus }
  | { kind: "partial"; held: HeldBackup | null; plan: RestorePlanSummary | null; status: RestoreStatus }
  | { kind: "failed"; held: HeldBackup | null; plan: RestorePlanSummary | null; failure: BackupFailure; phase: FailurePhase };

export type RestoreEvent =
  | { type: "pick"; filename: string }
  | { type: "fileRejected"; error: BackupFileError }
  | { type: "fileLoaded"; held: HeldBackup }
  | { type: "restage"; forceNoBackup?: boolean }
  | { type: "planned"; plan: RestorePlanSummary; notice?: boolean }
  | { type: "storeFull"; effectsOver: number; devicesOver: number }
  | { type: "stageFailed"; failure: BackupFailure }
  | { type: "toggleBackupFirst" }
  | { type: "confirm"; backupFirst: boolean }
  | { type: "backupFailed"; failure: BackupFailure }
  | { type: "backupSaved" }
  | { type: "progress"; status: RestoreStatus }
  | { type: "applied"; status: RestoreStatus }
  | { type: "applyFailed"; failure: BackupFailure; phase: FailurePhase }
  | { type: "resumeStatus"; status: RestoreStatus }
  | { type: "reset" };

export const initialRestoreState: RestoreState = { kind: "idle" };

// --- selectors ----------------------------------------------------------------

export function totalChanges(plan: RestorePlanSummary): number {
  const p = plan.plan;
  return p.settingsChanged + p.effectsCreate + p.effectsOverwrite + p.devicesNew + p.devicesUpdate;
}

/** `true` when the review would offer nothing to restore. Unknown items alone do not count as a change. */
export function isUpToDate(plan: RestorePlanSummary): boolean {
  return totalChanges(plan) === 0;
}

/** Same counts and per-device decisions (the silent re-plan equality test). Tokens are expected to differ. */
function sameList(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

/** Same counts, decisions, device names and needs-pairing names (effect names come from the one held file, so counts decide their tags). Tokens differ. */
export function plansEqual(a: RestorePlanSummary, b: RestorePlanSummary): boolean {
  const x = a.plan;
  const y = b.plan;
  return (
    x.settingsChanged === y.settingsChanged &&
    x.effectsCreate === y.effectsCreate &&
    x.effectsOverwrite === y.effectsOverwrite &&
    x.devicesNew === y.devicesNew &&
    x.devicesUpdate === y.devicesUpdate &&
    x.devicesNeedPairing === y.devicesNeedPairing &&
    x.skippedUnknown === y.skippedUnknown &&
    x.deviceDecisions.length === y.deviceDecisions.length &&
    x.deviceDecisions.every((d, i) => d === y.deviceDecisions[i]) &&
    // The user-visible review: same needs-pairing names, same device names.
    sameList(a.needPairing, b.needPairing) &&
    sameList(
      a.devices.map((d) => d.name),
      b.devices.map((d) => d.name),
    )
  );
}

export interface EffectTag {
  name: string;
  tag: "new" | "replaces";
}

/**
 * Per-effect `new` / `replaces the one on this board` tags, computed by name
 * against the live library. `null` when the tallies disagree with the plan
 * (the library moved): the plan is the truth, show counts instead.
 */
export function effectTags(backupEffectNames: string[], libraryEffectNames: string[], plan: RestorePlanSummary): EffectTag[] | null {
  const live = new Set(libraryEffectNames);
  const tags = backupEffectNames.map<EffectTag>((name) => ({ name, tag: live.has(name) ? "replaces" : "new" }));
  const created = tags.filter((t) => t.tag === "new").length;
  if (created !== plan.plan.effectsCreate || tags.length - created !== plan.plan.effectsOverwrite) return null;
  return tags;
}

/** Names that need pairing, from a held plan; empty when unknown. */
export function pairingNames(plan: RestorePlanSummary | null): string[] {
  return plan?.needPairing ?? [];
}

/** Is a restore running or being staged (the Backup card disables itself)? */
export function isRestoreBusy(s: RestoreState): boolean {
  return s.kind === "staging" || s.kind === "backingUp" || s.kind === "applying";
}

// --- reducer ------------------------------------------------------------------

function heldOf(s: RestoreState): HeldBackup | null {
  return "held" in s ? s.held : null;
}

export function restoreReducer(s: RestoreState, e: RestoreEvent): RestoreState {
  switch (e.type) {
    case "pick":
      return s.kind === "idle" || s.kind === "fileError" || s.kind === "failed" || s.kind === "done" || s.kind === "partial" ? { kind: "checking", filename: e.filename } : s;
    case "fileRejected":
      return s.kind === "checking" ? { kind: "fileError", error: e.error } : s;
    case "fileLoaded":
      return s.kind === "checking" ? { kind: "staging", held: e.held, forceNoBackup: false } : s;
    case "restage": {
      const held = heldOf(s);
      if (!held || !(s.kind === "storeFull" || s.kind === "failed" || s.kind === "partial" || s.kind === "backupFailed" || s.kind === "review" || s.kind === "upToDate" || s.kind === "done")) return s;
      return { kind: "staging", held, forceNoBackup: e.forceNoBackup ?? false };
    }
    case "planned": {
      if (s.kind !== "staging" && s.kind !== "applying" && s.kind !== "backingUp") return s;
      const held = heldOf(s);
      if (!held) return s;
      if (isUpToDate(e.plan)) return { kind: "upToDate", held, plan: e.plan };
      const forceNoBackup = s.kind === "staging" ? s.forceNoBackup : false;
      return { kind: "review", held, plan: e.plan, notice: e.notice ?? false, backupFirst: !forceNoBackup, forceNoBackup };
    }
    case "storeFull": {
      const held = heldOf(s);
      return held && (s.kind === "staging" || s.kind === "applying") ? { kind: "storeFull", held, effectsOver: e.effectsOver, devicesOver: e.devicesOver } : s;
    }
    case "stageFailed":
      return s.kind === "staging" ? { kind: "failed", held: s.held, plan: null, failure: e.failure, phase: "before" } : s;
    case "toggleBackupFirst":
      return s.kind === "review" ? { ...s, backupFirst: !s.backupFirst } : s;
    case "confirm":
      if (s.kind === "review" || s.kind === "backupFailed") return e.backupFirst ? { kind: "backingUp", held: s.held, plan: s.plan } : { kind: "applying", held: s.held, plan: s.plan, done: 0, total: totalChanges(s.plan) };
      return s;
    case "backupFailed":
      return s.kind === "backingUp" ? { kind: "backupFailed", held: s.held, plan: s.plan, failure: e.failure } : s;
    case "backupSaved":
      return s.kind === "backingUp" ? { kind: "applying", held: s.held, plan: s.plan, done: 0, total: totalChanges(s.plan) } : s;
    case "progress":
      return s.kind === "applying" ? { ...s, done: e.status.done, total: e.status.total } : s;
    case "applied":
      if (s.kind !== "applying") return s;
      return e.status.failed > 0 ? { kind: "partial", held: s.held, plan: s.plan, status: e.status } : { kind: "done", held: s.held, plan: s.plan, status: e.status };
    case "applyFailed":
      return s.kind === "applying" ? { kind: "failed", held: s.held, plan: s.plan, failure: e.failure, phase: e.phase } : s;
    case "resumeStatus": {
      // Only meaningful when nothing is in flight on this page.
      if (s.kind === "applying" && e.status.state === "applying") return { ...s, done: e.status.done, total: e.status.total };
      if (s.kind !== "idle" && !(s.kind === "applying" && s.held === null)) return s;
      if (e.status.state === "applying") return { kind: "applying", held: null, plan: null, done: e.status.done, total: e.status.total };
      return s;
    }
    case "reset":
      return s.kind === "staging" || s.kind === "applying" || s.kind === "backingUp" ? s : { kind: "idle" };
  }
}

// --- Backup card ----------------------------------------------------------------

export type BackupCardState = { kind: "idle" } | { kind: "preparing" } | { kind: "saved"; filename: string; effectCount: number; deviceCount: number } | { kind: "failed"; failure: BackupFailure };

export type BackupCardEvent = { type: "start" } | { type: "saved"; file: BackupFile; filename: string } | { type: "failed"; failure: BackupFailure };

export function backupCardReducer(s: BackupCardState, e: BackupCardEvent): BackupCardState {
  switch (e.type) {
    case "start":
      return s.kind === "preparing" ? s : { kind: "preparing" };
    case "saved":
      return s.kind === "preparing" ? { kind: "saved", filename: e.filename, effectCount: e.file.contents.effects.length, deviceCount: e.file.contents.devices.length } : s;
    case "failed":
      return s.kind === "preparing" ? { kind: "failed", failure: e.failure } : s;
  }
}
