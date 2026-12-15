import { describe, expect, it } from "vitest";
import type { PackageState } from "../../session/packageController";
import type { UpdateState } from "../../session/updateController";
import type { EspCheckState } from "../../session/espController";
import type { FirmwareManifest } from "../../update/sources";
import {
  FALLBACK_MS, WIZARD_ACTION_IDS, autoOpenReason, updateAvailable, waitKey, wizardView,
  type BoardLine, type GapId, type PlanVariant, type ResultKind, type RowStatus, type WizardActionHandlers, type WizardActionId,
  type WizardInput, type WizardIntent, type WizardView,
} from "./wizardView";

const img = (version: string) => ({ file: "x.uf2", sha256: "0".repeat(64), size: 1, version });
const MANIFEST = { release: "v0.10.0", boards: { pico_link_hw: img("0.10.0"), pimoroni_plus2w: img("0.10.0") } } as unknown as FirmwareManifest;
const CUSTOM = { connected: true, espSupported: true, board: "custom", version: "0.9.2" } as const;
const NO_SESSION = { connected: false, espSupported: false, board: "unknown" } as const;
const PIM = { connected: true, espSupported: false, board: "other", version: "0.9.2" } as const;
const INTENT: WizardIntent = { open: false, from: "settings", file: false, recoveryRun: false, staleResume: false };
const BASE: WizardInput = {
  pkg: { kind: "idle" }, rp: { kind: "idle" }, esp: { kind: "idle" }, manifest: MANIFEST, release: "ready", ctx: CUSTOM,
  controllerDown: false, webUsb: true, intent: INTENT, waitedMs: 0,
};

type Entry = "E1" | "E2" | "E3" | "E4" | "E5" | "E6" | "E7" | "E8" | "run";
interface Case {
  name: string;
  entry: Entry;
  input: Partial<Omit<WizardInput, "intent">> & { intent?: Partial<WizardIntent> };
  expect: {
    screen: WizardView["screen"]["kind"];
    variant?: PlanVariant | ResultKind;
    /** one char per row: "+" done ">" active "." pending "-" skipped "?" needsYou "!" failed */
    rows?: string;
    board?: BoardLine["tone"];
    gap?: GapId | null;
    progress?: "det" | "indet" | null;
    primary?: WizardActionId | null;
    actions?: WizardActionId[];
    busy?: boolean;
    writing?: boolean;
    closable?: boolean;
    note?: boolean;
    hint?: boolean;
    phaseText?: string | null;
    /** exactly these action ids are disabled */
    disabled?: WizardActionId[];
  };
}

const merge = (c: Case["input"]): WizardInput => ({ ...BASE, ...c, intent: { ...INTENT, ...c.intent } }) as WizardInput;
const CH: Record<RowStatus, string> = { done: "+", active: ">", pending: ".", skipped: "-", needsYou: "?", failed: "!" };
const rowsOf = (v: WizardView) => v.rows.map((r) => CH[r.status]).join("");
const primaryOf = (v: WizardView) => v.actions.find((a) => a.role === "primary")?.id ?? null;

const OPEN = { open: true };
const fw = (plan: "update" | "not-offered" | "no-updater" = "update"): PackageState => ({ kind: "firmware", plan });
const ctl = (firmware: "updated" | "current" = "updated"): PackageState => ({ kind: "controller", firmware });
const done = (firmware: "updated" | "current", controller: "updated" | "current" | "not-offered" | "no-updater"): PackageState => ({ kind: "done", firmware, controller, release: "0.10.0" });
const prog = (phase: "preparing" | "erasing" | "writing" | "verifying" | "finalizing" | "rebooting", done = 50, total = 100): UpdateState => ({ kind: "updating", progress: { phase, done, total }, board: "pico_link_hw" });
const failedRp = (o: Partial<Extract<UpdateState, { kind: "failed" }>>): UpdateState => ({ kind: "failed", message: "boom", sector0Written: false, reason: "other", inBootsel: true, held: null, ...o });
const HELD = { held: {} as never };
const upd = (written: string[], rebooting: boolean): EspCheckState => ({ kind: "updated", written, skipped: [], rebooting });
const eprog: EspCheckState = { kind: "updating", progress: { phase: "writing", done: 62, total: 100 } };
const report = {} as never;

