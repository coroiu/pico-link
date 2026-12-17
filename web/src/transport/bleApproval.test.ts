import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { APPROVAL_STATES, BleAbortedError, decodeApprovalStatus, viewOf } from "./approval";
import type { ApprovalState } from "./approval";
import { APPROVAL_POLL_MS, BleSecurityError, BleTransport, CONFIRM_RETRY_DELAY_MS, GATE_SUBSCRIBE_TRIES, withConnectDeadline } from "./ble";
import { HELLO_FLAG_APPROVAL_GATE, HELLO_FLAG_BONDED_UNAPPROVED, HELLO_STATE_BONDED, HELLO_STATE_HEADLESS } from "./bleFrame";
import { FakeGatt, helloBytes } from "./fakeGatt";
import type { FakeGattOptions } from "./fakeGatt";
import { createStore } from "../session/store";
import type { PairView } from "./approval";

const reply = (state: ApprovalState, o: { remainingMs?: number; cooldownS?: number; headless?: boolean } = {}) => {
  const b = new Uint8Array(8);
  b[0] = APPROVAL_STATES.indexOf(state);
  b[1] = o.headless ? 1 : 0;
  b[2] = (o.remainingMs ?? 0) & 0xff;
  b[3] = (o.remainingMs ?? 0) >> 8;
  b[5] = (o.cooldownS ?? 0) & 0xff;
  b[6] = (o.cooldownS ?? 0) >> 8;
  return b;
};

/** A dongle whose approval state the test scripts; `onPoll` runs on every status read and may move it. */
function setup(opts: { state?: number; flags7?: number; gatt?: Partial<FakeGattOptions>; knownBonded?: boolean; first?: ApprovalState } = {}) {
  const dongle = { st: reply(opts.first ?? "idle"), polls: 0, wValues: [] as number[], onPoll: (_n: number) => {} };
  const gatt = new FakeGatt({
    hello: helloBytes({ maxFrag: 244, state: opts.state ?? 0, flags7: opts.flags7 ?? HELLO_FLAG_APPROVAL_GATE }),
    reply: (req) => {
      if (req.bRequest !== 0x40) return { status: 6 };
      dongle.wValues.push(req.wValue);
      if (req.wValue === 1) dongle.st = reply("pending", { remainingMs: 30_000 });
      if (req.wValue === 2) dongle.st = reply("idle");
      if (req.wValue === 0) dongle.onPoll(++dongle.polls);
      return { payload: dongle.st };
    },
    ...opts.gatt,
  });
  const sleeps: number[] = [];
  const transport = new BleTransport({
    device: gatt.device,
    knownBonded: opts.knownBonded ?? false,
    startNotificationsTimeoutMs: 20,
    sleep: (ms) => {
      sleeps.push(ms);
      return new Promise((r) => setTimeout(r, 0));
    },
  });
  const views: Array<PairView | null> = [];
  transport.pairing.subscribe(() => views.push(transport.pairing.getSnapshot()));
  return { dongle, gatt, transport, sleeps, views };
}

beforeEach(() => Object.defineProperty(navigator, "bluetooth", { value: {}, configurable: true }));
afterEach(() => Reflect.deleteProperty(navigator, "bluetooth"));

describe("approval status reply", () => {
  it("decodes the 8 bytes and maps every state to a stage", () => {
    const s = decodeApprovalStatus(reply("pending", { remainingMs: 12_345, cooldownS: 61, headless: true }))!;
    expect(s).toMatchObject({ state: "pending", headless: true, remainingMs: 12_345, cooldownS: 61 });
    expect(viewOf(s, false)).toEqual({ stage: "waiting", headless: true, secondsLeft: 13, cooldownS: null });
    const stage = (st: ApprovalState, cancelled = false) => viewOf(decodeApprovalStatus(reply(st))!, cancelled)?.stage ?? null;
    expect([stage("approved"), stage("idle"), stage("idle", true), stage("declined"), stage("timedOut"), stage("cooldown"), stage("off"), stage("full")]).toEqual([null, "ask", "cancelled", "declined", "timedOut", "cooldown", "off", "full"]);
  });
  it("cooldown seconds are null when the dongle does not say", () => {
    expect(viewOf(decodeApprovalStatus(reply("cooldown"))!, false)!.cooldownS).toBeNull();
    expect(viewOf(decodeApprovalStatus(reply("cooldown", { cooldownS: 47 }))!, false)!.cooldownS).toBe(47);
  });
  it("is null when short or unknown", () => {
    expect(decodeApprovalStatus(new Uint8Array(3))).toBeNull();
    const b = reply("idle");
    b[0] = 99;
    expect(decodeApprovalStatus(b)).toBeNull();
  });
});

