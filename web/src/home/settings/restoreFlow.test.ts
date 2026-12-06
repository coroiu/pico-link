import { describe, expect, it } from "vitest";
import { backupCardReducer, effectTags, initialRestoreState, isRestoreBusy, isUpToDate, plansEqual, restoreReducer, totalChanges } from "./restoreFlow";
import type { HeldBackup, RestoreEvent, RestoreState } from "./restoreFlow";
import { MIGRATE, loadedGolden, planPayload, summaryOf } from "../../test/backupHarness";
import type { RestoreStatus } from "../../proto/ops";

const status = (o: Partial<RestoreStatus> = {}): RestoreStatus => ({ state: "complete", done: 7, total: 7, failed: 0, failedKind: "none", failedIndex: 0, ...o });
const plan = summaryOf(MIGRATE);

async function held(): Promise<HeldBackup> {
  return { filename: "b.json", loaded: await loadedGolden() };
}

function run(events: RestoreEvent[], from: RestoreState = initialRestoreState): RestoreState {
  return events.reduce(restoreReducer, from);
}

async function applying(): Promise<RestoreState> {
  const h = await held();
  return run([{ type: "pick", filename: "b" }, { type: "fileLoaded", held: h }, { type: "planned", plan }, { type: "confirm", backupFirst: false }]);
}

describe("selectors", () => {
  it("totalChanges sums settings, effects and devices", () => {
    expect(totalChanges(plan)).toBe(7);
  });
  it("isUpToDate ignores skipped-unknown items", () => {
    const p = summaryOf(planPayload({ settings: 0, create: 0, overwrite: 0, devNew: 0, devUpd: 0, needPair: 0, skipped: 2, decisions: [2, 2] }));
    expect(isUpToDate(p)).toBe(true);
    expect(isUpToDate(plan)).toBe(false);
  });
  it("plansEqual compares counts and decisions but not the token", () => {
    const base = { settings: 3, create: 1, overwrite: 1, devNew: 2, devUpd: 0, needPair: 2, decisions: [1, 1] };
    expect(plansEqual(plan, summaryOf(planPayload({ ...base, token: 7 })))).toBe(true);
    expect(plansEqual(plan, summaryOf(planPayload({ ...base, decisions: [1, 3] })))).toBe(false);
    expect(plansEqual(plan, summaryOf(planPayload({ ...base, settings: 2 })))).toBe(false);
    // user-visible names / needs-pairing names must match too
    expect(plansEqual(plan, summaryOf(planPayload(base), ["XM5", "Other"]))).toBe(false);
    expect(plansEqual(plan, { ...plan, needPairing: ["XM5"] })).toBe(false);
  });
  it("effectTags tags by name against the library and falls back when tallies disagree", () => {
    expect(effectTags(["Warm", "Bright"], ["Warm"], plan)).toEqual([
      { name: "Warm", tag: "replaces" },
      { name: "Bright", tag: "new" },
    ]);
    expect(effectTags(["Warm", "Bright"], [], plan)).toBeNull();
  });
  it("isRestoreBusy", () => {
    expect(isRestoreBusy({ kind: "staging", held: null as never, forceNoBackup: false })).toBe(true);
    expect(isRestoreBusy({ kind: "idle" })).toBe(false);
  });
});