const CASES: Case[] = [
  // ---- Plan
  { name: "E2 plan update", entry: "E2", input: { intent: OPEN }, expect: { screen: "plan", variant: "update", rows: "....", primary: "start", actions: ["start", "close"], busy: false, closable: true, board: "ink" } },
  { name: "E1 plan current", entry: "E1", input: { intent: OPEN, ctx: { ...CUSTOM, version: "0.10.0" } }, expect: { screen: "plan", variant: "current", rows: "....", primary: "start" } },
  { name: "E3 plan repair, firmware current", entry: "E3", input: { intent: OPEN, controllerDown: true, ctx: { ...CUSTOM, version: "0.10.0" } }, expect: { screen: "plan", variant: "repair", rows: "....", primary: "start" } },
  { name: "E3 plan repair, firmware old", entry: "E3", input: { intent: OPEN, controllerDown: true }, expect: { screen: "plan", variant: "repair", rows: "....", primary: "start" } },
  { name: "plan Pimoroni update", entry: "E2", input: { intent: OPEN, ctx: PIM }, expect: { screen: "plan", variant: "pimoroni", rows: "...", primary: "start" } },
  { name: "plan Pimoroni current", entry: "E1", input: { intent: OPEN, ctx: { ...PIM, version: "0.10.0" } }, expect: { screen: "plan", variant: "pimoroniCurrent", rows: "", primary: "close", actions: ["close"] } },
  { name: "plan loading", entry: "E2", input: { intent: OPEN, release: "loading", manifest: null }, expect: { screen: "plan", variant: "loading", primary: "start", actions: ["start", "close"] } },
  { name: "plan unavailable", entry: "E2", input: { intent: OPEN, release: "unavailable", manifest: null }, expect: { screen: "plan", variant: "unavailable", primary: "refreshRelease", actions: ["refreshRelease", "close"] } },
  { name: "plan ready but manifest missing is unavailable", entry: "E2", input: { intent: OPEN, manifest: null }, expect: { screen: "plan", variant: "unavailable", primary: "refreshRelease" } },
  { name: "plan after stale resume carries a note", entry: "E5", input: { intent: { open: true, staleResume: true } }, expect: { screen: "plan", variant: "update", note: true } },
  // ---- Start / E8
  { name: "E6 start without session", entry: "E6", input: { intent: OPEN, ctx: NO_SESSION }, expect: { screen: "start", rows: "", primary: null, actions: ["chooseBootsel", "chooseRunning", "chooseFile", "close"], board: "muted" } },
  { name: "start while the release list loads: choosers disabled, reason shown", entry: "E6", input: { intent: OPEN, ctx: NO_SESSION, release: "loading", manifest: null }, expect: { screen: "start", actions: ["chooseBootsel", "chooseRunning", "chooseFile", "close"], phaseText: "Checking for the latest release...", disabled: ["chooseBootsel", "chooseRunning"] } },
  { name: "start with the release list unavailable: choosers disabled, Retry offered", entry: "E6", input: { intent: OPEN, ctx: NO_SESSION, release: "unavailable", manifest: null }, expect: { screen: "start", actions: ["chooseBootsel", "chooseRunning", "refreshRelease", "chooseFile", "close"], phaseText: "Could not reach the release list. Check your connection.", disabled: ["chooseBootsel", "chooseRunning"] } },
  { name: "start with release ready but no manifest is unavailable", entry: "E6", input: { intent: OPEN, ctx: NO_SESSION, manifest: null }, expect: { screen: "start", disabled: ["chooseBootsel", "chooseRunning"] } },
  { name: "start with the release list ready: choosers enabled, no reason", entry: "E6", input: { intent: OPEN, ctx: NO_SESSION }, expect: { screen: "start", disabled: [], phaseText: null } },
  { name: "E7 start, running without session", entry: "E7", input: { intent: OPEN, ctx: { ...NO_SESSION, runningWithoutSession: true } }, expect: { screen: "start", primary: null, actions: ["chooseBootsel", "chooseRunning", "chooseFile", "close"] } },
  { name: "E8 unsupported", entry: "E8", input: { intent: OPEN, webUsb: false }, expect: { screen: "unsupported", primary: "close" } },
  { name: "E8 unsupported but closed is hidden", entry: "E8", input: { webUsb: false }, expect: { screen: "hidden" } },
  // ---- Row 1-2
  { name: "preparing", entry: "run", input: { pkg: { kind: "preparing" } }, expect: { screen: "run", rows: ">...", gap: null, progress: "indet", primary: null, actions: [], busy: true, closable: false, board: "ink" } },
  { name: "rp idle under firmware (transient)", entry: "run", input: { pkg: fw(), rp: { kind: "idle" } }, expect: { screen: "run", rows: "+>..", progress: "indet", busy: true } },
  { name: "rp ready under firmware (transient)", entry: "run", input: { pkg: fw(), rp: { kind: "ready", name: "x", image: {} as never } }, expect: { screen: "run", rows: "+>..", busy: true } },
  { name: "rp downloading", entry: "run", input: { pkg: fw(), rp: { kind: "downloading", version: "0.10.0" } }, expect: { screen: "run", rows: ">...", progress: "indet", busy: true } },
  { name: "G1 restarting into update mode", entry: "run", input: { pkg: fw(), rp: { kind: "restarting" } }, expect: { screen: "run", rows: "+>..", gap: "G1", board: "accent", progress: "indet", primary: null, busy: true } },
  { name: "G1 fallback needContinue", entry: "run", input: { pkg: fw(), rp: { kind: "needContinue" } }, expect: { screen: "run", rows: "+?..", gap: "G1", board: "accent", progress: null, primary: "allowBootrom", actions: ["allowBootrom", "restartWithoutUpdating"], busy: true } },
  { name: "needConfirm board", entry: "run", input: { pkg: fw(), rp: { kind: "needConfirm", why: "board", boards: ["pico_link_hw", "pimoroni_plus2w"] } }, expect: { screen: "run", rows: "+?..", primary: "confirmBoard", actions: ["confirmBoard", "restartWithoutUpdating"], board: "accent" } },
  { name: "needChip", entry: "run", input: { pkg: fw(), ctx: PIM, rp: { kind: "needChip", keep: "pimoroni_plus2w", canSwitch: true, chose: false } }, expect: { screen: "run", rows: "+?.", primary: "chipSwitch", actions: ["chipSwitch", "chipKeep", "restartWithoutUpdating"], board: "accent", hint: true } },
  { name: "needChip, nothing to switch to", entry: "run", input: { rp: { kind: "needChip", keep: "pimoroni_plus2w", canSwitch: false, chose: true }, ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: "?.", primary: "restartWithoutUpdating", actions: ["restartWithoutUpdating", "chipKeep"] } },
  { name: "G2 updating: erasing", entry: "run", input: { pkg: fw(), rp: prog("erasing") }, expect: { screen: "run", rows: "+>..", gap: "G2", progress: "det", actions: [], busy: true, writing: true, closable: false, board: "accent" } },
  { name: "G2 updating: writing", entry: "run", input: { pkg: fw(), rp: prog("writing") }, expect: { screen: "run", gap: "G2", progress: "det", writing: true } },
  { name: "G2 updating: verifying", entry: "run", input: { pkg: fw(), rp: prog("verifying") }, expect: { screen: "run", gap: "G2", progress: "det", writing: true } },
  { name: "G2 updating: finalizing with unknown total", entry: "run", input: { pkg: fw(), rp: prog("finalizing", 0, 0) }, expect: { screen: "run", gap: "G2", progress: "indet", writing: true } },
  { name: "rp done under firmware (transient)", entry: "run", input: { pkg: fw(), rp: { kind: "done", board: "pico_link_hw" } }, expect: { screen: "run", rows: "+>..", progress: "indet", board: "accent" } },
  { name: "rp failed, held", entry: "run", input: { pkg: fw(), rp: failedRp(HELD) }, expect: { screen: "run", rows: "+!..", primary: "rpResume", actions: ["rpResume", "restartWithoutUpdating"], busy: true, board: "accent" } },
  { name: "rp failed, wrong board", entry: "run", input: { pkg: fw(), rp: failedRp({ reason: "board" }) }, expect: { screen: "run", rows: "+!..", primary: "restartWithoutUpdating", actions: ["restartWithoutUpdating", "rpDismiss"] } },
  { name: "rp failed, inBootsel not held", entry: "run", input: { pkg: fw(), rp: failedRp({}) }, expect: { screen: "run", rows: "+!..", primary: "restartWithoutUpdating", actions: ["restartWithoutUpdating", "rpDismiss"] } },
  { name: "rp failed, not in bootsel", entry: "run", input: { pkg: fw(), rp: failedRp({ inBootsel: false }) }, expect: { screen: "run", rows: "+!..", primary: "rpDismiss", actions: ["rpDismiss"], board: "ink" } },
  { name: "rp idle.rebooting (restart without updating)", entry: "run", input: { pkg: fw(), rp: { kind: "idle", rebooting: true } }, expect: { screen: "run", rows: "+>..", gap: null, board: "accent", progress: "indet", busy: true } },
  // ---- Gaps
  { name: "G3 before fallback", entry: "run", input: { pkg: { kind: "switching", plan: "update" }, ctx: NO_SESSION }, expect: { screen: "run", rows: "++>.", gap: "G3", progress: "indet", primary: null, board: "accent", busy: true } },
  { name: "G3 after fallback", entry: "run", input: { pkg: { kind: "switching", plan: "update" }, ctx: NO_SESSION, waitedMs: FALLBACK_MS }, expect: { screen: "run", rows: "++>.", gap: "G3", primary: "connect", actions: ["connect", "close"], busy: false, closable: true, board: "warn" } },
  { name: "G3 board already back (no timer)", entry: "run", input: { pkg: { kind: "switching", plan: "update" }, waitedMs: FALLBACK_MS }, expect: { screen: "run", rows: "++>.", gap: "G3", primary: null, board: "ink" } },
  { name: "G3 plan not-offered", entry: "run", input: { pkg: { kind: "switching", plan: "not-offered" }, ctx: NO_SESSION }, expect: { screen: "run", rows: "++->", gap: "G3" } },
  { name: "G3 Pimoroni has no chip row", entry: "run", input: { pkg: { kind: "switching", plan: "no-updater" }, ctx: { connected: false, espSupported: false, board: "other" } }, expect: { screen: "run", rows: "++>", gap: "G3" } },
  { name: "G3 Pico 2 W has no chip row", entry: "run", input: { pkg: { kind: "switching", plan: "no-updater" }, ctx: { connected: false, espSupported: false, board: "pico2w" } }, expect: { screen: "run", rows: "++>", gap: "G3" } },
  { name: "E4 recovery inside switching", entry: "E4", input: { pkg: { kind: "switching", plan: "update" }, esp: { kind: "recovery" }, ctx: NO_SESSION, waitedMs: FALLBACK_MS }, expect: { screen: "run", rows: "++?.", gap: null, primary: "finish", actions: ["finish"], board: "accent", busy: true } },
  { name: "G4 entering updater", entry: "run", input: { pkg: ctl(), esp: { kind: "entering" } }, expect: { screen: "run", rows: "++>.", gap: "G4", board: "accent", progress: "indet", primary: null, busy: true } },
  { name: "G4 fallback needAllow", entry: "run", input: { pkg: ctl(), esp: { kind: "needAllow" } }, expect: { screen: "run", rows: "++?.", gap: "G4", progress: null, primary: "allowUpdater", actions: ["allowUpdater"], hint: false } },
  { name: "G4 needAllow with wrong-pick error", entry: "run", input: { pkg: ctl(), esp: { kind: "needAllow", error: "Wrong device" } }, expect: { screen: "run", primary: "allowUpdater", hint: true } },
  { name: "esp identifying", entry: "run", input: { pkg: ctl(), esp: { kind: "identifying" } }, expect: { screen: "run", rows: "++>.", progress: "indet", board: "accent" } },
  { name: "G5 esp updating", entry: "run", input: { pkg: ctl(), esp: eprog }, expect: { screen: "run", rows: "++>.", gap: "G5", progress: "det", actions: [], busy: true, writing: true, board: "accent" } },
  { name: "G5 esp updating before the board is open", entry: "run", input: { pkg: ctl(), esp: { kind: "updating", progress: null } }, expect: { screen: "run", gap: "G5", progress: "indet", writing: true } },
  { name: "G5 firmware current row is skipped", entry: "run", input: { pkg: ctl("current"), esp: eprog }, expect: { screen: "run", rows: "+->." } },
  { name: "esp idle under controller (transient)", entry: "run", input: { pkg: ctl(), esp: { kind: "idle" } }, expect: { screen: "run", rows: "++>.", progress: "indet" } },
  { name: "esp result under controller", entry: "run", input: { pkg: ctl(), esp: { kind: "result", report, rebooting: false } }, expect: { screen: "run", rows: "++>." } },
  { name: "esp recovery under controller", entry: "run", input: { pkg: ctl(), esp: { kind: "recovery" } }, expect: { screen: "run", rows: "++?.", primary: "finish" } },
  { name: "esp failed under controller (transient)", entry: "run", input: { pkg: ctl(), esp: { kind: "failed", message: "esp says no", rebooting: false } }, expect: { screen: "run", rows: "++!.", actions: [], busy: true } },
  { name: "G6 before fallback", entry: "run", input: { pkg: ctl(), esp: upd(["app"], true), ctx: NO_SESSION }, expect: { screen: "run", rows: "+++>", gap: "G6", board: "accent", progress: "indet", primary: null, busy: true } },
  { name: "G6 after fallback", entry: "run", input: { pkg: ctl(), esp: upd(["app"], true), ctx: NO_SESSION, waitedMs: FALLBACK_MS }, expect: { screen: "run", rows: "+++>", gap: "G6", board: "warn", primary: "connect", actions: ["connect", "close"], busy: false, closable: true } },
  { name: "G7 updater could not be left", entry: "run", input: { pkg: ctl(), esp: upd(["app"], false), ctx: NO_SESSION }, expect: { screen: "run", rows: "+++>", gap: "G7", board: "accent", primary: null, progress: "indet" } },
  { name: "G7 has no UI timer", entry: "run", input: { pkg: ctl(), esp: upd(["app"], false), ctx: NO_SESSION, waitedMs: FALLBACK_MS }, expect: { screen: "run", gap: "G7", board: "accent", primary: null } },
  { name: "G6 held result, nothing written", entry: "run", input: { pkg: done("current", "current"), esp: upd([], true), ctx: NO_SESSION }, expect: { screen: "run", rows: "+--> ".trim(), gap: "G6", board: "accent" } },
  { name: "G6 held result after fallback", entry: "run", input: { pkg: done("updated", "updated"), esp: upd(["app"], true), ctx: NO_SESSION, waitedMs: FALLBACK_MS }, expect: { screen: "run", rows: "+++>", gap: "G6", primary: "connect", actions: ["connect", "close"], busy: false, closable: true, board: "warn" } },
  { name: "G7 held result", entry: "run", input: { pkg: done("updated", "updated"), esp: upd(["app"], false), ctx: NO_SESSION }, expect: { screen: "run", gap: "G7", primary: null } },
  { name: "G8 not-offered before fallback", entry: "run", input: { pkg: done("updated", "not-offered"), ctx: NO_SESSION }, expect: { screen: "run", rows: "++->", gap: "G8", board: "accent", progress: "indet", primary: null } },
  { name: "G8 not-offered after fallback", entry: "run", input: { pkg: done("updated", "not-offered"), ctx: NO_SESSION, waitedMs: FALLBACK_MS }, expect: { screen: "run", gap: "G8", primary: "connect", actions: ["connect", "close"], busy: false, closable: true, board: "warn" } },
  { name: "G8 no-updater drops the chip row", entry: "run", input: { pkg: done("updated", "no-updater"), ctx: NO_SESSION }, expect: { screen: "run", rows: "++>", gap: "G8" } },
  { name: "G8 Pimoroni after fallback", entry: "run", input: { pkg: done("updated", "no-updater"), ctx: { connected: false, espSupported: false, board: "other" }, waitedMs: FALLBACK_MS }, expect: { screen: "run", rows: "++>", gap: "G8", primary: "connect", actions: ["connect", "close"], busy: false, closable: true } },
  // ---- E4 / E5
  { name: "E4 finish before click", entry: "E4", input: { esp: { kind: "recovery" }, ctx: NO_SESSION, intent: OPEN }, expect: { screen: "finish", rows: "?.", primary: "finish", actions: ["finish", "close"], board: "accent", busy: false } },
  { name: "E4 beats E5", entry: "E4", input: { pkg: { kind: "resume", stage: "controller" }, esp: { kind: "recovery" }, ctx: NO_SESSION, intent: OPEN }, expect: { screen: "finish", primary: "finish" } },
  { name: "E4 closed stays hidden", entry: "E4", input: { esp: { kind: "recovery" }, ctx: NO_SESSION }, expect: { screen: "hidden" } },
  { name: "recoveryRun: esp recovery still shows Finish", entry: "E4", input: { esp: { kind: "recovery" }, ctx: NO_SESSION, intent: { open: true, recoveryRun: true } }, expect: { screen: "finish" } },
  { name: "recoveryRun: idle is hidden", entry: "E4", input: { intent: { recoveryRun: true } }, expect: { screen: "hidden" } },
  { name: "recoveryRun: entering", entry: "E4", input: { esp: { kind: "entering" }, ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: ">.", gap: "G4", busy: true, primary: null } },
  { name: "recoveryRun: needAllow", entry: "E4", input: { esp: { kind: "needAllow" }, ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: "?.", primary: "allowUpdater" } },
  { name: "recoveryRun: identifying", entry: "E4", input: { esp: { kind: "identifying" }, ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: ">.", board: "accent" } },
  { name: "recoveryRun: updating", entry: "E4", input: { esp: eprog, ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: ">.", gap: "G5", progress: "det", busy: true, writing: true, actions: [] } },
  { name: "recoveryRun: result", entry: "E4", input: { esp: { kind: "result", report, rebooting: false }, ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: ">." } },
  { name: "recoveryRun: failed offers Finish again", entry: "E4", input: { esp: { kind: "failed", message: "link lost", rebooting: false }, ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: "!.", primary: "finish", actions: ["finish"], busy: false } },
  { name: "recoveryRun: G6 before fallback", entry: "E4", input: { esp: upd(["app"], true), ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: "+>", gap: "G6", board: "accent", primary: null } },
  { name: "recoveryRun: G6 after fallback", entry: "E4", input: { esp: upd(["app"], true), ctx: NO_SESSION, waitedMs: FALLBACK_MS, intent: { recoveryRun: true } }, expect: { screen: "run", gap: "G6", primary: "connect", actions: ["connect", "close"], busy: false, closable: true, board: "warn" } },
  { name: "recoveryRun: G7", entry: "E4", input: { esp: upd(["app"], false), ctx: NO_SESSION, intent: { recoveryRun: true } }, expect: { screen: "run", rows: "+>", gap: "G7" } },
  { name: "recoveryRun: result once the board is back", entry: "E4", input: { esp: upd(["app"], false), intent: { recoveryRun: true } }, expect: { screen: "result", variant: "recovery", rows: "++", primary: "done" } },
  { name: "E5 firmware stage", entry: "E5", input: { pkg: { kind: "resume", stage: "firmware" }, intent: OPEN }, expect: { screen: "unfinished", primary: "continueResume", actions: ["continueResume", "discard", "close"] } },
  { name: "E5 controller stage with session", entry: "E5", input: { pkg: { kind: "resume", stage: "controller" }, intent: OPEN }, expect: { screen: "unfinished", primary: "continueResume" } },
  { name: "E5 controller stage without session offers Connect", entry: "E5", input: { pkg: { kind: "resume", stage: "controller" }, ctx: NO_SESSION, intent: OPEN }, expect: { screen: "unfinished", primary: "connect", actions: ["connect", "discard", "close"] } },
  { name: "E5 closed stays hidden", entry: "E5", input: { pkg: { kind: "resume", stage: "firmware" } }, expect: { screen: "hidden" } },
  // ---- Result
  { name: "result both updated/updated", entry: "run", input: { pkg: done("updated", "updated") }, expect: { screen: "result", variant: "both", rows: "++++", primary: "done", actions: ["done"], busy: false, board: "ink" } },
  { name: "result both updated/current", entry: "run", input: { pkg: done("updated", "current") }, expect: { screen: "result", variant: "both", rows: "++-+" } },
  { name: "result both current/updated", entry: "run", input: { pkg: done("current", "updated") }, expect: { screen: "result", variant: "both", rows: "+-++" } },
  { name: "result both current/current", entry: "run", input: { pkg: done("current", "current") }, expect: { screen: "result", variant: "both", rows: "+--+" } },
  { name: "result notOffered", entry: "run", input: { pkg: done("updated", "not-offered") }, expect: { screen: "result", variant: "notOffered", rows: "++-+", primary: "done" } },
  { name: "result noUpdater", entry: "run", input: { pkg: done("updated", "no-updater") }, expect: { screen: "result", variant: "noUpdater", rows: "+++", primary: "done" } },
  { name: "result Pimoroni", entry: "run", input: { pkg: done("updated", "no-updater"), ctx: PIM }, expect: { screen: "result", variant: "noUpdater", rows: "+++" } },
  // ---- Failure
  { name: "failed prepare", entry: "run", input: { pkg: { kind: "failed", stage: "prepare", message: "No release", changed: false, retry: true } }, expect: { screen: "run", rows: "!...", primary: "retryStart", actions: ["retryStart", "close"], busy: false, closable: true } },
  { name: "failed firmware download", entry: "run", input: { pkg: { kind: "failed", stage: "firmware", message: "download", changed: false, retry: true } }, expect: { screen: "run", rows: "+!..", primary: "retryStart", actions: ["retryStart", "close"] } },
  { name: "failed controller, half-written: no Close", entry: "run", input: { pkg: { kind: "failed", stage: "controller", message: "link lost", changed: true, retry: true, halfWritten: true } }, expect: { screen: "run", rows: "++!.", primary: "retryController", actions: ["retryController"], busy: false, closable: false } },
  { name: "failed controller, untouched", entry: "run", input: { pkg: { kind: "failed", stage: "controller", message: "refused", changed: true, retry: true, halfWritten: false } }, expect: { screen: "run", rows: "++!.", primary: "retryController", actions: ["retryController", "close"], closable: true } },
  // ---- File runs
  { name: "file G1 restarting", entry: "run", input: { rp: { kind: "restarting" }, ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: ">.", gap: "G1", board: "accent", busy: true } },
  { name: "file needContinue", entry: "run", input: { rp: { kind: "needContinue" }, ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: "?.", primary: "allowBootrom" } },
  { name: "file needConfirm (file names no board)", entry: "run", input: { rp: { kind: "needConfirm", why: "file", boards: ["pico_link_hw"] }, ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: "?.", primary: "confirmBoard", actions: ["confirmBoard", "rpDismiss"] } },
  { name: "file updating", entry: "run", input: { rp: prog("writing"), ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: ">.", gap: "G2", progress: "det", actions: [], writing: true, busy: true } },
  { name: "file failed", entry: "run", input: { rp: failedRp(HELD), ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: "!.", primary: "rpResume" } },
  { name: "file G8 before fallback", entry: "run", input: { rp: { kind: "done", board: "pico_link_hw" }, ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: "+>", gap: "G8", board: "accent", primary: null } },
  { name: "file G8 after fallback", entry: "run", input: { rp: { kind: "done", board: "pico_link_hw" }, ctx: NO_SESSION, waitedMs: FALLBACK_MS, intent: { file: true } }, expect: { screen: "run", gap: "G8", primary: "connect", actions: ["connect", "close"], busy: false, closable: true, board: "warn" } },
  { name: "file idle.rebooting G8", entry: "run", input: { rp: { kind: "idle", rebooting: true }, ctx: NO_SESSION, intent: { file: true } }, expect: { screen: "run", rows: "+>", gap: "G8" } },
  { name: "file result once connected", entry: "run", input: { rp: { kind: "done", board: "pico_link_hw" }, intent: { file: true } }, expect: { screen: "result", variant: "file", rows: "++", primary: "done" } },
  // ---- File chosen (W3): rp "ready" under intent.file
  { name: "file ready, board connected", entry: "run", input: { rp: { kind: "ready", name: "a.uf2", image: { data: new Uint8Array(2048) } as never }, intent: { open: true, file: true } }, expect: { screen: "fileReady", primary: "fileStart", actions: ["fileStart", "chooseFile", "done"], rows: "" } },
  { name: "file ready, no session asks where the board is", entry: "E6", input: { rp: { kind: "ready", name: "a.uf2", image: { data: new Uint8Array(2048) } as never }, ctx: NO_SESSION, intent: { open: true, file: true } }, expect: { screen: "fileReady", primary: null, actions: ["chooseBootsel", "chooseRunning", "chooseFile", "done"] } },
  { name: "file refused shows the error and offers another file", entry: "E6", input: { rp: { kind: "idle", error: "Not a UF2 file" }, ctx: NO_SESSION, intent: { open: true, file: true } }, expect: { screen: "fileReady", primary: "chooseFile", actions: ["chooseFile", "done"] } },
  // ---- Hidden
  { name: "idle and closed is hidden", entry: "run", input: {}, expect: { screen: "hidden", actions: [], busy: false } },
  { name: "file intent with idle rp is hidden", entry: "run", input: { intent: { file: true } }, expect: { screen: "hidden" } },
  { name: "esp activity outside a wizard run is not ours", entry: "run", input: { esp: eprog }, expect: { screen: "hidden", writing: false } },
];

