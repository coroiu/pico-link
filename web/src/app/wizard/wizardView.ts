// Pure selector for the update wizard (bead pico-link-hzhp.2, W1). Reads controller states, returns a finished
// view; never calls a controller, never reads a clock (the caller passes `waitedMs`). No guard lives here:
// the approved-hash gate, baud pair, board match and FlashGuard stay in the controllers.
import { firmwareIsRelease } from "../../session/packageController";
import type { BoardContext, PackageState } from "../../session/packageController";
import { changelogBetween, type FirmwareManifest } from "../../update/sources";
import type { BoardId } from "../../update/binaryInfo";
import * as C from "./wizardCopy";
import type {
  BoardLine, GapId, PlanVariant, RowId, RowStatus, WizardAction, WizardActionId, WizardInput, WizardProgress,
  WizardRow, WizardView,
} from "./wizardTypes";

export * from "./wizardTypes";

export const FALLBACK_MS = 15_000;

// ---------------------------------------------------------------- facts

/** Same predicate as `knownVersion` in packageController (kept private there; duplicated, three lines). */
function knownVersion(v: string | undefined): v is string {
  return v !== undefined && v.trim() !== "" && v.trim() !== "dev";
}

type Pre = Omit<WizardInput, "waitedMs">;

type RpOnlyBoard = Extract<BoardId, "pimoroni_plus2w" | "pico2_w">;

/** A board with no ESP32 controller (only the main firmware is updated), or null. */
function rpOnlyBoard(i: Pre): RpOnlyBoard | null {
  if (i.ctx.board === "other") return "pimoroni_plus2w";
  if (i.ctx.board === "pico2w") return "pico2_w";
  const b = i.rp.kind === "updating" || i.rp.kind === "done" ? i.rp.board : undefined;
  return b === "pimoroni_plus2w" || b === "pico2_w" ? b : null;
}

function boardUnknown(i: Pre): boolean {
  return i.ctx.board !== "custom" && !i.ctx.espSupported && !rpOnlyBoard(i);
}

function targetVersion(i: Pre, doneRelease?: string): string {
  const m = i.manifest;
  if (!m) return vv(doneRelease ?? "");
  const b: BoardId = rpOnlyBoard(i) ?? "pico_link_hw";
  return vv(m.boards[b]?.version ?? doneRelease ?? m.release);
}
const vv = C.vv;

/** Settings-tab dot (E2): the connected board's main firmware is not the release. */
export function updateAvailable(ctx: BoardContext, manifest: FirmwareManifest | null): boolean {
  if (!ctx.connected || !manifest) return false;
  if (ctx.board === "other" || ctx.board === "pico2w") {
    const v = manifest.boards[ctx.board === "pico2w" ? "pico2_w" : "pimoroni_plus2w"]?.version;
    return v !== undefined && knownVersion(ctx.version) && ctx.version.trim() !== v;
  }
  return manifest.boards.pico_link_hw !== undefined && !firmwareIsRelease(ctx, manifest);
}

// ---------------------------------------------------------------- scope: what the wizard owns

/** esp states belong to the wizard inside a package run, or in a recovery run, or when updater mode is entered mid-run. */
function espInScope(i: Pre): boolean {
  const k = i.pkg.kind;
  return k === "controller" || i.intent.recoveryRun || ((k === "switching" || k === "idle" || k === "resume") && i.esp.kind === "recovery");
}

function rpFileActive(i: Pre): boolean {
  if (!i.intent.file) return false;
  const s = i.rp;
  if (s.kind === "idle") return s.rebooting === true;
  return s.kind !== "ready";
}

function pkgRunning(p: PackageState): boolean {
  return p.kind === "preparing" || p.kind === "firmware" || p.kind === "switching" || p.kind === "controller";
}

/** esp.updated that did not reboot: the exit from updater mode failed (sec 7.6, G7). */
function espStuck(i: Pre): boolean {
  return i.esp.kind === "updated" && !i.esp.rebooting && !i.ctx.connected;
}

export function waitKey(i: Pre): GapId | null {
  const { pkg, esp, ctx } = i;
  if (ctx.connected) return null;
  if (pkg.kind === "switching" && esp.kind !== "recovery") return "G3";
  const espReb = (esp.kind === "updated" || esp.kind === "failed" || esp.kind === "result") && esp.rebooting;
  if (espReb && espInScope(i)) return "G6";
  if (pkg.kind === "done") {
    if (pkg.controller === "updated" || pkg.controller === "current") return espStuck(i) ? null : "G6";
    return "G8";
  }
  if (i.intent.file && pkg.kind === "idle" && !cancelled(i.rp) && ((i.rp.kind === "done" && !i.rp.returned) || (i.rp.kind === "idle" && i.rp.rebooting === true))) return "G8";
  return null;
}

