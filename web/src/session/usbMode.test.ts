import { afterEach, describe, expect, it } from "vitest";
import { COMMITTED_FULL, manualController, rig, stopRig } from "../test/usbHarness";
import type { Rig } from "../test/usbHarness";
import { expectsUsbModeDisconnect, foreignTrial, offeredUsbModes, otherUsbClass } from "./usbMode";
import type { UsbClassInfo } from "../proto/info";

const rigs: Rig[] = [];
afterEach(async () => {
  for (const r of rigs.splice(0)) await stopRig(r);
});
async function up(m: ReturnType<typeof manualController>, usb: UsbClassInfo | undefined) {
  const r = await rig(m.controller, usb);
  rigs.push(r);
  return r;
}
const state = (m: ReturnType<typeof manualController>) => m.controller.store.getSnapshot();

describe("availability", () => {
  it("is off without GET_INFO v6 fields", async () => {
    const m = manualController();
    await up(m, undefined);
    expect(state(m).available).toBe(false);
  });
  it("is on with the fields and the op, offering Full then Compatible", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    expect(state(m)).toMatchObject({ available: true, usb: COMMITTED_FULL, phase: "rest", offered: [2, 1] });
  });
  it("offers both modes until the firmware lists them (f1rf.2 hook)", async () => {
    const m = manualController();
    const r = await up(m, COMMITTED_FULL);
    expect(offeredUsbModes(r.session.statusStore.getSnapshot().info!)).toEqual([2, 1]);
    expect(otherUsbClass(2)).toBe(1);
    expect(otherUsbClass(1)).toBe(2);
  });
});