describe("plan changelog (bead pico-link-isl3)", () => {
  const e = (version: string) => ({ version, sections: [{ title: "Added", items: [`${version} thing`] }] });
  const withLog = { ...MANIFEST, changelog: [e("0.10.0"), e("0.9.5"), e("0.9.2"), e("0.9.0")] } as FirmwareManifest;
  const changelogOf = (v: WizardView) => (v.screen.kind === "plan" ? v.screen.changelog?.map((x) => x.version) : undefined);

  it("update plan lists the releases after the installed one, up to the target", () => {
    expect(changelogOf(wizardView(merge({ intent: OPEN, manifest: withLog })))).toEqual(["0.10.0", "0.9.5"]);
  });
  it("Pimoroni-only update plan gets notes too", () => {
    expect(changelogOf(wizardView(merge({ intent: OPEN, manifest: withLog, ctx: PIM })))).toEqual(["0.10.0", "0.9.5"]);
  });
  it("an old manifest with no changelog gives a plan with no changelog key", () => {
    const v = wizardView(merge({ intent: OPEN }));
    expect(v.screen.kind === "plan" && "changelog" in v.screen).toBe(false);
  });
  it("no notes when the firmware is already the release", () => {
    expect(changelogOf(wizardView(merge({ intent: OPEN, manifest: withLog, ctx: { ...CUSTOM, version: "0.10.0" } })))).toBeUndefined();
  });
  it("an unknown installed version shows only the target's notes", () => {
    expect(changelogOf(wizardView(merge({ intent: OPEN, manifest: withLog, ctx: { ...CUSTOM, version: "dev" } })))).toEqual(["0.10.0"]);
  });
});