export function autoOpenReason(i: Pre): "recovery" | "resume" | "running" | "failed" | null {
  const { pkg, esp } = i;
  if (esp.kind === "recovery" && (pkg.kind === "idle" || pkg.kind === "resume")) return "recovery";
  if (pkg.kind === "resume") return "resume";
  if (pkgRunning(pkg) || (i.intent.recoveryRun && esp.kind !== "idle" && esp.kind !== "recovery") || rpFileActive(i)) return "running";
  if (pkg.kind === "failed") return "failed";
  return null;
}

// ---------------------------------------------------------------- builders

type Flow = "restarting" | "updateMode" | "updater" | null;

function act(id: WizardActionId, role: WizardAction["role"], label?: string, disabled?: boolean): WizardAction {
  const a: WizardAction = { id, label: label ?? C.ACTION_LABEL[id], role };
  if (disabled) a.disabled = true;
  return a;
}

function row(id: RowId, status: RowStatus, note?: string, tone?: "warn"): WizardRow {
  const r: WizardRow = { id, status, label: C.ROW_LABEL[id] };
  if (note !== undefined) r.note = note;
  if (tone) r.tone = tone;
  return r;
}

type RowSpec = Partial<Record<RowId, [RowStatus, string?, "warn"?]>>;

function rowsOf(ids: RowId[], spec: RowSpec): WizardRow[] {
  return ids.map((id) => {
    const s = spec[id];
    return s ? row(id, s[0], s[1], s[2]) : row(id, "pending");
  });
}

function rowIds(i: Pre, kind: "pkg" | "file" | "recovery"): RowId[] {
  if (kind === "file") return ["firmware", "online"];
  if (kind === "recovery") return ["controller", "online"];
  return rpOnlyBoard(i) ? ["release", "firmware", "online"] : ["release", "firmware", "controller", "online"];
}

function boardLineOf(i: Pre, flow: Flow, late: boolean): BoardLine {
  if (late) return { text: C.BOARD.notFound, tone: "warn" };
  if (flow === "restarting") return { text: C.BOARD.restarting, tone: "accent" };
  if (flow === "updateMode") return { text: C.BOARD.updateMode, tone: "accent" };
  if (flow === "updater") return { text: C.BOARD.updater, tone: "accent" };
  if (i.ctx.connected) {
    const name = i.ctx.board === "other" ? "Pico Plus 2 W" : i.ctx.board === "pico2w" ? "Pico 2 W" : "Pico Link board";
    return { text: C.BOARD.connected(knownVersion(i.ctx.version) ? vv(i.ctx.version.trim()) : undefined, name), tone: "ink" };
  }
  return { text: C.BOARD.none, tone: "muted" };
}

interface Parts {
  screen: WizardView["screen"];
  rows: WizardRow[];
  flow?: Flow;
  late?: boolean;
  phase?: WizardView["phase"];
  progress?: WizardProgress;
  failure?: WizardView["failure"];
  confirm?: WizardView["confirm"];
  actions?: WizardAction[];
  busy?: boolean;
  writing?: boolean;
  halfWritten?: boolean;
}

function build(i: Pre, p: Parts): WizardView {
  const busy = p.busy ?? false;
  const writing = p.writing ?? false;
  return {
    screen: p.screen,
    boardLine: p.screen.kind === "unsupported" || p.screen.kind === "usbOnly" ? null : boardLineOf(i, p.flow ?? null, p.late ?? false),
    rows: p.rows,
    phase: p.phase ?? null,
    progress: p.progress ?? null,
    failure: p.failure ?? null,
    confirm: p.confirm ?? null,
    actions: writing ? [] : (p.actions ?? []),
    busy,
    writing,
    closable: !busy && !p.halfWritten,
  };
}

const HIDDEN = (i: Pre): WizardView => build(i, { screen: { kind: "hidden" }, rows: [] });

const INDET: WizardProgress = { kind: "indeterminate" };
function det(done: number, total: number): WizardProgress {
  return total > 0 ? { kind: "determinate", percent: Math.max(0, Math.min(100, Math.round((done / total) * 100))) } : INDET;
}

