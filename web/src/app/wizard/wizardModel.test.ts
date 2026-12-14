// WizardModel (bead pico-link-hzhp.4): the REAL action-id -> controller-method mapping asserted through recording
// fakes (every id calls exactly its one method), the auto-open edge, the WaitTracker, the one-timeout scheduling.
import { describe, expect, it } from "vitest";
import { createStore } from "../../session/store";
import type { BoardContext, PackageState } from "../../session/packageController";
import type { EspCheckState } from "../../session/espController";
import type { UpdateState } from "../../session/updateController";
import { WaitTracker, WizardModel, type UpdateControllers, type WizardEnv } from "./wizardModel";
import { FALLBACK_MS, WIZARD_ACTION_IDS, type WizardActionId } from "./wizardView";

const CUSTOM: BoardContext = { connected: true, espSupported: true, board: "custom", version: "v0.9.2" };
const NO_SESSION: BoardContext = { connected: false, espSupported: false, board: "unknown" };
const MANIFEST = { release: "v0.10.0", boards: {} } as never;

interface Rig { m: WizardModel; calls: string[]; args: unknown[][]; pkg: ReturnType<typeof createStore<PackageState>>; esp: ReturnType<typeof createStore<EspCheckState>>; rp: ReturnType<typeof createStore<UpdateState>>; timers: Array<{ fn: () => void; ms: number; live: boolean }>; now: { v: number }; connects: number }

function rig(env: Partial<WizardEnv> = {}, pkgInit: PackageState = { kind: "idle" }): Rig {
  const calls: string[] = [];
  const args: unknown[][] = [];
  const rec = (name: string, ret?: () => void) => (...a: unknown[]) => { calls.push(name); args.push(a); ret?.(); return Promise.resolve(); };
  const pkg = createStore<PackageState>(pkgInit);
  const esp = createStore<EspCheckState>({ kind: "idle" });
  const rp = createStore<UpdateState>({ kind: "idle" });
  const latest = createStore<unknown>(MANIFEST);
  const controllers = {
    pkg: { state: pkg, start: rec("pkg.start"), resume: rec("pkg.resume"), reset: rec("pkg.reset"), discardResume: rec("pkg.discardResume") },
    rp: {
      state: rp, latest, refreshLatest: rec("rp.refreshLatest"), continueInBootsel: rec("rp.continueInBootsel"), confirmAndInstall: rec("rp.confirmAndInstall"), chooseChip: rec("rp.chooseChip"),
      restartWithoutUpdating: rec("rp.restartWithoutUpdating"), resume: rec("rp.resume"), reset: rec("rp.reset"), start: rec("rp.start"), startFromBootsel: rec("rp.startFromBootsel"), startFromRunning: rec("rp.startFromRunning"), loadFile: rec("rp.loadFile"),
    },
    esp: { state: esp, continueInUpdater: rec("esp.continueInUpdater"), update: rec("esp.update"), reset: rec("esp.reset") },
  } as unknown as UpdateControllers;
  const now = { v: 0 };
  const timers: Rig["timers"] = [];
  const r = { calls, args, pkg, esp, rp, timers, now, connects: 0 } as Rig;
  r.m = new WizardModel({
    controllers, env: { ctx: CUSTOM, controllerDown: false, webUsb: true, ...env }, clock: () => now.v, onConnect: () => void r.connects++,
    setTimer: (fn, ms) => { const t = { fn, ms, live: true }; timers.push(t); return t; },
    clearTimer: (h) => void ((h as { live: boolean }).live = false),
  });
  return r;
}