describe("W2 review carry-overs", () => {
  it("repair with the main firmware already at the release does not say 'v0.10.0 -> v0.10.0'", () => {
    const v = wizardView(merge({ intent: OPEN, controllerDown: true, ctx: { ...CUSTOM, version: "0.10.0" } }));
    expect(v.rows.find((r) => r.id === "firmware")?.note).toBe("Already this release, not rewritten");
  });
  it("repair with an old main firmware still shows the version step", () => {
    const v = wizardView(merge({ intent: OPEN, controllerDown: true }));
    expect(v.rows.find((r) => r.id === "firmware")?.note).toBe("v0.9.2 -> v0.10.0");
  });
  it("the unsupported screen carries no board line", () => {
    const v = wizardView(merge({ intent: OPEN, webUsb: false }));
    expect(v.screen.kind).toBe("unsupported");
    expect(v.boardLine).toBeNull();
  });
});

describe("wizardView table", () => {
  it.each(CASES.map((c) => [c.name, c] as const))("%s", (_n, c) => {
    const v = wizardView(merge(c.input));
    const e = c.expect;
    expect(v.screen.kind).toBe(e.screen);
    if (e.variant !== undefined) expect("variant" in v.screen ? v.screen.variant : (v.screen as { result?: string }).result).toBe(e.variant);
    if (v.screen.kind === "result" && e.variant) expect(v.screen.result).toBe(e.variant);
    if (e.rows !== undefined) expect(rowsOf(v)).toBe(e.rows);
    if (e.board !== undefined) expect(v.boardLine?.tone).toBe(e.board);
    if (e.gap !== undefined) expect(v.screen.kind === "run" ? v.screen.gap : null).toBe(e.gap);
    if (e.progress !== undefined) expect(v.progress === null ? null : v.progress.kind === "determinate" ? "det" : "indet").toBe(e.progress);
    if (e.primary !== undefined) expect(primaryOf(v)).toBe(e.primary);
    if (e.actions !== undefined) expect([...v.actions.map((a) => a.id)].sort()).toEqual([...e.actions].sort());
    if (e.busy !== undefined) expect(v.busy).toBe(e.busy);
    if (e.writing !== undefined) expect(v.writing).toBe(e.writing);
    if (e.closable !== undefined) expect(v.closable).toBe(e.closable);
    if (e.note !== undefined) expect(v.screen.kind === "plan" && v.screen.note !== undefined).toBe(e.note);
    if (e.phaseText !== undefined) expect(v.phase?.text ?? null).toBe(e.phaseText);
    if (e.disabled !== undefined) expect(v.actions.filter((a) => a.disabled).map((a) => a.id)).toEqual(e.disabled);
    if (e.hint !== undefined) expect(v.phase?.hint !== undefined).toBe(e.hint);
  });

  it.each(CASES.map((c) => [c.name, c] as const))("invariants: %s", (_n, c) => {
    const input = merge(c.input);
    const v = wizardView(input);
    expect(v.actions.filter((a) => a.role === "primary").length).toBeLessThanOrEqual(1);
    if (v.busy) {
      expect(v.actions.some((a) => a.id === "close")).toBe(false);
      expect(v.closable).toBe(false);
    }
    if (v.writing) expect(v.actions).toEqual([]);
    expect(v.failure !== null).toBe(v.rows.filter((r) => r.status === "failed").length === 1);
    if (v.screen.kind === "unsupported") expect(v.boardLine).toBeNull();
    else if (v.screen.kind !== "hidden") expect(v.boardLine?.text).not.toBe("");
    if (input.ctx.board === "other") expect(v.rows.some((r) => r.id === "controller")).toBe(false);
    if (v.screen.kind === "hidden") expect(v.busy).toBe(false);
  });

  it("covers every state kind and every entry point", () => {
    const pkg = new Set<string>(), rp = new Set<string>(), esp = new Set<string>(), espRec = new Set<string>(), entries = new Set<string>();
    for (const c of CASES) {
      const i = merge(c.input);
      entries.add(c.entry);
      pkg.add(i.pkg.kind);
      if (i.pkg.kind === "firmware") rp.add(i.rp.kind);
      if (i.pkg.kind === "controller") esp.add(i.esp.kind);
      if (i.intent.recoveryRun) espRec.add(i.esp.kind);
    }
    const pkgKinds = ["idle", "preparing", "firmware", "switching", "controller", "resume", "done", "failed"];
    const rpKinds = ["idle", "ready", "downloading", "restarting", "needContinue", "needConfirm", "needChip", "updating", "done", "failed"];
    const espKinds = ["idle", "entering", "needAllow", "recovery", "identifying", "result", "failed", "updating", "updated"];
    expect([...pkg].sort()).toEqual([...pkgKinds].sort());
    expect([...rp].sort()).toEqual([...rpKinds].sort());
    expect([...esp].sort()).toEqual([...espKinds].sort());
    expect([...espRec].sort()).toEqual([...espKinds].sort());
    expect([...entries].filter((e) => e !== "run").sort()).toEqual(["E1", "E2", "E3", "E4", "E5", "E6", "E7", "E8"]);
  });

  it("covers every gap G1-G8 at least once", () => {
    const gaps = new Set<string>();
    for (const c of CASES) {
      const v = wizardView(merge(c.input));
      if (v.screen.kind === "run" && v.screen.gap) gaps.add(v.screen.gap);
    }
    expect([...gaps].sort()).toEqual(["G1", "G2", "G3", "G4", "G5", "G6", "G7", "G8"]);
  });
});

