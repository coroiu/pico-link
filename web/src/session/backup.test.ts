// Full fake-device round trips with core's real fixture bytes: the image is
// fixtures/backup/backup-golden.bin, op results are payloads decoded from
// fixtures/host_op/status-*.bin, and the requests this layer emits are
// compared byte-for-byte (ignoring seq) with fixtures/host_op/request-*.bin.
import { describe, expect, it } from "vitest";
import { backupAvailable, backupExport, restoreAbort, restoreApply, restorePlan, restoreStatus } from "./backup";
import type { BackupOptions } from "./backup";
import { Session } from "./session";
import { FakeBackupDevice } from "../transport/fakeBackup";
import type { FakeBackupOptions } from "../transport/fakeBackup";
import { decodeOpStatus, OpError } from "../proto/ops";
import { parseBackupFile, serializeBackupFile } from "../proto/backupFile";

import { BACKUP_HEADER_LEN, BACKUP_MAX_LEN, crc32, decodeBackupImage } from "../proto/backup";
import { hostOpFixtureBytes } from "../test/fixtures";
import { readFileSync } from "node:fs";
import path from "node:path";
import { FIXTURES_ROOT } from "../test/fixtures";

const golden = new Uint8Array(readFileSync(path.join(FIXTURES_ROOT, "backup", "backup-golden.bin")));
const full = new Uint8Array(readFileSync(path.join(FIXTURES_ROOT, "backup", "backup-full-8-and-8.bin")));
const FAST: BackupOptions = { opStatusPollMs: 0, applyPollMs: 0 };

function fixtureStatus(name: string) {
  const s = decodeOpStatus(hostOpFixtureBytes(`${name}.bin`));
  if (!s) throw new Error(`bad fixture ${name}`);
  return s;
}

async function start(opts: FakeBackupOptions = {}): Promise<{ session: Session; dev: FakeBackupDevice }> {
  const dev = new FakeBackupDevice(opts);
  const session = new Session(dev, { now: () => 0, visibilityDocument: undefined });
  await session.start();
  return { session, dev };
}

const noSeq = (b: Uint8Array): Uint8Array => {
  const c = b.slice();
  c[2] = 0;
  return c;
};

describe("backupExport", () => {
  it("prepares, pages by offset, verifies crc, wraps the file", async () => {
    const { session, dev } = await start({ image: golden });
    const res = await backupExport(session, FAST);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    const loaded = await parseBackupFile(serializeBackupFile(res.value));
    expect(loaded.ok && loaded.imageBytes).toEqual(golden);
    expect(res.value.firmware).toBe("fake-1.0");
    expect(res.value.contents.effects).toEqual(["Warm", "Bright"]);
    expect(dev.requests[0]![1]).toBe(14);
    await session.stop();
  });

  it("downloads a maximum-size image across three 512 B pages", async () => {
    const { session } = await start({ image: full });
    const res = await backupExport(session, FAST);
    expect(res.ok).toBe(true);
    await session.stop();
  });

  it("downloads an image at BACKUP_MAX_LEN (Audio warnings On, USB class, Hide USB audio)", async () => {
    // The full 8+8 fixture has Audio warnings Off and no class or hide entry;
    // append them (key 7, len 1; key 9, len 1; key 10, len 1) to the settings
    // section, as core does when they are set. The button map (key 8) is always there.
    const settingsEnd = BACKUP_HEADER_LEN + 4 + (full[BACKUP_HEADER_LEN + 2]! | (full[BACKUP_HEADER_LEN + 3]! << 8));
    const image = new Uint8Array(full.length + 9);
    image.set(full.subarray(0, settingsEnd), 0);
    image.set([7, 1, 1, 9, 1, 2, 10, 1, 1], settingsEnd);
    image.set(full.subarray(settingsEnd), settingsEnd + 9);
    const view = new DataView(image.buffer);
    view.setUint16(BACKUP_HEADER_LEN + 2, settingsEnd + 9 - BACKUP_HEADER_LEN - 4, true);
    view.setUint16(6, image.length, true);
    view.setUint32(8, 0, true);
    view.setUint32(8, crc32(image), true);
    expect(image.length).toBe(BACKUP_MAX_LEN);
    expect(decodeBackupImage(image).audioWarnings).toBe(1);
    expect(decodeBackupImage(image).usbHide).toBe(1);

    const { session } = await start({ image });
    const res = await backupExport(session, FAST);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    const loaded = await parseBackupFile(serializeBackupFile(res.value));
    expect(loaded.ok && loaded.imageBytes).toEqual(image);
    await session.stop();
  });

  it("retries once on a corrupted download, then succeeds", async () => {
    const { session, dev } = await start({ image: golden, corruptFirstDownload: true });
    const res = await backupExport(session, FAST);
    expect(res.ok).toBe(true);
    expect(dev.requests.filter((r) => r[1] === 14)).toHaveLength(2);
    await session.stop();
  });

  it("not ready / old firmware / unplugged", async () => {
    const a = await start({});
    expect(await backupExport(a.session, FAST)).toEqual({ ok: false, failure: { kind: "notReady" } });
    await a.session.stop();
    const b = await start({ image: golden, withoutBackupOps: true });
    expect(backupAvailable(b.session)).toBe(false);
    expect(await backupExport(b.session, FAST)).toEqual({ ok: false, failure: { kind: "unavailable" } });
    await b.session.stop();
    const c = await start({ image: golden });
    c.dev.setStalled(true);
    const res = await backupExport(c.session, FAST);
    expect(!res.ok && res.failure.kind).toBe("transport");
    c.dev.setStalled(false);
    await c.session.stop();
  });
});