// ---------------------------------------------------------------- rp (main firmware) detail

interface RpPart {
  status: RowStatus;
  note?: string;
  phase: WizardView["phase"];
  progress: WizardProgress;
  gap: GapId | null;
  flow: Flow;
  failure: WizardView["failure"];
  confirm: WizardView["confirm"];
  actions: WizardAction[];
  writing: boolean;
  downloading: boolean;
}

function rpPart(i: Pre): RpPart {
  const s = i.rp;
  const base: RpPart = { status: "active", phase: { text: C.PHASE.starting }, progress: INDET, gap: null, flow: null, failure: null, confirm: null, actions: [], writing: false, downloading: false };
  switch (s.kind) {
    case "idle":
      return s.rebooting ? { ...base, phase: { text: C.PHASE.restartNoChange }, flow: "restarting" } : base;
    case "ready":
      return base;
    case "downloading":
      return { ...base, status: "pending", downloading: true, phase: { text: C.PHASE.downloading(vv(s.version)) } };
    case "restarting":
      return { ...base, phase: rpOnlyBoard(i) === "pico2_w" ? C.PHASE.g1Headless : C.PHASE.g1, gap: "G1", flow: "restarting" };
    case "needContinue":
      return {
        ...base, status: "needsYou", phase: { text: C.PHASE.needContinue.text }, progress: null, gap: "G1", flow: "updateMode",
        actions: [act("allowBootrom", "primary"), act("restartWithoutUpdating", "secondary")],
      };
    case "needConfirm":
      return {
        ...base, status: "needsYou", phase: { text: C.PHASE.needConfirm.text, ...(s.chip === "rp2350a" ? { hint: C.PHASE.looksLikePico2 } : {}) }, progress: null, flow: "updateMode",
        confirm: { why: s.why, boards: s.boards },
        actions: [act("confirmBoard", "primary"), s.why === "board" ? act("restartWithoutUpdating", "secondary") : act("rpDismiss", "secondary")],
      };
    case "needChip": {
      const actions: WizardAction[] = [];
      if (s.canSwitch) actions.push(act("chipSwitch", "primary"));
      actions.push(act("chipKeep", "secondary", C.CHIP.keepLabel(s.chose)));
      // With no Pico 2 W image at hand, restarting is the way to the right file.
      if (s.canSwitch) actions.push(act("restartWithoutUpdating", "tertiary"));
      else actions.unshift(act("restartWithoutUpdating", "primary"));
      return { ...base, status: "needsYou", phase: { ...C.CHIP.warning(s), tone: "warn" }, progress: null, flow: "updateMode", actions };
    }
    case "updating":
      return { ...base, phase: { text: C.PHASE.rp[s.progress.phase] }, progress: det(s.progress.done, s.progress.total), gap: "G2", flow: "updateMode", writing: true };
    case "done":
      return { ...base, phase: { text: C.PHASE.rpDone }, flow: "restarting" };
    case "failed": {
      const boardState =
        s.reason === "board"
          ? C.BOARD_STATE.wrongBoard
          : `${s.held ? C.BOARD_STATE.rpHeld : C.BOARD_STATE.unchanged}${s.sector0Written ? ` ${C.BOARD_STATE.sector0}` : ""}`;
      const actions: WizardAction[] = [];
      if (s.reason === "board") actions.push(act("restartWithoutUpdating", "primary"), act("rpDismiss", "secondary"));
      else if (s.held) actions.push(act("rpResume", "primary"), ...(s.inBootsel ? [act("restartWithoutUpdating", "secondary")] : []));
      else if (s.inBootsel) actions.push(act("restartWithoutUpdating", "primary"), act("rpDismiss", "secondary"));
      else actions.push(act("rpDismiss", "primary"));
      return { ...base, status: "failed", phase: null, progress: null, failure: { message: s.message, boardState }, flow: s.inBootsel ? "updateMode" : null, actions };
    }
  }
}

// ---------------------------------------------------------------- esp (controller) detail

interface EspPart {
  status: RowStatus;
  note?: string;
  phase: WizardView["phase"];
  progress: WizardProgress;
  gap: GapId | null;
  flow: Flow;
  failure: WizardView["failure"];
  actions: WizardAction[];
  writing: boolean;
  /** The chip step finished and the board is on its way back. */
  leaving: boolean;
}