describe("a switch from this page", () => {
  it("sends the op and shows restarting, with the Unplugged dialog suppressed", async () => {
    const m = manualController();
    const r = await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    expect(r.asked).toEqual([1]);
    expect(state(m)).toMatchObject({ phase: "restarting", target: 1, failed: false });
    expect(expectsUsbModeDisconnect(state(m))).toBe(true);
    expect(m.windowTimers()).toHaveLength(1);
    expect(m.windowTimers()[0]!.ms).toBe(60_000);
  });

  it("stops suppressing the Unplugged dialog after 60 s with no result and says it is still waiting", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    m.expireWindow();
    expect(state(m).phase).toBe("late");
    expect(expectsUsbModeDisconnect(state(m))).toBe(false);
  });

  it("keeps suppressing while the trial is being checked", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    const next = await rig(m.controller, { active: 1, committed: 2, trial: 1, lastResult: 0 });
    rigs.push(next);
    expect(state(m)).toMatchObject({ phase: "checking", target: 1 });
    expect(expectsUsbModeDisconnect(state(m))).toBe(true);
  });

  it("commits: a later read with trial 0 and active == target is done, once, and cancels the window", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    const next = await rig(m.controller, { active: 1, committed: 2, trial: 1, lastResult: 0 });
    rigs.push(next);
    next.device.setUsbClassState({ active: 1, committed: 1, trial: 0, lastResult: 1 });
    m.tick();
    await next.session.refreshInfo();
    expect(state(m)).toMatchObject({ phase: "rest", target: null, done: 1, reverted: null });
    expect(m.windowTimers()).toHaveLength(0);
    m.controller.ackDone();
    expect(state(m).done).toBeNull();
  });

  it("skips Checking when the first read after the reconnect is already committed", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    rigs.push(await rig(m.controller, { active: 1, committed: 1, trial: 0, lastResult: 1 }));
    expect(state(m)).toMatchObject({ phase: "rest", done: 1, usb: { active: 1 } });
  });

  it("success needs no last_result: active == target and trial 0 is enough", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    rigs.push(await rig(m.controller, { active: 1, committed: 1, trial: 0, lastResult: 0 }));
    expect(state(m).done).toBe(1);
  });

  it("reverted: latches last_result 2 from the first read, so a later read saying 0 does not lose it", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    const next = await rig(m.controller, { active: 2, committed: 2, trial: 0, lastResult: 2 });
    rigs.push(next);
    expect(state(m)).toMatchObject({ phase: "rest", done: null, reverted: { requested: 1, back: 2 } });
    // The fake cleared last_result on that full read, like the firmware: this read says 0.
    await next.session.refreshInfo();
    expect(next.session.statusStore.getSnapshot().info?.usbClass?.lastResult).toBe(0);
    expect(state(m).reverted).toEqual({ requested: 1, back: 2 });
  });

  it("reverted even when last_result was already consumed: booted, no trial, not the target", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    rigs.push(await rig(m.controller, { active: 2, committed: 2, trial: 0, lastResult: 0 }));
    expect(state(m)).toMatchObject({ phase: "rest", reverted: { requested: 1, back: 2 }, done: null });
    expect(expectsUsbModeDisconnect(state(m))).toBe(false);
  });

  it("a read from the session that sent the op, still on the old boot, is not a revert", async () => {
    const m = manualController();
    const r = await up(m, COMMITTED_FULL);
    await m.controller.switchTo(1);
    m.tick();
    await r.session.refreshInfo();
    expect(state(m)).toMatchObject({ phase: "restarting", reverted: null });
  });

  it("dismissing the notice clears it, and the same read never brings it back", async () => {
    const m = manualController();
    const r = await up(m, { active: 2, committed: 2, trial: 0, lastResult: 2 });
    expect(state(m).reverted).toEqual({ requested: 1, back: 2 });
    m.controller.dismissReverted();
    expect(state(m).reverted).toBeNull();
    // Re-attaching the same session re-reads the same info object.
    r.detach();
    r.detach = m.controller.attach(r.session, r.library);
    expect(state(m).reverted).toBeNull();
  });

  it("a revert is reported even when this page did not start the switch", async () => {
    const m = manualController();
    await up(m, { active: 1, committed: 1, trial: 0, lastResult: 2 });
    expect(state(m).reverted).toEqual({ requested: 2, back: 1 });
  });

  it("a commit this page did not start says nothing", async () => {
    const m = manualController();
    await up(m, { active: 1, committed: 1, trial: 0, lastResult: 1 });
    expect(state(m)).toMatchObject({ reverted: null, done: null, phase: "rest" });
  });

  it("a refused op fails the card and starts no window", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(3);
    expect(state(m)).toMatchObject({ failed: true, phase: "rest", target: null });
    expect(m.windowTimers()).toHaveLength(0);
    expect(expectsUsbModeDisconnect(state(m))).toBe(false);
  });

  it("a new request clears the previous failure", async () => {
    const m = manualController();
    await up(m, COMMITTED_FULL);
    await m.controller.switchTo(3);
    await m.controller.switchTo(1);
    expect(state(m)).toMatchObject({ failed: false, phase: "restarting" });
  });
});

describe("a trial pending when the page connects", () => {
  it("shows as a foreign trial and keeps the card usable", async () => {
    const m = manualController();
    await up(m, { active: 1, committed: 2, trial: 1, lastResult: 0 });
    expect(foreignTrial(state(m))).toBe(1);
    expect(state(m).phase).toBe("rest");
    expect(expectsUsbModeDisconnect(state(m))).toBe(false);
  });

  it("picking the committed mode cancels it: the op goes out for that class", async () => {
    const m = manualController();
    const r = await up(m, { active: 1, committed: 2, trial: 1, lastResult: 0 });
    await m.controller.switchTo(2);
    expect(r.asked).toEqual([2]);
    expect(state(m)).toMatchObject({ phase: "restarting", target: 2 });
  });

  it("polls while a trial is pending and notices the commit", async () => {
    const m = manualController();
    const r = await up(m, { active: 1, committed: 2, trial: 1, lastResult: 0 });
    r.device.setUsbClassState({ active: 1, committed: 1, trial: 0, lastResult: 1 });
    m.tick();
    await r.session.refreshInfo();
    expect(foreignTrial(state(m))).toBeNull();
    expect(state(m).usb).toMatchObject({ committed: 1, trial: 0 });
  });
});
