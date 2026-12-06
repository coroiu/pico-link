import { afterEach, describe, expect, it, vi } from "vitest";
import { BackupController, MAX_BACKUP_FILE_BYTES, createFlowStore } from "./backupController";
import type { Session } from "./session";
import { FakeBackupDevice } from "../transport/fakeBackup";
import { HOST_OP_RESTORE_APPLY, HOST_OP_RESTORE_ABORT, OpError, encodeRestoreAbortRequest } from "../proto/ops";
import { FAST, MIGRATE, fakeDevice, goldenFileText, planPayload, startSession } from "../test/backupHarness";
import type { RestoreState } from "../home/settings/restoreFlow";

const sessions: Session[] = [];
afterEach(async () => {
  for (const s of sessions.splice(0)) await s.stop();
});

const DONE = Uint8Array.of(4, 7, 7, 0, 0, 0);

async function setup(dev: FakeBackupDevice = fakeDevice({ restoreStatuses: [DONE] })) {
  const session = await startSession(dev);
  sessions.push(session);
  const downloads: { name: string; text: string }[] = [];
  const target = { addEventListener: vi.fn(), removeEventListener: vi.fn() };
  const flow = createFlowStore();
  const c = new BackupController(session, flow, { backup: FAST, download: (name, text) => downloads.push({ name, text }), eventTarget: target });
  c.start();
  return { c, dev, flow, downloads, target };
}

async function file(text?: string, name = "b.json"): Promise<File> {
  return new File([text ?? (await goldenFileText())], name, { type: "application/json" });
}

const kind = (s: { flow: { getSnapshot(): RestoreState } }) => s.flow.getSnapshot().kind;

/** Fails the first APPLY like a lapsed host lease (staging dropped) and lets a test change what the next PLAN says. */
class LeaseLapse extends FakeBackupDevice {
  lapses = 1;
  onLapse: () => void = () => {};
  override async controlOut(r: number, v: number, bytes: Uint8Array): Promise<void> {
    if (bytes[1] === HOST_OP_RESTORE_APPLY && this.lapses > 0) {
      this.lapses--;
      this.onLapse();
      await super.controlOut(r, v, encodeRestoreAbortRequest(bytes[2]!));
    }
    return super.controlOut(r, v, bytes);
  }
}

describe("downloadBackup", () => {
  it("exports, downloads the serialised file, reports counts from the file", async () => {
    const s = await setup();
    await s.c.downloadBackup();
    expect(s.c.card.getSnapshot()).toMatchObject({ kind: "saved", effectCount: 2, deviceCount: 2 });
    expect(s.downloads).toHaveLength(1);
    expect(s.downloads[0]!.name).toMatch(/^pico-link-backup-pimoroni_pico_plus2_w-\d{8}\.json$/);
    expect(JSON.parse(s.downloads[0]!.text).format).toBe("pico-link-backup");
  });
  it("failure leaves the card retryable", async () => {
    const s = await setup(fakeDevice({ image: undefined }));
    await s.c.downloadBackup();
    expect(s.c.card.getSnapshot()).toEqual({ kind: "failed", failure: { kind: "notReady" } });
    expect(s.downloads).toHaveLength(0);
  });
});