function espPart(i: Pre, recoveryRun: boolean): EspPart {
  const s = i.esp;
  const base: EspPart = { status: "active", phase: { text: C.PHASE.starting }, progress: INDET, gap: null, flow: null, failure: null, actions: [], writing: false, leaving: false };
  switch (s.kind) {
    case "idle":
      return base;
    case "entering":
      return { ...base, phase: C.PHASE.g4, gap: "G4", flow: "restarting" };
    case "needAllow":
      return {
        ...base, status: "needsYou", phase: { text: C.PHASE.needAllow, ...(s.error ? { hint: s.error } : {}) }, progress: null, gap: "G4", flow: "updater",
        actions: [act("allowUpdater", "primary")],
      };
    case "recovery":
      return { ...base, status: "needsYou", phase: { text: C.PHASE.recoveryNeedsYou }, progress: null, flow: "updater", actions: [act("finish", "primary")] };
    case "identifying":
      return { ...base, phase: { text: C.PHASE.esp.connecting }, flow: "updater" };
    case "updating":
      return {
        ...base, phase: { text: C.PHASE.esp[s.progress?.phase ?? "connecting"], hint: C.PHASE.espHint },
        progress: s.progress ? det(s.progress.done, s.progress.total) : INDET, gap: "G5", flow: "updater", writing: true,
      };
    case "result":
      return { ...base, phase: { text: C.PHASE.g6 }, flow: s.rebooting ? "restarting" : null, leaving: s.rebooting };
    case "updated": {
      const status: RowStatus = s.written.length > 0 ? "done" : "skipped";
      const note = s.written.length > 0 ? "Updated" : "Already up to date, nothing written";
      if (s.rebooting) return { ...base, status, note, phase: { text: C.PHASE.g6 }, gap: "G6", flow: "restarting", leaving: true };
      if (!i.ctx.connected) return { ...base, status, note, phase: { text: C.PHASE.g7 }, gap: "G7", flow: "restarting", leaving: true };
      return { ...base, status, note, phase: null, progress: null, leaving: true };
    }
    case "failed":
      return {
        ...base, status: "failed", phase: null, progress: null, failure: { message: s.message, boardState: C.BOARD_STATE.recovery }, flow: s.rebooting ? "restarting" : null,
        actions: recoveryRun ? [act("finish", "primary")] : [],
      };
  }
}

// ---------------------------------------------------------------- screens

function lateOf(i: WizardInput, key: GapId | null): boolean {
  return key !== null && i.waitedMs >= FALLBACK_MS;
}

/** After FALLBACK_MS the wait is no longer a lock: Connect plus a Close that only hides the wizard (W1 review carry-over). */
function connectFallback(): Pick<Parts, "phase" | "actions" | "progress" | "busy"> {
  return { phase: { text: C.PHASE.late }, actions: [act("connect", "primary"), act("close", "tertiary")], progress: INDET, busy: false };
}