describe("waitKey / autoOpenReason / updateAvailable", () => {
  it("only the three UI-timer gaps have a key, and never while connected", () => {
    const keys = new Set<GapId | null>();
    for (const c of CASES) keys.add(waitKey(merge(c.input)));
    expect([...keys].filter((k) => k !== null).sort()).toEqual(["G3", "G6", "G8"]);
    for (const c of CASES) if (merge(c.input).ctx.connected) expect(waitKey(merge(c.input))).toBeNull();
  });

  it("is deterministic across waitedMs and the fallback only flips at FALLBACK_MS", () => {
    const i = merge({ pkg: { kind: "switching", plan: "update" }, ctx: NO_SESSION });
    expect(wizardView({ ...i, waitedMs: FALLBACK_MS - 1 }).boardLine?.tone).toBe("accent");
    expect(wizardView({ ...i, waitedMs: FALLBACK_MS }).boardLine?.tone).toBe("warn");
    expect(wizardView({ ...i, waitedMs: FALLBACK_MS }).boardLine?.text).toBe("Board: not found");
  });

  it.each<[string, Case["input"], ReturnType<typeof autoOpenReason>]>([
    ["idle", {}, null],
    ["recovery", { esp: { kind: "recovery" }, ctx: NO_SESSION }, "recovery"],
    ["resume", { pkg: { kind: "resume", stage: "firmware" } }, "resume"],
    ["running", { pkg: fw() }, "running"],
    ["recovery run in progress", { esp: eprog, intent: { recoveryRun: true } }, "running"],
    ["file run", { rp: prog("writing"), intent: { file: true } }, "running"],
    ["failed", { pkg: { kind: "failed", stage: "prepare", message: "m", changed: false, retry: true } }, "failed"],
    ["E4 beats E5", { pkg: { kind: "resume", stage: "controller" }, esp: { kind: "recovery" } }, "recovery"],
  ])("autoOpenReason %s", (_n, input, want) => {
    expect(autoOpenReason(merge(input))).toBe(want);
  });

  it("updateAvailable follows the main firmware version", () => {
    expect(updateAvailable(CUSTOM, MANIFEST)).toBe(true);
    expect(updateAvailable({ ...CUSTOM, version: "0.10.0" }, MANIFEST)).toBe(false);
    expect(updateAvailable({ ...CUSTOM, connected: false }, MANIFEST)).toBe(false);
    expect(updateAvailable(CUSTOM, null)).toBe(false);
    expect(updateAvailable(PIM, MANIFEST)).toBe(true);
    expect(updateAvailable({ ...PIM, version: "0.10.0" }, MANIFEST)).toBe(false);
    expect(updateAvailable({ ...PIM, version: "dev" }, MANIFEST)).toBe(false);
  });
});