async function loadGolden() {
  const l = await parseBackupFile(
    serializeBackupFile({ format: "pico-link-backup", version: 1, created: "2026-12-06T00:00:00Z", firmware: "x", contents: { board: "x", devices: [], effects: [], settings: {} }, image: Buffer.from(golden).toString("base64"), sha256: await (await import("../proto/backupFile")).sha256Hex(golden) }),
  );
  if (!l.ok) throw new Error("fixture load");
  return l;
}

describe("restore round trip with real fixture bytes", () => {
  it("begin -> chunk -> plan -> apply -> status, apply request matches core's fixture", async () => {
    const plan = fixtureStatus("status-restore-plan");
    const complete = fixtureStatus("status-restore-status-complete");
    const applying = Uint8Array.of(3, 3, 6, 0, 0, 0);
    const { session, dev } = await start({ planStatus: { payload: plan.payload }, restoreStatuses: [applying, applying, complete.payload] });
    const loaded = await loadGolden();

    const planned = await restorePlan(session, loaded, FAST);
    expect(planned.ok).toBe(true);
    if (!planned.ok) return;
    expect(planned.value.planToken).toBe(0x259d);
    expect(planned.value.devices.map((d) => [d.name, d.decision, d.needsPairing, d.effect])).toEqual([
      ["XM5", "newKeyless", true, null],
      ["Pixel Buds", "newKeyless", true, "Warm"],
    ]);
    expect(planned.value.needPairing).toEqual(["XM5", "Pixel Buds"]);
    expect(planned.value.plan).toMatchObject({ settingsChanged: 2, effectsCreate: 2, devicesNew: 2, devicesNeedPairing: 2, skippedUnknown: 0 });

    const progress: number[] = [];
    const applied = await restoreApply(session, planned.value.planToken, { ...FAST, onProgress: (s) => progress.push(s.done) });
    expect(applied.ok).toBe(true);
    if (!applied.ok) return;
    expect(applied.value.partial).toBe(false);
    expect(applied.value.status).toMatchObject({ state: "complete", done: 6, total: 6, failed: 0 });
    expect(progress).toEqual([3, 3, 6]);

    const byOp = (op: number) => dev.requests.filter((r) => r[1] === op).map(noSeq);
    // The host_op fixtures were captured against core's own 325 B source image
    // (not backup-golden.bin), so begin/chunk bytes differ in crc/payload; their
    // exact encoding is pinned in ops.fixture.test.ts. The apply request carries
    // only the token, so it is byte-identical.
    expect(byOp(18)).toEqual([noSeq(hostOpFixtureBytes("request-restore-apply.bin"))]);
    expect(byOp(15)).toHaveLength(1);
    expect(byOp(16)).toHaveLength(1);
    expect(byOp(16)[0]!.length).toBe(6 + golden.length);
    await session.stop();
  });

  it("partial restore is reported with the failing record", async () => {
    const plan = fixtureStatus("status-restore-plan");
    const { session } = await start({ planStatus: { payload: plan.payload }, restoreStatuses: [Uint8Array.of(4, 5, 6, 1, 2, 1)] });
    const planned = await restorePlan(session, await loadGolden(), FAST);
    if (!planned.ok) throw new Error("plan");
    const res = await restoreApply(session, planned.value.planToken, FAST);
    expect(res.ok && res.value.partial).toBe(true);
    expect(res.ok && res.value.status).toMatchObject({ failed: 1, failedKind: "device", failedIndex: 1 });
    await session.stop();
  });

  it("STORE_FULL carries the counts (real fixture) and aborts staging", async () => {
    const sf = fixtureStatus("status-restore-store-full");
    expect(sf.error).toBe(OpError.StoreFull);
    const { session, dev } = await start({ planStatus: { error: sf.error, payload: sf.payload } });
    const res = await restorePlan(session, await loadGolden(), FAST);
    expect(res).toEqual({ ok: false, failure: { kind: "storeFull", effectsOver: 2, devicesOver: 0 } });
    expect(dev.requests.at(-1)![1]).toBe(19); // ABORT sent
    await session.stop();
  });

  it("per-record validation rejection names section, index, band, value", async () => {
    const { session } = await start({ planStatus: { error: OpError.GainRange, effectId: 2, line: 1, band: 3, value: 99 } });
    const res = await restorePlan(session, await loadGolden(), FAST);
    expect(res).toEqual({ ok: false, failure: { kind: "invalidContent", error: OpError.GainRange, section: "effects", index: 1, band: 3, value: 99 } });
    await session.stop();
  });

  it("stale token -> conflict; apply with no plan -> noSession; abort resets", async () => {
    const plan = fixtureStatus("status-restore-plan");
    const { session } = await start({ planStatus: { payload: plan.payload } });
    expect(await restoreApply(session, 1, FAST)).toEqual({ ok: false, failure: { kind: "noSession" } });
    const planned = await restorePlan(session, await loadGolden(), FAST);
    if (!planned.ok) throw new Error("plan");
    expect(await restoreApply(session, planned.value.planToken ^ 1, FAST)).toEqual({ ok: false, failure: { kind: "conflict" } });
    const st = await restoreStatus(session, FAST);
    expect(st.ok && st.value.state).toBe("planned");
    expect((await restoreAbort(session, FAST)).ok).toBe(true);
    const st2 = await restoreStatus(session, FAST);
    expect(st2.ok && st2.value.state).toBe("idle");
    expect(await restoreApply(session, planned.value.planToken, FAST)).toEqual({ ok: false, failure: { kind: "noSession" } });
    await session.stop();
  });

  it("apply never completing times out", async () => {
    const plan = fixtureStatus("status-restore-plan");
    const { session } = await start({ planStatus: { payload: plan.payload }, restoreStatuses: [Uint8Array.of(3, 1, 6, 0, 0, 0)] });
    const planned = await restorePlan(session, await loadGolden(), FAST);
    if (!planned.ok) throw new Error("plan");
    let t = 0;
    const res = await restoreApply(session, planned.value.planToken, { ...FAST, now: () => (t += 4000) });
    expect(res).toEqual({ ok: false, failure: { kind: "timeout" } });
    await session.stop();
  });

  it("the uploaded bytes are exactly the image (crc matches)", async () => {
    const plan = fixtureStatus("status-restore-plan");
    const { session, dev } = await start({ planStatus: { payload: plan.payload } });
    await restorePlan(session, await loadGolden(), FAST);
    const begin = dev.requests.find((r) => r[1] === 15)!;
    expect(new DataView(begin.buffer, begin.byteOffset).getUint32(6, true)).toBe(crc32(golden));
    await session.stop();
  });
});