describe("loadFile", () => {
  it("good file -> review", async () => {
    const s = await setup();
    await s.c.loadFile(await file());
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "review", backupFirst: true });
  });
  it("rejects: too big, not json, wrong version, edited; nothing is sent to the device", async () => {
    const s = await setup();
    await s.c.loadFile(new File(["x".repeat(MAX_BACKUP_FILE_BYTES + 1)], "big.json"));
    expect(s.flow.getSnapshot()).toEqual({ kind: "fileError", error: { kind: "notBackup" } });
    await s.c.loadFile(await file("nope"));
    expect(s.flow.getSnapshot()).toEqual({ kind: "fileError", error: { kind: "notBackup" } });
    const obj = JSON.parse(await goldenFileText());
    await s.c.loadFile(await file(JSON.stringify({ ...obj, version: 9 })));
    expect(s.flow.getSnapshot()).toMatchObject({ error: { kind: "unsupportedVersion" } });
    await s.c.loadFile(await file(JSON.stringify({ ...obj, sha256: "0".repeat(64) })));
    expect(s.flow.getSnapshot()).toMatchObject({ error: { kind: "shaMismatch" } });
    expect(s.dev.requests).toHaveLength(0);
  });
  it("staging failures: storeFull and a plain failure", async () => {
    const a = await setup(fakeDevice({ planStatus: { error: OpError.StoreFull, payload: Uint8Array.of(2, 1) } }));
    await a.c.loadFile(await file());
    expect(a.flow.getSnapshot()).toMatchObject({ kind: "storeFull", effectsOver: 2, devicesOver: 1 });
    expect(a.dev.requests.at(-1)![1]).toBe(HOST_OP_RESTORE_ABORT);
    const b = await setup(fakeDevice({ planStatus: { error: OpError.DeviceBusy } }));
    await b.c.loadFile(await file());
    expect(b.flow.getSnapshot()).toMatchObject({ kind: "failed", phase: "before", failure: { kind: "busy", reason: "device" } });
  });
  it("up to date plan -> upToDate", async () => {
    const s = await setup(fakeDevice({ planStatus: { payload: planPayload({ settings: 0, create: 0, overwrite: 0, devNew: 0, devUpd: 0, needPair: 0, decisions: [2, 2] }) } }));
    await s.c.loadFile(await file());
    expect(kind(s)).toBe("upToDate");
    await s.c.dismiss();
    expect(kind(s)).toBe("idle");
    expect(s.dev.requests.at(-1)![1]).toBe(HOST_OP_RESTORE_ABORT);
  });
});

describe("confirm", () => {
  it("backs up first (download happens before APPLY), then applies to done", async () => {
    const s = await setup();
    await s.c.loadFile(await file());
    await s.c.confirm(true);
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "done" });
    expect(s.downloads).toHaveLength(1);
    const ops = s.dev.requests.map((r) => r[1]);
    expect(ops.indexOf(14)).toBeLessThan(ops.indexOf(HOST_OP_RESTORE_APPLY));
  });
  it("without backup never calls BACKUP_PREPARE", async () => {
    const s = await setup();
    await s.c.loadFile(await file());
    await s.c.confirm(false);
    expect(s.dev.requests.some((r) => r[1] === 14)).toBe(false);
    expect(s.downloads).toHaveLength(0);
  });
  it("backup-first failure stops before apply; 'restore without a backup' proceeds", async () => {
    const dev = fakeDevice({ restoreStatuses: [DONE] });
    const s = await setup(dev);
    await s.c.loadFile(await file());
    // make BACKUP_PREPARE fail: device has no image to publish
    (dev as unknown as { image: undefined }).image = undefined;
    await s.c.confirm(true);
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "backupFailed", failure: { kind: "notReady" } });
    expect(s.dev.requests.some((r) => r[1] === HOST_OP_RESTORE_APPLY)).toBe(false);
    await s.c.confirm(false);
    expect(kind(s)).toBe("done");
  });
  it("partial result", async () => {
    const s = await setup(fakeDevice({ restoreStatuses: [Uint8Array.of(4, 7, 7, 1, 2, 1)] }));
    await s.c.loadFile(await file());
    await s.c.confirm(false);
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "partial", status: { failed: 1, failedKind: "device", failedIndex: 1 } });
  });
  it("beforeunload guard only while applying", async () => {
    const s = await setup(fakeDevice({ restoreStatuses: [Uint8Array.of(3, 1, 7, 0, 0, 0), Uint8Array.of(3, 4, 7, 0, 0, 0), DONE] }));
    await s.c.loadFile(await file());
    expect(s.target.addEventListener).not.toHaveBeenCalled();
    await s.c.confirm(false);
    expect(s.target.addEventListener).toHaveBeenCalledWith("beforeunload", expect.any(Function));
    expect(s.target.removeEventListener).toHaveBeenCalledWith("beforeunload", expect.any(Function));
  });
  it("beforeunload guard is attached during the backing-up step too", async () => {
    const dev = fakeDevice({ restoreStatuses: [DONE] });
    const s = await setup(dev);
    await s.c.loadFile(await file());
    const seen: string[] = [];
    s.flow.subscribe(() => seen.push(kind(s)));
    await s.c.confirm(true);
    expect(seen).toContain("backingUp");
    expect(s.target.addEventListener).toHaveBeenCalledTimes(1); // attached at backingUp, kept through applying
    expect(s.target.removeEventListener).toHaveBeenCalledTimes(1);
  });
  it("transport failure mid-apply -> failed(during)", async () => {
    const dev = fakeDevice({ restoreStatuses: [Uint8Array.of(3, 1, 7, 0, 0, 0)] });
    const s = await setup(dev);
    await s.c.loadFile(await file());
    const orig = dev.controlOut.bind(dev);
    let reads = 0;
    dev.controlOut = async (r, v, b) => {
      if (b[1] === 20 && ++reads > 1) dev.setStalled(true);
      return orig(r, v, b);
    };
    await s.c.confirm(false);
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "failed", phase: "during", failure: { kind: "transport" } });
    dev.setStalled(false);
  });
});

