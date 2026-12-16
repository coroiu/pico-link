// Poll cadence by transport (bead pico-link-l838.19): USB unchanged, BLE about once a second, user ops pre-empt.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FakeTransport } from "../transport/fake";
import { PL_CFG_REQ_GET_TELEMETRY } from "../transport/types";
import { Session } from "./session";

function counted(t: FakeTransport) {
  const calls = { telemetry: 0 };
  const orig = t.controlIn.bind(t);
  t.controlIn = (async (req: number, w: number, len: number) => {
    if (req === PL_CFG_REQ_GET_TELEMETRY) calls.telemetry += 1;
    return orig(req, w, len);
  }) as typeof t.controlIn;
  return calls;
}

describe("poll cadence", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("BLE polls about once a second", async () => {
    const t = new FakeTransport({ kind: "ble", minPollIntervalMs: 1000 });
    const calls = counted(t);
    const s = new Session(t, { visibilityDocument: undefined });
    await s.start();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(calls.telemetry).toBeGreaterThanOrEqual(9);
    expect(calls.telemetry).toBeLessThanOrEqual(12);
    await s.stop();
  });

  it("USB keeps its fast cadence", async () => {
    const t = new FakeTransport({});
    const calls = counted(t);
    const s = new Session(t, { visibilityDocument: undefined });
    await s.start();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(calls.telemetry).toBeGreaterThan(15);
    await s.stop();
  });

  it("a user op cuts the BLE sleep short and no poll starts while it is in flight", async () => {
    const t = new FakeTransport({ kind: "ble", minPollIntervalMs: 1000 });
    const calls = counted(t);
    const s = new Session(t, { visibilityDocument: undefined });
    await s.start();
    await vi.advanceTimersByTimeAsync(100); // first poll done, loop asleep for ~1 s
    const before = calls.telemetry;
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    let ran = false;
    const op = s.enqueueCommand(async () => {
      ran = true;
      await gate;
    });
    await vi.advanceTimersByTimeAsync(5); // far short of the 1 s sleep
    expect(ran).toBe(true);
    await vi.advanceTimersByTimeAsync(5_000); // op still held: no poll may start
    expect(calls.telemetry).toBe(before);
    release();
    await op;
    await vi.advanceTimersByTimeAsync(50);
    expect(calls.telemetry).toBeGreaterThan(before); // the loop resumed
    await s.stop();
  });
});