describe("action dispatch typing", () => {
  it("an exhaustive handler table type-checks and lists every action id once", () => {
    const table: WizardActionHandlers = Object.fromEntries(WIZARD_ACTION_IDS.map((id) => [id, () => undefined])) as unknown as WizardActionHandlers;
    expect(Object.keys(table).sort()).toEqual([...WIZARD_ACTION_IDS].sort());
    expect(new Set(WIZARD_ACTION_IDS).size).toBe(WIZARD_ACTION_IDS.length);
  });

  it("every action id the selector emits is a known id", () => {
    const known = new Set<string>(WIZARD_ACTION_IDS);
    for (const c of CASES) for (const a of wizardView(merge(c.input)).actions) expect(known.has(a.id)).toBe(true);
  });
});

// Bead pico-link-g40i.15: the warning sits in the normal update screen.
describe("wrong-firmware warning", () => {
  const view = (keep: "pimoroni_plus2w" | "pico_link_hw", chose: boolean) => wizardView({ ...BASE, ctx: PIM, pkg: fw(), rp: { kind: "needChip", keep, canSwitch: true, chose } });

  it("running the screen build", () => {
    const v = view("pimoroni_plus2w", false);
    expect(v.phase).toEqual({ tone: "warn", text: "You're running firmware made for the Pimoroni Pico Plus 2 W, which has a screen, on a Raspberry Pi Pico 2 W, which has no screen. This setup isn't supported.", hint: "The Pico 2 W firmware has no screen support." });
    expect(v.actions.map((a) => a.label)).toEqual(["Switch to Pico 2 W firmware", "Keep current firmware", "Restart board without updating"]);
    expect(v.boardLine).not.toBeNull();
  });

  it("chosen firmware", () => {
    const v = view("pico_link_hw", true);
    expect(v.phase?.text).toBe("You chose firmware made for the Pico Link board, which has a screen, for a Raspberry Pi Pico 2 W, which has no screen. This setup isn't supported.");
    expect(v.actions[1].label).toBe("Install it anyway");
  });

  it("Cancel in a .uf2 run never reads as an install", () => {
    const v = wizardView({ ...BASE, ctx: NO_SESSION, intent: { ...INTENT, file: true }, rp: { kind: "idle", rebooting: true, notice: "The board was restarted without changes." } });
    expect(v.screen).toEqual({ kind: "run", title: "Nothing was changed", gap: null });
    expect(v.rows.map((r) => [r.status, r.note])).toEqual([["skipped", "Not installed"], ["active", undefined]]);
    expect(v.phase?.text).toBe("Restarting without changes");
  });
});

// Bead pico-link-g40i.15: pairings do not carry over between the Pimoroni and Pico 2 W builds.
describe("result after a build switch", () => {
  const lines = (input: Partial<WizardInput>) => {
    const v = wizardView({ ...BASE, ctx: PIM, ...input });
    return v.screen.kind === "result" ? v.screen.lines : [];
  };

  it.each([[true, "You may need to pair your headphones again."], [false, "Pairings, sound profiles and settings were kept."]] as const)("switched=%s", (switched, last) => {
    const flag = switched ? { switched: true as const } : {};
    expect(lines({ pkg: { ...done("updated", "no-updater"), ...flag } as PackageState }).at(-1)).toBe(last);
    expect(lines({ intent: { ...INTENT, file: true }, rp: { kind: "done", board: "pico2_w", ...flag } }).at(-1)).toBe(last);
  });
});