describe("lease expiry recovery (hidden tab)", () => {
  it("noSession on APPLY with an identical re-plan applies silently", async () => {
    const dev = new LeaseLapse({ image: (await import("../test/backupHarness")).golden, planStatus: { payload: MIGRATE }, restoreStatuses: [DONE] });
    const s = await setup(dev);
    await s.c.loadFile(await file());
    await s.c.confirm(false);
    expect(kind(s)).toBe("done");
    expect(dev.requests.filter((r) => r[1] === 17)).toHaveLength(2); // planned twice
    expect(dev.requests.filter((r) => r[1] === HOST_OP_RESTORE_APPLY)).toHaveLength(2);
  });
  it("a different re-plan returns to review with the notice and the new counts", async () => {
    const { golden } = await import("../test/backupHarness");
    const opts = { image: golden, planStatus: { payload: MIGRATE }, restoreStatuses: [DONE] };
    const dev = new LeaseLapse(opts);
    dev.onLapse = () => {
      opts.planStatus = { payload: planPayload({ settings: 3, create: 0, overwrite: 2, devNew: 2, devUpd: 0, needPair: 2, decisions: [1, 1] }) };
    };
    const s = await setup(dev);
    await s.c.loadFile(await file());
    await s.c.confirm(false);
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "review", notice: true });
    expect(dev.requests.filter((r) => r[1] === HOST_OP_RESTORE_APPLY)).toHaveLength(1);
  });
  it("a second lapse after the one silent retry reports applyRefused", async () => {
    const { golden } = await import("../test/backupHarness");
    const dev = new LeaseLapse({ image: golden, planStatus: { payload: MIGRATE }, restoreStatuses: [DONE] });
    dev.lapses = 2;
    const s = await setup(dev);
    await s.c.loadFile(await file());
    await s.c.confirm(false);
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "failed", phase: "applyRefused", failure: { kind: "noSession" } });
  });
});

describe("retry / dismiss / resume", () => {
  it("retry re-stages the held file after a failure", async () => {
    const dev = fakeDevice({ planStatus: { error: OpError.NotReady } });
    const s = await setup(dev);
    await s.c.loadFile(await file());
    expect(kind(s)).toBe("failed");
    (dev as unknown as { bopts: { planStatus: unknown } }).bopts.planStatus = { payload: MIGRATE };
    await s.c.retry();
    expect(kind(s)).toBe("review");
  });
  it("dismiss is a no-op while applying", async () => {
    const s = await setup();
    s.flow.set({ kind: "applying", held: null, plan: null, done: 1, total: 7 });
    await s.c.dismiss();
    expect(kind(s)).toBe("applying");
  });
  it("resume (a second page-load) follows an apply still running on the device to its end", async () => {
    const dev = fakeDevice({ restoreStatuses: [Uint8Array.of(3, 2, 7, 0, 0, 0), Uint8Array.of(3, 3, 7, 0, 0, 0), Uint8Array.of(3, 5, 7, 0, 0, 0), DONE] });
    const s = await setup(dev);
    await s.c.loadFile(await file());
    const running = s.c.confirm(false);
    for (let i = 0; i < 200 && !dev.requests.some((r) => r[1] === HOST_OP_RESTORE_APPLY); i++) await new Promise((r) => setTimeout(r, 1));
    const stale = createFlowStore();
    const c2 = new BackupController(sessions[sessions.length - 1]!, stale, { backup: FAST });
    await c2.resume();
    expect(stale.getSnapshot()).toMatchObject({ kind: "done", held: null, plan: null });
    await running;
  });
  it("resume with nothing running leaves an old result alone (idle)", async () => {
    const s = await setup();
    await s.c.resume();
    expect(kind(s)).toBe("idle");
  });
  it("resume with a lost applying state reports lost contact", async () => {
    const s = await setup();
    s.flow.set({ kind: "applying", held: null, plan: null, done: 1, total: 7 });
    await s.c.resume();
    expect(s.flow.getSnapshot()).toMatchObject({ kind: "failed", phase: "during" });
  });
});
