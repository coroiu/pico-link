import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { BleNeedsAllowError, BleSecurityError, BleTransport, CONFIRM_RETRY_COUNT, CONFIRM_RETRY_DELAY_MS } from "./ble";
import { HELLO_STATE_CONFIRM_OK, HELLO_STATE_HEADLESS, HELLO_STATE_WINDOW_OPEN, HELLO_STATE_SLOTS_FULL, HELLO_STATE_BONDED, HELLO_STATE_PHONE_INITIATED } from "./bleFrame";
import { FakeGatt, helloBytes } from "./fakeGatt";
import type { FakeGattOptions } from "./fakeGatt";

function setup(state: number, opts: Partial<FakeGattOptions> = {}, knownBonded = false) {
  const sleeps: number[] = [];
  const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244, state }), reply: () => ({}), ...opts });
  const transport = new BleTransport({
    device: gatt.device,
    knownBonded,
    sleep: (ms) => {
      sleeps.push(ms);
      return Promise.resolve();
    },
  });
  return { gatt, transport, sleeps };
}

beforeEach(() => {
  Object.defineProperty(navigator, "bluetooth", { value: {}, configurable: true });
});
afterEach(() => {
  Reflect.deleteProperty(navigator, "bluetooth");
});

describe("phone-initiated pairing (hello bit 4)", () => {
  it("a new phone with the confirm offered is let through to the pairing: no window needed", async () => {
    const { transport } = setup(HELLO_STATE_CONFIRM_OK);
    await expect(transport.open()).resolves.toBeUndefined();
  });

  it("waiting: shows the prompt (button words on a headless board) from the first failed attempt and clears it on success", async () => {
    const seen: Array<{ headless: boolean } | null> = [];
    const { transport, sleeps } = setup(HELLO_STATE_CONFIRM_OK | HELLO_STATE_HEADLESS, { startNotificationsFailures: 3 });
    transport.confirming.subscribe(() => seen.push(transport.confirming.getSnapshot()));
    await transport.open();
    expect(seen).toEqual([{ headless: true }, null]);
    // The first failure, then one 1 s wait per retry until the third retry works.
    expect(sleeps).toEqual([CONFIRM_RETRY_DELAY_MS, CONFIRM_RETRY_DELAY_MS, CONFIRM_RETRY_DELAY_MS]);
  });

  it("waiting on a board with a screen: the prompt asks for the screen", async () => {
    const seen: Array<{ headless: boolean } | null> = [];
    const { transport } = setup(HELLO_STATE_CONFIRM_OK, { startNotificationsFailures: 1 });
    transport.confirming.subscribe(() => seen.push(transport.confirming.getSnapshot()));
    await transport.open();
    expect(seen[0]).toEqual({ headless: false });
  });

  it("accepted at once (a bond that works): the prompt never shows", async () => {
    const seen: unknown[] = [];
    const { transport } = setup(HELLO_STATE_CONFIRM_OK);
    transport.confirming.subscribe(() => seen.push(transport.confirming.getSnapshot()));
    await transport.open();
    expect(seen).toEqual([]);
  });

  it("declined (the dongle drops the link): a BleSecurityError that remembers the wait, and the prompt clears", async () => {
    const { gatt, transport } = setup(HELLO_STATE_CONFIRM_OK | HELLO_STATE_HEADLESS, { startNotificationsFailures: 99, dropOnFailure: 2 });
    const err = await transport.open().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(BleSecurityError);
    expect((err as BleSecurityError).afterConfirm).toEqual({ headless: true });
    expect(transport.confirming.getSnapshot()).toBeNull();
    expect(gatt.connected).toBe(false);
  });

  it("timed out: retries about 30 s (30 x 1 s) and gives up with the same error", async () => {
    const { transport, sleeps } = setup(HELLO_STATE_CONFIRM_OK, { startNotificationsFailures: 999 });
    const err = await transport.open().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(BleSecurityError);
    expect((err as BleSecurityError).afterConfirm).toEqual({ headless: false });
    expect(sleeps).toHaveLength(CONFIRM_RETRY_COUNT);
    expect(sleeps.every((ms) => ms === 1000)).toBe(true);
  });

  it("cooldown: bit 7 set, confirm_ok clear, not bonded, no window", async () => {
    const { transport } = setup(HELLO_STATE_PHONE_INITIATED);
    const err = await transport.open().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(BleNeedsAllowError);
    expect((err as BleNeedsAllowError).reason).toBe("cooldown");
  });

  it("old firmware: bit 7 clear, nothing offered -> oldFirmware", async () => {
    const { transport } = setup(0);
    const err = await transport.open().catch((e: unknown) => e);
    expect((err as BleNeedsAllowError).reason).toBe("oldFirmware");
  });

  it("slots full is not a refusal any more: nothing else offered still reads as old firmware", async () => {
    const { transport } = setup(HELLO_STATE_SLOTS_FULL);
    const err = await transport.open().catch((e: unknown) => e);
    expect((err as BleNeedsAllowError).reason).toBe("oldFirmware");
  });

  it("old firmware with its window open keeps the single 800 ms retry and never shows the prompt", async () => {
    const seen: unknown[] = [];
    const { transport, sleeps } = setup(HELLO_STATE_WINDOW_OPEN, { startNotificationsFailures: 1 });
    transport.confirming.subscribe(() => seen.push(transport.confirming.getSnapshot()));
    await transport.open();
    expect(sleeps).toEqual([800]);
    expect(seen).toEqual([]);
  });

  it("old firmware, window open, pairing never completes: BleSecurityError without a confirm wait", async () => {
    const { transport } = setup(HELLO_STATE_WINDOW_OPEN, { startNotificationsFailures: 5 });
    const err = await transport.open().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(BleSecurityError);
    expect((err as BleSecurityError).afterConfirm).toBeNull();
  });

  it("a bonded link or a known bond proceeds with nothing offered", async () => {
    await expect(setup(HELLO_STATE_BONDED).transport.open()).resolves.toBeUndefined();
    await expect(setup(0, {}, true).transport.open()).resolves.toBeUndefined();
  });
});