describe("hello byte 7", () => {
  it("a gate firmware sends no other request until approved, then the first poll that says approved finishes open()", async () => {
    const { transport, gatt, dongle } = setup({ first: "approved", state: HELLO_STATE_BONDED, knownBonded: true });
    await transport.open();
    expect(gatt.requests.map((r) => r.bRequest)).toEqual([0x40]);
    expect(dongle.wValues).toEqual([0]);
  });
  it("an approved reconnect never shows a dialog", async () => {
    const { transport, views } = setup({ first: "approved", state: HELLO_STATE_BONDED, knownBonded: true });
    await transport.open();
    expect(views).toEqual([]);
  });
  it("old firmware (byte 7 clear) takes the old path: no approval frame", async () => {
    const { transport, gatt } = setup({ flags7: 0, state: HELLO_STATE_BONDED });
    await transport.open();
    expect(gatt.requests).toHaveLength(0);
  });
});

describe("approval flow", () => {
  it("ask -> request -> waiting with the countdown -> approved; no GET_INFO before approval", async () => {
    const { transport, gatt, dongle, views } = setup({ state: HELLO_STATE_BONDED | HELLO_STATE_HEADLESS, flags7: HELLO_FLAG_APPROVAL_GATE | HELLO_FLAG_BONDED_UNAPPROVED, knownBonded: true });
    dongle.onPoll = (n) => {
      if (n === 2) void transport.requestApproval();
      if (n === 4) dongle.st = reply("approved");
    };
    await transport.open();
    expect(views.map((v) => v?.stage ?? null)).toEqual(["ask", "waiting", null]);
    expect(views[0]).toMatchObject({ headless: false });
    expect(views[1]).toMatchObject({ secondsLeft: 30 });
    expect(gatt.requests.every((r) => r.bRequest === 0x40)).toBe(true);
    expect(dongle.wValues).toContain(1);
  });

  it("polls every 500 ms", async () => {
    const { transport, dongle, sleeps } = setup({ knownBonded: true });
    dongle.onPoll = (n) => {
      if (n === 3) dongle.st = reply("approved");
    };
    await transport.open();
    expect(sleeps.filter((s) => s === APPROVAL_POLL_MS)).toHaveLength(2);
  });

  it("the countdown follows the status seconds", async () => {
    const { transport, dongle, views } = setup({ first: "pending", knownBonded: true });
    dongle.st = reply("pending", { remainingMs: 9_200 });
    dongle.onPoll = (n) => {
      if (n === 2) dongle.st = reply("pending", { remainingMs: 8_700 });
      if (n === 3) dongle.st = reply("approved");
    };
    await transport.open();
    expect(views.map((v) => v && [v.stage, v.secondsLeft])).toEqual([["waiting", 10], ["waiting", 9], null]);
  });

  it.each([
    ["declined", "declined"],
    ["timedOut", "timedOut"],
    ["cooldown", "cooldown"],
    ["full", "full"],
    ["off", "off"],
  ] as const)("state %s shows its stage", async (state, stage) => {
    const { transport, dongle, views } = setup({ first: state, knownBonded: true });
    dongle.onPoll = (n) => {
      if (n === 2) dongle.st = reply("approved");
    };
    await transport.open();
    expect(views[0]?.stage).toBe(stage);
  });

  it("cancel: the page withdraws the request and sees 'cancelled', then asks again", async () => {
    const { transport, dongle, views } = setup({ first: "pending", knownBonded: true });
    dongle.st = reply("pending", { remainingMs: 20_000 });
    dongle.onPoll = (n) => {
      if (n === 2) void transport.cancelApproval();
      if (n === 4) void transport.requestApproval();
      if (n === 6) dongle.st = reply("approved");
    };
    await transport.open();
    expect(views.map((v) => v?.stage ?? null)).toEqual(["waiting", "cancelled", "waiting", null]);
    expect(dongle.wValues).toContain(2);
  });

  it("the dongle's cooldown seconds reach the view", async () => {
    const { transport, dongle, views } = setup({ first: "cooldown", knownBonded: true });
    dongle.st = reply("cooldown", { cooldownS: 58 });
    dongle.onPoll = (n) => {
      if (n === 2) dongle.st = reply("approved");
    };
    await transport.open();
    expect(views[0]).toMatchObject({ stage: "cooldown", cooldownS: 58 });
  });

  it("a link the dongle drops mid-wait rejects open() and leaves the last stage for the manager", async () => {
    const { transport, dongle, gatt } = setup({ first: "idle", knownBonded: true });
    dongle.onPoll = (n) => {
      if (n === 2) gatt.drop();
    };
    await expect(transport.open()).rejects.toThrow();
  });

  it("abort() ends the wait with BleAbortedError", async () => {
    const { transport, dongle } = setup({ first: "idle", knownBonded: true });
    dongle.onPoll = (n) => {
      if (n === 2) transport.abort();
    };
    await expect(transport.open()).rejects.toBeInstanceOf(BleAbortedError);
  });
});