function planView(i: Pre): WizardView {
  const { ctx, manifest } = i;
  const rowIdsPlan = rowIds(i, "pkg");
  const target = targetVersion(i);
  const installed = knownVersion(ctx.version) ? vv(ctx.version.trim()) : null;
  const rpOnly = ctx.board === "other" || ctx.board === "pico2w";
  let variant: PlanVariant;
  if (i.release === "loading") variant = "loading";
  else if (i.release === "unavailable" || !manifest) variant = "unavailable";
  else if (rpOnly) variant = installed !== null && vv(manifest.boards[rpOnlyBoard(i) ?? "pimoroni_plus2w"]?.version ?? "") === installed ? "pimoroniCurrent" : "pimoroni";
  else if (i.controllerDown) variant = "repair";
  else if (firmwareIsRelease(ctx, manifest)) variant = "current";
  else variant = "update";
  const text =
    variant === "loading" ? C.PLAN.loading
    : variant === "unavailable" ? C.PLAN.unavailable
    : variant === "pimoroniCurrent" ? C.PLAN.pimoroniCurrent(target)
    : variant === "pimoroni" ? C.PLAN.pimoroni(target)
    : variant === "repair" ? C.PLAN.repair(target)
    : variant === "current" ? C.PLAN.current(target)
    : C.PLAN.update(installed, target);
  const spec: RowSpec = {};
  if (variant !== "loading" && variant !== "unavailable" && variant !== "pimoroniCurrent") {
    // Repair with the main firmware already at the release must not read "v0.2.0 -> v0.2.0" (W2 review).
    const fwIsRelease = variant === "current" || (variant === "repair" && firmwareIsRelease(ctx, manifest));
    spec.firmware = ["pending", fwIsRelease ? "Already this release, not rewritten" : installed && target && installed !== target ? `${installed} -> ${target}` : undefined];
    spec.controller = ["pending", boardUnknown(i) ? C.PLAN.chipUnknown : C.PLAN.chipPreview];
  }
  const rows = variant === "pimoroniCurrent" || variant === "loading" || variant === "unavailable" ? [] : rowsOf(rowIdsPlan, spec);
  const actions: WizardAction[] = [];
  if (variant === "loading") actions.push(act("start", "primary", C.START_LABEL.update, true));
  else if (variant === "unavailable") actions.push(act("refreshRelease", "primary"));
  else if (variant === "pimoroniCurrent") actions.push(act("close", "primary"));
  else actions.push(act("start", "primary", C.START_LABEL[variant]));
  if (variant !== "pimoroniCurrent") actions.push(act("close", "tertiary"));
  const screen: WizardView["screen"] = { kind: "plan", variant, title: text.title, body: text.body };
  if (i.intent.staleResume) screen.note = C.PLAN.stale;
  // Notes for what the update brings; none when the firmware is already this release or the installed version is unknown-newer.
  const fwIsRelease = variant === "current" || (variant === "repair" && firmwareIsRelease(ctx, manifest));
  if (manifest && (variant === "update" || variant === "pimoroni" || variant === "repair") && !fwIsRelease) {
    const notes = changelogBetween(manifest.changelog, installed, target);
    if (notes.length > 0) screen.changelog = notes;
  }
  return build(i, { screen, rows, actions });
}

function startView(i: Pre): WizardView {
  // Both choosers open a browser prompt that needs a fresh click. They stay disabled until the release list is in
  // hand (the model prefetches it), so a slow or offline manifest can never put an await between the click and
  // `requestDevice`. "Choose a file" needs no network and stays usable.
  const ready = i.release === "ready" && i.manifest !== null;
  const off = !ready;
  const actions: WizardAction[] = [act("chooseBootsel", "secondary", undefined, off), act("chooseRunning", "secondary", undefined, off), act("chooseFile", "tertiary"), act("close", "tertiary")];
  let phase: WizardView["phase"] = null;
  if (i.release === "loading") phase = { text: C.START_REASON.loading };
  else if (off) {
    phase = { text: C.START_REASON.unavailable };
    actions.splice(2, 0, act("refreshRelease", "secondary", C.START_REASON.retry));
  }
  return build(i, { screen: { kind: "start" }, rows: [], actions, phase });
}

function finishView(i: Pre): WizardView {
  return build(i, {
    screen: { kind: "finish" }, flow: "updater",
    rows: rowsOf(rowIds(i, "recovery"), { controller: ["needsYou", "unfinished"] }),
    actions: [act("finish", "primary"), act("close", "tertiary")],
  });
}

function unfinishedView(i: Pre, stage: "firmware" | "controller"): WizardView {
  const needConnect = stage === "controller" && !i.ctx.connected;
  return build(i, {
    screen: { kind: "unfinished", stage }, rows: [],
    actions: [needConnect ? act("connect", "primary") : act("continueResume", "primary"), act("discard", "secondary"), act("close", "tertiary")],
  });
}

/** A .uf2 was chosen (or refused) and the start click is next. Same rp calls as the old Update firmware card. */
function fileReadyView(i: Pre): WizardView {
  const s = i.rp;
  const choose = (role: WizardAction["role"], label?: string) => act("chooseFile", role, label);
  const cancel = act("done", "tertiary", C.FILE.cancel);
  if (s.kind === "ready") {
    const screen: WizardView["screen"] = { kind: "fileReady", name: s.name, kb: Math.round(s.image.data.length / 1024) };
    if (s.error) screen.error = s.error;
    const actions = i.ctx.connected
      ? [act("fileStart", "primary"), choose("secondary", C.FILE.another), cancel]
      : [act("chooseBootsel", "secondary"), act("chooseRunning", "secondary"), choose("tertiary", C.FILE.another), cancel];
    return build(i, { screen, rows: [], actions });
  }
  const error = s.kind === "idle" ? s.error : undefined;
  return build(i, { screen: { kind: "fileReady", ...(error ? { error } : {}) }, rows: [], actions: [choose("primary", error ? C.FILE.another : undefined), cancel] });
}

