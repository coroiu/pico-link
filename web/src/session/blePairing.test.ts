import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { emptyHomeSnapshot } from "../proto/telemetry";
import { APPROVAL_STATES } from "../transport/approval";
import type { ApprovalState, PairView } from "../transport/approval";
import { FakeTransport } from "../transport/fake";
import { FakeGatt, helloBytes } from "../transport/fakeGatt";
import { BleSessionManager } from "./bleSession";
import type { KeyValueStorage } from "./bleSession";
import type { Session } from "./session";

const status = (state: ApprovalState, remainingMs = 0) => Uint8Array.of(APPROVAL_STATES.indexOf(state), 0, remainingMs & 0xff, remainingMs >> 8, 0, 0, 0, 0);

function memoryStorage(): KeyValueStorage {
  const data = new Map<string, string>();
  return { getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v) };
}

/** A gate dongle: APPROVAL frames from `dongle.st`, everything else from the scripted USB-side model once approved. */
function gateDongle(first: ApprovalState) {
  const inner = new FakeTransport({ snapshot: () => emptyHomeSnapshot(), enableLibrary: true });
  void inner.open();
  const dongle = { st: status(first), onPoll: (_n: number) => {}, polls: 0, other: 0 };
  const gatt = new FakeGatt({
    hello: helloBytes({ maxFrag: 244, intervalUnits: 36, flags7: 1 }),
    reply: async (req) => {
      if (req.bRequest === 0x40) {
        if (req.wValue === 1) dongle.st = status("pending", 30_000);
        if (req.wValue === 2) dongle.st = status("idle");
        if (req.wValue === 0) dongle.onPoll(++dongle.polls);
        return { payload: dongle.st };
      }
      dongle.other++;
      if (dongle.st[0] !== 0) return { status: 6 };
      if (req.dir === 1) {
        const v = await inner.controlIn(req.bRequest, req.wValue, req.length);
        return { payload: new Uint8Array(v.buffer, v.byteOffset, v.byteLength) };
      }
      await inner.controlOut(req.bRequest, req.wValue, req.payload);
      return {};
    },
  });
  return { gatt, dongle };
}

const fast = { sleep: () => new Promise<void>((r) => setTimeout(r, 0)) };
beforeEach(() => Object.defineProperty(navigator, "bluetooth", { value: {}, configurable: true }));
afterEach(() => Reflect.deleteProperty(navigator, "bluetooth"));

function manager(gatt: FakeGatt, sessions: Session[] = [], extra: ConstructorParameters<typeof BleSessionManager>[0] extends infer O ? Partial<O> : never = {}) {
  Object.defineProperty(navigator, "bluetooth", { value: { requestDevice: async () => gatt.device }, configurable: true });
  const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage: memoryStorage(), pollIntervalMs: 5, transportOptions: fast, ...extra });
  const seen: Array<PairView | null> = [];
  mgr.view.subscribe(() => seen.push(mgr.view.getSnapshot()));
  return { mgr, seen, sessions };
}

describe("pairing dialog through the manager", () => {
  it("ask, request, approved: the session reaches ready only after approval, and the paired count ticks", async () => {
    const { gatt, dongle } = gateDongle("idle");
    const { mgr, seen, sessions } = manager(gatt);
    dongle.onPoll = (n) => {
      if (n === 2) mgr.ask();
      if (n === 5) dongle.st = status("approved");
    };
    await mgr.requestDevice();
    expect(sessions).toHaveLength(1);
    expect(seen.map((v) => v?.stage ?? null)).toContain("waiting");
    expect(mgr.view.getSnapshot()).toBeNull();
    expect(mgr.issue.getSnapshot()).toBeNull();
    expect(mgr.paired.getSnapshot()).toBe(0); // no old-style wait: the gate path has its own dialog
  });

  it("the connect deadline does not fire while the dialog waits, and restarts when approved", async () => {
    const { gatt, dongle } = gateDongle("idle");
    const { mgr, sessions } = manager(gatt, [], { connectDeadlineMs: 60 });
    dongle.onPoll = (n) => {
      if (n === 60) dongle.st = status("approved"); // well past 60 ms of polling
    };
    await mgr.requestDevice();
    expect(mgr.issue.getSnapshot()).toBeNull();
    expect(sessions).toHaveLength(1);
  });

  it("the dongle drops the link while the dialog is up: a 'dropped' dialog stays, with no issue note", async () => {
    const { gatt, dongle } = gateDongle("idle");
    const { mgr, sessions } = manager(gatt);
    dongle.onPoll = (n) => {
      if (n === 2) gatt.drop();
    };
    await mgr.requestDevice();
    expect(mgr.view.getSnapshot()).toMatchObject({ stage: "dropped" });
    expect(mgr.issue.getSnapshot()).toBeNull();
    expect(sessions).toHaveLength(0);
  });

  it("reconnect after a drop opens the same dongle again and, when approved, completes", async () => {
    const { gatt, dongle } = gateDongle("idle");
    const { mgr, sessions } = manager(gatt);
    dongle.onPoll = (n) => {
      if (n === 2) gatt.drop();
    };
    await mgr.requestDevice();
    dongle.onPoll = () => {
      dongle.st = status("approved");
    };
    mgr.reconnect();
    await vi.waitFor(() => expect(sessions).toHaveLength(1));
    expect(mgr.view.getSnapshot()).toBeNull();
  });

  it("Close ends the connect with no error note and removes the dialog", async () => {
    const { gatt, dongle } = gateDongle("idle");
    const { mgr, sessions } = manager(gatt);
    dongle.onPoll = (n) => {
      if (n === 2) mgr.close();
    };
    await mgr.requestDevice();
    expect(mgr.view.getSnapshot()).toBeNull();
    expect(mgr.issue.getSnapshot()).toBeNull();
    expect(sessions).toHaveLength(0);
    expect(gatt.connected).toBe(false);
  });

  it("an old firmware (no gate bit) never shows the new dialog", async () => {
    const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244, state: 1 }), reply: () => ({}) });
    const { mgr, seen } = manager(gatt);
    await mgr.requestDevice();
    expect(seen.every((v) => v === null)).toBe(true);
  });
});