describe("restorePlan sends ABORT on failure after staging started (S6 review)", () => {
  /** Swallows (never answers) or throws on chosen ops, otherwise behaves like the fake device. */
  class FlakyDevice extends FakeBackupDevice {
    private readonly mode: { swallowOp?: number; throwOp?: number };
    constructor(opts: FakeBackupOptions, mode: { swallowOp?: number; throwOp?: number }) {
      super(opts);
      this.mode = mode;
    }
    override async controlOut(bRequest: number, wValue: number, bytes: Uint8Array): Promise<void> {
      if (bytes[1] === this.mode.throwOp) {
        this.requests.push(bytes.slice());
        throw new Error("fake: control transfer failed");
      }
      if (bytes[1] === this.mode.swallowOp) {
        this.requests.push(bytes.slice());
        return;
      }
      return super.controlOut(bRequest, wValue, bytes);
    }
  }

  async function startWith(dev: FakeBackupDevice): Promise<Session> {
    const session = new Session(dev, { now: () => 0, visibilityDocument: undefined });
    await session.start();
    return session;
  }

  it("BEGIN timing out sends RESTORE_ABORT", async () => {
    const dev = new FlakyDevice({ planStatus: { payload: fixtureStatus("status-restore-plan").payload } }, { swallowOp: 15 });
    const session = await startWith(dev);
    let t = 0;
    const res = await restorePlan(session, await loadGolden(), { ...FAST, opStatusTimeoutMs: 10, now: () => (t += 5) });
    expect(res).toEqual({ ok: false, failure: { kind: "timeout" } });
    expect(dev.requests.map((r) => r[1])).toEqual([15, 19]);
    await session.stop();
  });

  it("a failure mid-chunk sends RESTORE_ABORT", async () => {
    const dev = new FlakyDevice({ planStatus: { payload: fixtureStatus("status-restore-plan").payload } }, { throwOp: 16 });
    const session = await startWith(dev);
    const res = await restorePlan(session, await loadGolden(), FAST);
    expect(!res.ok && res.failure.kind).toBe("transport");
    expect(dev.requests.map((r) => r[1])).toEqual([15, 16, 19]);
    await session.stop();
  });
});

describe("backup key 12 (the 96 kHz USB toggle, bead pico-link-f1rf.16.8)", () => {
  it("decodes from core's fixtures: always written, 0 or 1", () => {
    const off = decodeBackupImage(new Uint8Array(readFileSync(path.join(FIXTURES_ROOT, "backup", "backup-golden.bin"))));
    const on = decodeBackupImage(new Uint8Array(readFileSync(path.join(FIXTURES_ROOT, "backup", "backup-usb-hires-on.bin"))));
    expect(off.usbHires).toBe(0);
    expect(on.usbHires).toBe(1);
  });
});