function usbOnlyView(i: Pre): WizardView {
  return build(i, { screen: { kind: "usbOnly" }, rows: [], actions: [act("close", "primary")] });
}

function unsupportedView(i: Pre): WizardView {
  return build(i, { screen: { kind: "unsupported" }, rows: [], actions: [act("close", "primary")] });
}

function resultView(i: Pre, result: "both" | "notOffered" | "noUpdater", pkg: Extract<PackageState, { kind: "done" }>): WizardView {
  const ids = rowIds(i, "pkg");
  const v = targetVersion(i, pkg.release);
  const fwSkipped = pkg.firmware === "current";
  const spec: RowSpec = {
    release: ["done", `${v} checked`],
    firmware: fwSkipped ? ["skipped", `Already ${v}, not rewritten`] : ["done", `Updated to ${v}`],
    online: ["done", "Connected"],
  };
  const lines = [fwSkipped ? C.RESULT.firmware.current(v) : C.RESULT.firmware.updated];
  if (result === "both") {
    const upd = pkg.controller === "updated";
    spec.controller = upd ? ["done", "Updated"] : ["skipped", "Already up to date, nothing written"];
    lines.push(upd ? C.RESULT.controller.updated : C.RESULT.controller.current);
  } else if (result === "notOffered") {
    spec.controller = ["skipped", "Not offered with this release", "warn"];
    lines.push(C.RESULT.controller.notOffered);
  }
  lines.push(pkg.switched ? C.PAIR_AGAIN : C.KEPT);
  const rows = rowsOf(result === "noUpdater" ? ids.filter((x) => x !== "controller") : ids, spec);
  const title = result === "both" ? C.TITLE.result.both(v) : result === "notOffered" ? C.TITLE.result.notOffered(v) : C.TITLE.result.noUpdater(v);
  return build(i, { screen: { kind: "result", result, title, lines, tone: result === "notOffered" ? "warn" : "ok" }, rows, actions: [act("done", "primary")] });
}

/** A restart that wrote nothing (`restartWithoutUpdating`): it must never read as an install. */
function cancelled(s: Pre["rp"]): boolean {
  return s.kind === "idle" && s.rebooting === true && s.notice !== undefined;
}