describe("dispatch table: every action id calls exactly its one controller method", () => {
  // [id, ctx, expected calls in order]. `connect` and `close` on a healthy state call no controller.
  const TABLE: Array<[WizardActionId, Partial<WizardEnv>, string[]]> = [
    ["start", {}, ["pkg.start"]],
    ["chooseBootsel", {}, ["pkg.start"]],
    ["chooseRunning", {}, ["pkg.start"]],
    ["allowBootrom", {}, ["rp.continueInBootsel"]],
    ["confirmBoard", {}, ["rp.confirmAndInstall"]],
    // Only from a chip warning (its own test below).
    ["chipSwitch", {}, []],
    ["chipKeep", {}, []],
    ["restartWithoutUpdating", {}, ["rp.restartWithoutUpdating"]],
    ["rpResume", {}, ["rp.resume"]],
    ["rpDismiss", {}, ["rp.reset"]],
    ["allowUpdater", {}, ["esp.continueInUpdater"]],
    ["finish", {}, ["esp.update"]],
    ["continueResume", {}, ["pkg.resume"]],
    ["discard", {}, ["pkg.discardResume"]],
    ["retryStart", {}, ["pkg.reset", "pkg.start"]],
    ["retryController", {}, ["pkg.resume"]],
    ["connect", {}, []],
    ["fileStart", {}, ["rp.start"]],
    ["fileStart", { ctx: NO_SESSION }, ["rp.startFromBootsel"]],
    ["chooseFile", {}, []],
    ["refreshRelease", {}, ["rp.refreshLatest"]],
    ["done", {}, ["pkg.reset"]],
    ["close", {}, []],
  ];

  it("covers every action id", () => {
    expect(new Set(TABLE.map((t) => t[0]))).toEqual(new Set(WIZARD_ACTION_IDS));
  });

  it.each(TABLE.map((t, i) => [`${t[0]} #${i}`, t] as const))("%s", async (_n, [id, env, expected]) => {
    const r = rig(env);
    await r.m.dispatch(id, id === "confirmBoard" ? "pico_link_hw" : undefined);
    expect(r.calls).toEqual(expected);
    if (id === "connect") expect(r.connects).toBe(1);
    if (id === "confirmBoard") expect(r.args[0]).toEqual(["pico_link_hw"]);
  });

  it("start passes the page's board context; chooseBootsel / chooseRunning pass the sessionless one", async () => {
    const r = rig();
    await r.m.dispatch("start");
    await r.m.dispatch("chooseBootsel");
    await r.m.dispatch("chooseRunning");
    expect(r.args[0]).toEqual([CUSTOM]);
    expect(r.args[1]).toEqual([{ connected: false, espSupported: false, board: "unknown" }]);
    expect(r.args[2]).toEqual([{ connected: false, espSupported: false, board: "unknown", runningWithoutSession: true }]);
  });

  it("chipSwitch / chipKeep pass the board the warning offers, and nothing else", async () => {
    const r = rig();
    r.rp.set({ kind: "needChip", chip: "rp2350a", installed: "pimoroni_plus2w", switchTo: ["pico2_w"], keep: "pimoroni_plus2w" });
    await r.m.dispatch("chipSwitch");
    await r.m.dispatch("chipKeep");
    await r.m.dispatch("chipSwitch", "pico_link_hw");
    // With one candidate a left-over radio pick is ignored.
    expect(r.calls).toEqual(["rp.chooseChip", "rp.chooseChip", "rp.chooseChip"]);
    expect(r.args).toEqual([["pico2_w"], ["pimoroni_plus2w"], ["pico2_w"]]);
    r.calls.length = 0;
    r.rp.set({ kind: "needChip", chip: "rp2350b", installed: "pico2_w", switchTo: ["pimoroni_plus2w", "pico_link_hw"], keep: "pico2_w" });
    await r.m.dispatch("chipSwitch");
    expect(r.calls).toEqual([]);
  });

  it("confirmBoard without a board calls nothing", async () => {
    const r = rig();
    await r.m.dispatch("confirmBoard");
    expect(r.calls).toEqual([]);
  });

  it("close resets a failed package unless it may be half-written", async () => {
    const failed = (halfWritten: boolean): PackageState => ({ kind: "failed", stage: "controller", message: "x", changed: true, retry: true, halfWritten });
    const a = rig({}, failed(false));
    await a.m.dispatch("close");
    expect(a.calls).toEqual(["pkg.reset"]);
    const b = rig({}, failed(true));
    await b.m.dispatch("close");
    expect(b.calls).toEqual([]);
  });

  it("done also resets esp after a recovery run and rp after a file run", async () => {
    const r = rig();
    await r.m.dispatch("finish");
    r.calls.length = 0;
    await r.m.dispatch("done");
    expect(r.calls).toEqual(["pkg.reset", "esp.reset"]);
    await r.m.dispatch("fileStart");
    r.calls.length = 0;
    await r.m.dispatch("done");
    expect(r.calls).toEqual(["pkg.reset", "rp.reset"]);
    expect(r.m.intent.getSnapshot()).toMatchObject({ open: false, file: false, recoveryRun: false });
  });

  it("finish sets recoveryRun before it calls esp.update", async () => {
    const r = rig();
    let seen: boolean | null = null;
    (r.m.controllers.esp as unknown as { update: () => Promise<void> }).update = () => { seen = r.m.intent.getSnapshot().recoveryRun; return Promise.resolve(); };
    await r.m.dispatch("finish");
    expect(seen).toBe(true);
  });

  it("continueResume sets staleResume only when the package fell back to idle", async () => {
    const r = rig({}, { kind: "resume", stage: "controller" });
    await r.m.dispatch("continueResume");
    expect(r.m.intent.getSnapshot().staleResume).toBe(false);
    r.pkg.set({ kind: "idle" });
    await r.m.dispatch("continueResume");
    expect(r.m.intent.getSnapshot().staleResume).toBe(true);
  });

  it("with a chosen file, chooseBootsel / chooseRunning are the file run's start click (rp, not the package)", async () => {
    const r = rig({ ctx: NO_SESSION });
    r.m.loadFile("a.uf2", new Uint8Array(4));
    expect(r.calls).toEqual(["rp.loadFile"]);
    expect(r.m.intent.getSnapshot()).toMatchObject({ open: true, file: true });
    r.rp.set({ kind: "ready", name: "a.uf2", image: {} as never });
    r.calls.length = 0;
    await r.m.dispatch("chooseBootsel");
    await r.m.dispatch("chooseRunning");
    expect(r.calls).toEqual(["rp.startFromBootsel", "rp.startFromRunning"]);
  });

  it("dispose then attach re-subscribes (StrictMode remount)", () => {
    const r = rig();
    r.m.dispose();
    r.pkg.set({ kind: "preparing" });
    expect(r.m.intent.getSnapshot().open).toBe(false);
    r.m.attach();
    expect(r.m.intent.getSnapshot().open).toBe(true);
  });

  it("chooser-opening handlers call the controller synchronously (no await first)", () => {
    for (const id of ["chooseBootsel", "chooseRunning", "allowBootrom", "allowUpdater", "fileStart"] as const) {
      const r = rig();
      void r.m.dispatch(id);
      expect(r.calls.length).toBe(1);
    }
  });
});