describe("subscribe on a gate firmware", () => {
  it("a new phone sees the 'phone' stage before its pairing prompt, then the approval", async () => {
    const { transport, dongle, views } = setup({ gatt: { startNotificationsFailures: 1 } });
    dongle.onPoll = (n) => {
      if (n === 2) dongle.st = reply("approved");
    };
    await transport.open();
    expect(views[0]?.stage).toBe("phone");
  });

  it("a known dongle that is slow to subscribe shows 'connecting' after the first failure", async () => {
    const { transport, views, dongle } = setup({ knownBonded: true, gatt: { startNotificationsFailures: 2 } });
    dongle.st = reply("approved");
    await transport.open();
    expect(views[0]?.stage).toBe("connecting");
    expect(views.at(-1)).toBeNull();
  });

  it("a startNotifications that never settles times out per call and retries, instead of spinning forever", async () => {
    const { transport, gatt, sleeps } = setup({ knownBonded: true, gatt: { hangStartNotifications: true } });
    const done = transport.open();
    const err = await done.catch((e: unknown) => e);
    expect(err).toBeInstanceOf(BleSecurityError);
    expect(sleeps.filter((s) => s === CONFIRM_RETRY_DELAY_MS)).toHaveLength(GATE_SUBSCRIBE_TRIES - 1);
    expect(gatt.requests).toHaveLength(0);
  }, 20_000);
});

describe("withConnectDeadline hold", () => {
  it("stops the clock while held and restarts the full limit when released", async () => {
    const hold = createStore(true);
    let finish: () => void = () => {};
    const work = new Promise<string>((r) => (finish = () => r("ok")));
    const out = withConnectDeadline(work, 40, hold);
    await new Promise((r) => setTimeout(r, 80));
    hold.set(false);
    await new Promise((r) => setTimeout(r, 25));
    finish();
    await expect(out).resolves.toBe("ok");
  });
  it("still cuts a connect that is not held", async () => {
    await expect(withConnectDeadline(new Promise(() => {}), 20, createStore(false))).rejects.toThrow(/did not finish/);
  });
  it("cuts after the restarted limit when it never finishes", async () => {
    const hold = createStore(true);
    const out = withConnectDeadline(new Promise(() => {}), 30, hold);
    hold.set(false);
    await expect(out).rejects.toThrow(/did not finish/);
  });
});