function pkgView(i: WizardInput, pkg: Exclude<PackageState, { kind: "idle" } | { kind: "resume" }>): WizardView {
  const key = waitKey(i);
  const late = lateOf(i, key);
  const title = C.TITLE.run(targetVersion(i));
  const ids = rowIds(i, "pkg").filter((x) => !(x === "controller" && pkg.kind === "done" && pkg.controller === "no-updater"));
  const hasChip = ids.includes("controller");
  const chipNote = boardUnknown(i) ? C.PLAN.chipUnknown : undefined;
  const pend = (extra?: RowSpec): RowSpec => ({ ...(hasChip && chipNote ? { controller: ["pending", chipNote] as [RowStatus, string] } : {}), ...extra });
  const run = (gap: GapId | null, p: Omit<Parts, "screen" | "rows">, spec: RowSpec): WizardView =>
    build(i, { ...p, screen: { kind: "run", title, gap }, rows: rowsOf(ids, spec), busy: p.busy ?? true });
  const relDone = `${targetVersion(i)} checked`;

  switch (pkg.kind) {
    case "preparing":
      return run(null, { phase: { text: C.PHASE.preparing }, progress: INDET }, pend({ release: ["active"] }));
    case "firmware": {
      const r = rpPart(i);
      if (r.downloading) return run(null, { phase: r.phase, progress: INDET }, pend({ release: ["active"] }));
      const spec = pend({ release: ["done", relDone], firmware: [r.status, r.note] });
      if (r.status === "failed") return run(null, { flow: r.flow, failure: r.failure, actions: r.actions }, spec);
      return run(r.gap, { flow: r.flow, phase: r.phase, progress: r.progress, confirm: r.confirm, actions: r.actions, writing: r.writing }, spec);
    }
    case "switching": {
      const spec: RowSpec = { release: ["done", relDone], firmware: ["done", `Updated to ${targetVersion(i)}`] };
      if (i.esp.kind === "recovery") {
        const e = espPart(i, false);
        spec.controller = ["needsYou", "unfinished"];
        return run(null, { flow: e.flow, phase: e.phase, progress: null, actions: e.actions }, spec);
      }
      if (pkg.plan === "not-offered") {
        spec.controller = ["skipped", "Not offered with this release", "warn"];
        spec.online = ["active"];
      } else if (hasChip) spec.controller = ["active"];
      else spec.online = ["active"];
      if (late) return run("G3", { late, flow: "restarting", ...connectFallback() }, spec);
      return run("G3", { flow: i.ctx.connected ? null : "restarting", phase: { text: C.PHASE.g3 }, progress: INDET }, spec);
    }
    case "controller": {
      const e = espPart(i, false);
      const spec: RowSpec = {
        release: ["done", relDone],
        firmware: pkg.firmware === "current" ? ["skipped", `Already ${targetVersion(i)}, not rewritten`] : ["done", `Updated to ${targetVersion(i)}`],
        controller: [e.status, e.note],
      };
      if (e.leaving) spec.online = ["active"];
      if (e.status === "failed") return run(null, { flow: e.flow, failure: e.failure }, spec);
      if (late && (key === "G6")) return run("G6", { late, flow: "restarting", ...connectFallback() }, spec);
      return run(e.gap, { flow: e.flow, phase: e.phase, progress: e.progress, actions: e.actions, writing: e.writing }, spec);
    }
    case "done": {
      const out = pkg.controller;
      const result = out === "updated" || out === "current" ? "both" : out === "not-offered" ? "notOffered" : "noUpdater";
      if (i.ctx.connected) return resultView(i, result, pkg);
      // Held: the Result waits for the session (sec 7.5), whatever the scope.
      const v = targetVersion(i, pkg.release);
      const spec: RowSpec = {
        release: ["done", `${v} checked`],
        firmware: pkg.firmware === "current" ? ["skipped", `Already ${v}, not rewritten`] : ["done", `Updated to ${v}`],
        online: ["active"],
      };
      if (hasChip) {
        if (out === "updated") spec.controller = ["done", "Updated"];
        else if (out === "current") spec.controller = ["skipped", "Already up to date, nothing written"];
        else if (out === "not-offered") spec.controller = ["skipped", "Not offered with this release", "warn"];
      }
      const gap: GapId = result === "both" ? (espStuck(i) ? "G7" : "G6") : "G8";
      const text = gap === "G6" ? C.PHASE.g6 : gap === "G7" ? C.PHASE.g7 : C.PHASE.g8;
      if (late) return run(gap, { late, flow: "restarting", ...connectFallback() }, spec);
      return run(gap, { flow: "restarting", phase: { text }, progress: INDET }, spec);
    }
    case "failed": {
      const spec: RowSpec = {};
      let boardState: string = C.BOARD_STATE.unchanged;
      let actions: WizardAction[];
      if (pkg.stage === "prepare") {
        spec.release = ["failed"];
        actions = [act("retryStart", "primary"), act("close", "secondary")];
      } else if (pkg.stage === "firmware") {
        spec.release = ["done", relDone];
        spec.firmware = ["failed"];
        actions = [act("retryStart", "primary"), act("close", "secondary")];
      } else {
        spec.release = ["done", relDone];
        spec.firmware = ["done"];
        spec.controller = ["failed"];
        boardState = pkg.halfWritten ? C.BOARD_STATE.halfWritten : C.BOARD_STATE.chipUntouched;
        const retry = pkg.retry ? [act("retryController", "primary")] : [];
        actions = pkg.halfWritten ? retry : [...(retry.length ? retry : [act("close", "primary")]), ...(retry.length ? [act("close", "secondary")] : [])];
      }
      return build(i, {
        screen: { kind: "run", title: C.TITLE.failed, gap: null }, rows: rowsOf(ids, spec),
        failure: { message: pkg.message, boardState }, actions,
        phase: pkg.stage === "controller" && pkg.halfWritten ? { text: C.PHASE.halfWrittenHint } : null,
        halfWritten: pkg.stage === "controller" && pkg.halfWritten === true,
      });
    }
  }
}

