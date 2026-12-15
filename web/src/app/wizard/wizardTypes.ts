// Types of the update wizard's pure view-model (bead pico-link-hzhp.2, W1).
// Design: .planning/design/2026-12-09-update-wizard-viewmodel.md sec 2. No logic here.
import type { BoardContext, PackageState } from "../../session/packageController";
import type { UpdateState } from "../../session/updateController";
import type { EspCheckState } from "../../session/espController";
import type { ChangelogEntry, FirmwareManifest } from "../../update/sources";
import type { BoardId } from "../../update/binaryInfo";

export interface WizardIntent {
  /** The user (or an auto-open edge) opened the wizard. Plan / Start / Unsupported / Finish / Unfinished need it. */
  open: boolean;
  from: "settings" | "banner" | "connect" | "auto";
  /** Set by the Advanced or no-session "install from a file" path: rp-only run. */
  file: boolean;
  /** "Finish update" (E4) was clicked: esp states outside a package run belong to the wizard. */
  recoveryRun: boolean;
  /** pkg.resume() fell back to idle (stale record): Plan shows the "different release" note. */
  staleResume: boolean;
}

export interface WizardInput {
  pkg: PackageState;
  rp: UpdateState;
  esp: EspCheckState;
  manifest: FirmwareManifest | null;
  release: "loading" | "ready" | "unavailable";
  ctx: BoardContext;
  controllerDown: boolean;
  webUsb: boolean;
  /** The session rides Bluetooth: update, art, backup and the ESP update need the cable. */
  usbOnly?: boolean;
  intent: WizardIntent;
  /** ms spent in the current waitKey(input); 0 when waitKey is null. */
  waitedMs: number;
}

export type RowId = "release" | "firmware" | "controller" | "online";
export type RowStatus = "pending" | "active" | "done" | "skipped" | "needsYou" | "failed";
export interface WizardRow { id: RowId; status: RowStatus; label: string; note?: string; tone?: "warn" }

export type WizardProgress = { kind: "determinate"; percent: number } | { kind: "indeterminate" } | null;

export type GapId = "G1" | "G2" | "G3" | "G4" | "G5" | "G6" | "G7" | "G8";

export type PlanVariant = "update" | "current" | "repair" | "pimoroni" | "pimoroniCurrent" | "loading" | "unavailable";
export type ResultKind = "both" | "notOffered" | "noUpdater" | "recovery" | "file";

export type WizardScreen =
  | { kind: "hidden" }
  | { kind: "plan"; variant: PlanVariant; title: string; body: string; note?: string; changelog?: ChangelogEntry[] }
  | { kind: "start" }
  | { kind: "finish" }
  | { kind: "unfinished"; stage: "firmware" | "controller" }
  | { kind: "run"; title: string; gap: GapId | null }
  | { kind: "result"; result: ResultKind; title: string; lines: string[]; tone: "ok" | "warn" }
  | { kind: "fileReady"; name?: string; kb?: number; error?: string }  // a .uf2 was chosen (or refused), waiting for the start click
  | { kind: "unsupported" }
  | { kind: "usbOnly" };

export interface BoardLine { text: string; tone: "ink" | "accent" | "muted" | "warn" }

export type WizardActionId =
  | "start" | "chooseBootsel" | "chooseRunning" | "allowBootrom" | "confirmBoard"
  | "chipSwitch" | "chipKeep" | "restartWithoutUpdating" | "rpResume" | "rpDismiss" | "allowUpdater" | "finish"
  | "continueResume" | "discard" | "retryStart" | "retryController" | "connect"
  | "fileStart" | "chooseFile" | "refreshRelease" | "done" | "close";

export interface WizardAction {
  id: WizardActionId;
  label: string;
  role: "primary" | "secondary" | "tertiary";
  disabled?: boolean;
}

export interface WizardView {
  screen: WizardScreen;
  /** null on the unsupported screen: no board is meaningful there. */
  boardLine: BoardLine | null;
  rows: WizardRow[];
  phase: { text: string; hint?: string; tone?: "warn" } | null;
  progress: WizardProgress;
  failure: { message: string; boardState: string } | null;
  confirm: { why: "board" | "file"; boards: BoardId[] } | null;
  actions: WizardAction[];
  busy: boolean;
  writing: boolean;
  closable: boolean;
}

/** `confirmBoard` is the only action that takes an argument: the board the user picked. */
export type WizardActionArg = BoardId;

/**
 * The action-id -> call dispatch table (sec 2.1) as a type. `WizardModel` (W3) supplies one
 * implementation; a handler missing for any id is a compile error. The selector never calls these.
 */
export type WizardActionHandlers = { readonly [K in WizardActionId]: (arg?: WizardActionArg) => void | Promise<void> };
export type WizardDispatch = (id: WizardActionId, arg?: WizardActionArg) => void | Promise<void>;

/** Every action id, for the exhaustiveness test and for `Record`-style tables. */
export const WIZARD_ACTION_IDS: readonly WizardActionId[] = [
  "start", "chooseBootsel", "chooseRunning", "allowBootrom", "confirmBoard",
  "chipSwitch", "chipKeep", "restartWithoutUpdating", "rpResume", "rpDismiss", "allowUpdater", "finish",
  "continueResume", "discard", "retryStart", "retryController", "connect",
  "fileStart", "chooseFile", "refreshRelease", "done", "close",
];