describe("auto-open edge", () => {
  it("opens once on a reason, Close sticks, a new reason reopens", () => {
    const r = rig();
    expect(r.m.intent.getSnapshot().open).toBe(false);
    r.pkg.set({ kind: "preparing" });
    expect(r.m.intent.getSnapshot()).toMatchObject({ open: true, from: "auto" });
    r.m.close();
    r.pkg.set({ kind: "firmware", plan: "update" }); // still "running": same reason
    expect(r.m.intent.getSnapshot().open).toBe(false);
    r.pkg.set({ kind: "failed", stage: "firmware", message: "x", changed: false, retry: true }); // reason: failed
    expect(r.m.intent.getSnapshot().open).toBe(true);
  });

  it("an existing reason at construction opens at once (reload with an unfinished update)", () => {
    const r = rig({}, { kind: "resume", stage: "firmware" });
    expect(r.m.intent.getSnapshot()).toMatchObject({ open: true, from: "auto" });
  });

  it("recovery (updater mode found) auto-opens", () => {
    const r = rig({ ctx: NO_SESSION });
    r.esp.set({ kind: "recovery" });
    expect(r.m.intent.getSnapshot().open).toBe(true);
  });
});

describe("wait tracker and the one fallback timeout", () => {
  it("WaitTracker resets on a key change and reports 0 without a key", () => {
    const t = new WaitTracker();
    expect(t.observe("G3", 100)).toBe(0);
    expect(t.observe("G3", 400)).toBe(300);
    expect(t.observe("G6", 500)).toBe(0);
    expect(t.observe(null, 900)).toBe(0);
    expect(t.observe("G6", 1000)).toBe(0);
  });

  it("arms exactly one timer for a waiting state, none otherwise, and fires a tick", () => {
    const r = rig({ ctx: NO_SESSION }, { kind: "switching", plan: "update" });
    r.m.compose();
    r.m.compose();
    r.now.v = 5000;
    r.m.compose();
    expect(r.timers.filter((t) => t.live)).toHaveLength(1);
    expect(r.timers[0].ms).toBe(FALLBACK_MS);
    const before = r.m.tick.getSnapshot();
    r.timers[0].fn();
    expect(r.m.tick.getSnapshot()).toBe(before + 1);
  });

  it("feeds waitedMs: before the fallback no Connect, after it Connect and a Close", () => {
    const r = rig({ ctx: NO_SESSION }, { kind: "switching", plan: "update" });
    expect(r.m.compose().actions).toEqual([]);
    r.now.v = FALLBACK_MS;
    const late = r.m.compose();
    expect(late.actions.map((a) => a.id)).toEqual(["connect", "close"]);
    expect(late.busy).toBe(false);
    expect(r.timers.filter((t) => t.live)).toHaveLength(0);
  });
});

describe("prefetch", () => {
  it("open() asks for the release list and ends ready", async () => {
    const r = rig();
    r.m.open("settings");
    expect(r.m.release.getSnapshot()).toBe("loading");
    await Promise.resolve();
    await Promise.resolve();
    expect(r.calls).toContain("rp.refreshLatest");
    expect(r.m.release.getSnapshot()).toBe("ready");
  });
});