function recoveryView(i: WizardInput): WizardView {
  const e = espPart(i, true);
  const key = waitKey(i);
  const late = lateOf(i, key);
  const ids = rowIds(i, "recovery");
  const title = C.TITLE.recovery;
  const spec: RowSpec = { controller: [e.status, e.note] };
  if (e.leaving) spec.online = ["active"];
  if (i.esp.kind === "updated" && i.ctx.connected && !i.esp.rebooting) {
    return build(i, {
      screen: { kind: "result", result: "recovery", title: C.TITLE.result.recovery, lines: [C.RESULT.recovery, C.KEPT], tone: "ok" },
      rows: rowsOf(ids, { controller: ["done", "Updated"], online: ["done", "Connected"] }), actions: [act("done", "primary")],
    });
  }
  const writingBusy = i.esp.kind !== "failed" && i.esp.kind !== "recovery";
  if (e.status === "failed") return build(i, { screen: { kind: "run", title, gap: null }, rows: rowsOf(ids, spec), flow: e.flow, failure: e.failure, actions: e.actions });
  if (late) return build(i, { screen: { kind: "run", title, gap: e.gap }, rows: rowsOf(ids, spec), late, flow: "restarting", ...connectFallback() });
  return build(i, { screen: { kind: "run", title, gap: e.gap }, rows: rowsOf(ids, spec), flow: e.flow, phase: e.phase, progress: e.progress, actions: e.actions, busy: writingBusy, writing: e.writing });
}

function fileView(i: WizardInput): WizardView {
  const r = rpPart(i);
  const key = waitKey(i);
  const late = lateOf(i, key);
  const ids = rowIds(i, "file");
  const title = C.TITLE.file;
  const s = i.rp;
  if (s.kind === "done" && (i.ctx.connected || s.returned)) {
    return build(i, {
      screen: { kind: "result", result: "file", title: C.TITLE.result.file, lines: [C.RESULT.file, s.switched ? C.PAIR_AGAIN : C.KEPT], tone: "ok" },
      rows: rowsOf(ids, { firmware: ["done", "Installed"], online: ["done", "Connected"] }), actions: [act("done", "primary")],
    });
  }
  if (cancelled(s)) {
    return build(i, { screen: { kind: "run", title: C.TITLE.cancelled, gap: null }, rows: rowsOf(ids, { firmware: ["skipped", "Not installed"], online: ["active"] }), flow: "restarting", phase: { text: C.PHASE.restartNoChange }, actions: [act("done", "primary", C.ACTION_LABEL.close)] });
  }
  const held = s.kind === "done" || (s.kind === "idle" && s.rebooting === true);
  if (held) {
    const spec: RowSpec = { firmware: ["done", "Installed"], online: ["active"] };
    if (late) return build(i, { screen: { kind: "run", title, gap: "G8" }, rows: rowsOf(ids, spec), late, flow: "restarting", ...connectFallback() });
    return build(i, { screen: { kind: "run", title, gap: "G8" }, rows: rowsOf(ids, spec), flow: "restarting", phase: { text: C.PHASE.g8 }, progress: INDET, busy: true });
  }
  const spec: RowSpec = { firmware: [r.status, r.note] };
  if (r.status === "failed") return build(i, { screen: { kind: "run", title, gap: null }, rows: rowsOf(ids, spec), flow: r.flow, failure: r.failure, actions: r.actions });
  return build(i, { screen: { kind: "run", title, gap: r.gap }, rows: rowsOf(ids, spec), flow: r.flow, phase: r.phase, progress: r.progress, confirm: r.confirm, actions: r.actions, busy: true, writing: r.writing });
}

// ---------------------------------------------------------------- entry

export function wizardView(input: WizardInput): WizardView {
  const i = input;
  const { pkg, esp, intent } = i;
  if (i.usbOnly) return intent.open ? usbOnlyView(i) : HIDDEN(i);
  if (!i.webUsb) return intent.open ? unsupportedView(i) : HIDDEN(i);

  // E4 beats E5 and a plain plan: updater mode is on the bus and nothing else works.
  if (esp.kind === "recovery" && (pkg.kind === "idle" || pkg.kind === "resume")) return intent.open ? finishView(i) : HIDDEN(i);
  if (pkg.kind !== "idle" && pkg.kind !== "resume") return pkgView(i, pkg);
  if (intent.recoveryRun && esp.kind !== "idle") return recoveryView(i);
  if (pkg.kind === "resume") return intent.open ? unfinishedView(i, pkg.stage) : HIDDEN(i);
  if (intent.file && (i.rp.kind === "ready" || (i.rp.kind === "idle" && !i.rp.rebooting && i.rp.error !== undefined))) return fileReadyView(i);
  if (rpFileActive(i)) return fileView(i);
  if (intent.open) return i.ctx.connected ? planView(i) : startView(i);
  return HIDDEN(i);
}