describe("restoreReducer transitions", () => {
  it("idle -> checking -> fileError -> checking (pick again) / idle (reset)", () => {
    let s = run([{ type: "pick", filename: "x.json" }]);
    expect(s).toEqual({ kind: "checking", filename: "x.json" });
    s = restoreReducer(s, { type: "fileRejected", error: { kind: "corrupt" } });
    expect(s).toEqual({ kind: "fileError", error: { kind: "corrupt" } });
    expect(restoreReducer(s, { type: "pick", filename: "y.json" }).kind).toBe("checking");
    expect(restoreReducer(s, { type: "reset" })).toEqual({ kind: "idle" });
  });

  it("checking -> staging -> review with backup-first on by default", async () => {
    const h = await held();
    const s = run([{ type: "pick", filename: "b.json" }, { type: "fileLoaded", held: h }]);
    expect(s).toMatchObject({ kind: "staging", forceNoBackup: false });
    const r = restoreReducer(s, { type: "planned", plan });
    expect(r).toMatchObject({ kind: "review", notice: false, backupFirst: true, forceNoBackup: false });
    expect(restoreReducer(r, { type: "toggleBackupFirst" })).toMatchObject({ backupFirst: false });
  });

  it("staging -> upToDate when the plan has nothing to do", async () => {
    const h = await held();
    const zero = summaryOf(planPayload({ settings: 0, create: 0, overwrite: 0, devNew: 0, devUpd: 0, needPair: 0, decisions: [2, 2] }));
    const s = run([{ type: "pick", filename: "b" }, { type: "fileLoaded", held: h }, { type: "planned", plan: zero }]);
    expect(s.kind).toBe("upToDate");
    expect(restoreReducer(s, { type: "reset" })).toEqual({ kind: "idle" });
  });

  it("staging -> storeFull -> restage; staging -> failed(before) -> restage / reset", async () => {
    const h = await held();
    const staging = run([{ type: "pick", filename: "b" }, { type: "fileLoaded", held: h }]);
    const sf = restoreReducer(staging, { type: "storeFull", effectsOver: 2, devicesOver: 1 });
    expect(sf).toMatchObject({ kind: "storeFull", effectsOver: 2, devicesOver: 1 });
    expect(restoreReducer(sf, { type: "restage" })).toMatchObject({ kind: "staging", forceNoBackup: false });
    const failed = restoreReducer(staging, { type: "stageFailed", failure: { kind: "notReady" } });
    expect(failed).toMatchObject({ kind: "failed", phase: "before", failure: { kind: "notReady" } });
    expect(restoreReducer(failed, { type: "restage" }).kind).toBe("staging");
    expect(restoreReducer(failed, { type: "reset" })).toEqual({ kind: "idle" });
  });

  it("review -> applying (no backup) -> progress -> done -> idle; no cancel mid-apply", async () => {
    let s = await applying();
    expect(s).toMatchObject({ kind: "applying", done: 0, total: 7 });
    s = restoreReducer(s, { type: "progress", status: status({ state: "applying", done: 3 }) });
    expect(s).toMatchObject({ kind: "applying", done: 3, total: 7 });
    expect(restoreReducer(s, { type: "reset" }).kind).toBe("applying");
    const d = restoreReducer(s, { type: "applied", status: status() });
    expect(d.kind).toBe("done");
    expect(restoreReducer(d, { type: "reset" })).toEqual({ kind: "idle" });
  });

  it("applying -> partial -> restage with the checkbox forced off", async () => {
    const p = restoreReducer(await applying(), { type: "applied", status: status({ failed: 1, failedKind: "device", failedIndex: 1 }) });
    expect(p.kind).toBe("partial");
    const again = restoreReducer(p, { type: "restage", forceNoBackup: true });
    expect(again).toMatchObject({ kind: "staging", forceNoBackup: true });
    expect(restoreReducer(again, { type: "planned", plan })).toMatchObject({ kind: "review", backupFirst: false, forceNoBackup: true });
  });

  it("review -> backingUp -> backupSaved -> applying; backupFailed -> confirm(false) skips the backup", async () => {
    const h = await held();
    const review = run([{ type: "pick", filename: "b" }, { type: "fileLoaded", held: h }, { type: "planned", plan }]);
    const b = restoreReducer(review, { type: "confirm", backupFirst: true });
    expect(b.kind).toBe("backingUp");
    expect(restoreReducer(b, { type: "backupSaved" }).kind).toBe("applying");
    const bf = restoreReducer(b, { type: "backupFailed", failure: { kind: "timeout" } });
    expect(bf).toMatchObject({ kind: "backupFailed", failure: { kind: "timeout" } });
    expect(restoreReducer(bf, { type: "confirm", backupFirst: false }).kind).toBe("applying");
    expect(restoreReducer(bf, { type: "confirm", backupFirst: true }).kind).toBe("backingUp");
    expect(restoreReducer(bf, { type: "reset" })).toEqual({ kind: "idle" });
  });

  it("applying -> failed carries the phase it was given", async () => {
    const a = await applying();
    expect(restoreReducer(a, { type: "applyFailed", failure: { kind: "transport", message: "x" }, phase: "during" })).toMatchObject({ kind: "failed", phase: "during" });
    expect(restoreReducer(a, { type: "applyFailed", failure: { kind: "conflict" }, phase: "applyRefused" })).toMatchObject({ kind: "failed", phase: "applyRefused" });
  });

  it("a silent re-plan that differs returns to review with the notice; storeFull from applying", async () => {
    const a = await applying();
    expect(restoreReducer(a, { type: "planned", plan, notice: true })).toMatchObject({ kind: "review", notice: true });
    expect(restoreReducer(a, { type: "storeFull", effectsOver: 1, devicesOver: 0 }).kind).toBe("storeFull");
  });

  it("resume: idle + device applying -> applying with no held file; finished result is shown only if in flight", () => {
    let s = restoreReducer(initialRestoreState, { type: "resumeStatus", status: status({ state: "applying", done: 2 }) });
    expect(s).toEqual({ kind: "applying", held: null, plan: null, done: 2, total: 7 });
    s = restoreReducer(s, { type: "resumeStatus", status: status({ state: "applying", done: 5 }) });
    expect(s).toMatchObject({ done: 5 });
    expect(restoreReducer(s, { type: "applied", status: status() })).toMatchObject({ kind: "done", held: null, plan: null });
    expect(restoreReducer(initialRestoreState, { type: "resumeStatus", status: status() })).toEqual({ kind: "idle" });
  });

  it("ignores events that do not apply to the current state", () => {
    expect(restoreReducer(initialRestoreState, { type: "confirm", backupFirst: false })).toEqual({ kind: "idle" });
    expect(restoreReducer(initialRestoreState, { type: "planned", plan })).toEqual({ kind: "idle" });
    expect(restoreReducer(initialRestoreState, { type: "progress", status: status() })).toEqual({ kind: "idle" });
    expect(restoreReducer({ kind: "checking", filename: "x" }, { type: "pick", filename: "y" })).toEqual({ kind: "checking", filename: "x" });
  });
});

describe("backupCardReducer", () => {
  const file = { contents: { effects: ["a", "b"], devices: [{}] } } as never;
  it("idle -> preparing -> saved | failed -> preparing", () => {
    const s = backupCardReducer({ kind: "idle" }, { type: "start" });
    expect(s).toEqual({ kind: "preparing" });
    expect(backupCardReducer(s, { type: "start" })).toEqual({ kind: "preparing" });
    expect(backupCardReducer(s, { type: "saved", file, filename: "f.json" })).toEqual({ kind: "saved", filename: "f.json", effectCount: 2, deviceCount: 1 });
    const failed = backupCardReducer(s, { type: "failed", failure: { kind: "crcMismatch" } });
    expect(failed).toEqual({ kind: "failed", failure: { kind: "crcMismatch" } });
    expect(backupCardReducer(failed, { type: "start" }).kind).toBe("preparing");
    expect(backupCardReducer({ kind: "idle" }, { type: "saved", file, filename: "f" })).toEqual({ kind: "idle" });
  });
});
