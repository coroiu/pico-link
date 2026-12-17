import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BleNeedsAllowError, BleRefusedError, BleSecurityError, BleTimeoutError, BleTransport, BleUsbOnlyError, BleIncompatibleError } from "./ble";
import { BleStatus, decodeHello } from "./bleFrame";
import { FakeGatt, helloBytes } from "./fakeGatt";
import type { FakeGattOptions } from "./fakeGatt";
import { TransportError } from "./types";

const noSleep = () => Promise.resolve();

function setup(opts: Partial<FakeGattOptions> = {}, hello = helloBytes({ maxFrag: 244 })) {
  const gatt = new FakeGatt({ hello, reply: () => ({ payload: Uint8Array.of(1, 2, 3) }), ...opts });
  const transport = new BleTransport({ device: gatt.device, sleep: noSleep });
  return { gatt, transport };
}

beforeEach(() => {
  Object.defineProperty(navigator, "bluetooth", { value: {}, configurable: true });
});
afterEach(() => {
  Reflect.deleteProperty(navigator, "bluetooth");
  vi.useRealTimers();
});

describe("BleTransport", () => {
  it("is a ble transport", () => {
    expect(setup().transport.kind).toBe("ble");
  });

  it("controlIn sends one IN request and returns the reply payload", async () => {
    const { gatt, transport } = setup();
    await transport.open();
    const view = await transport.controlIn(0x04, 0, 128);
    expect([...new Uint8Array(view.buffer, view.byteOffset, view.byteLength)]).toEqual([1, 2, 3]);
    expect(gatt.requests).toEqual([{ bRequest: 0x04, dir: 1, wValue: 0, length: 128, payload: new Uint8Array(0) }]);
  });

  it("controlOut fragments a 1 KB payload without exceeding max_frag, and the firmware reassembles it", async () => {
    const { gatt, transport } = setup();
    await transport.open();
    const payload = Uint8Array.from({ length: 1024 }, (_, i) => (i * 7) & 0xff);
    await transport.controlOut(0x06, 0, payload);
    expect(gatt.writes).toHaveLength(5);
    expect(gatt.writes.every((w) => w.length <= 244)).toBe(true);
    expect(gatt.requests[0].dir).toBe(0);
    expect(gatt.requests[0].length).toBe(1024);
    expect([...gatt.requests[0].payload]).toEqual([...payload]);
  });

  it("uses a small max_frag from hello (MTU 23) for every write", async () => {
    const { gatt, transport } = setup({}, helloBytes({ maxFrag: 20 }));
    await transport.open();
    await transport.controlOut(0x01, 0, new Uint8Array(200));
    expect(gatt.writes.every((w) => w.length <= 20)).toBe(true);
    expect(gatt.requests[0].payload.length).toBe(200);
  });

  it("reassembles a multi-notification reply (GET_LIBRARY sized)", async () => {
    const big = Uint8Array.from({ length: 1035 }, (_, i) => i & 0xff);
    const { transport } = setup({ reply: () => ({ payload: big }) });
    await transport.open();
    const view = await transport.controlIn(0x05, 0, 2048);
    expect([...new Uint8Array(view.buffer, view.byteOffset, view.byteLength)]).toEqual([...big]);
  });

  it("serialises overlapping calls: one request in flight", async () => {
    let inFlight = 0;
    let max = 0;
    const { transport } = setup({
      reply: async () => {
        inFlight += 1;
        max = Math.max(max, inFlight);
        await Promise.resolve();
        inFlight -= 1;
        return {};
      },
    });
    await transport.open();
    await Promise.all([transport.controlIn(2, 0, 8), transport.controlIn(3, 0, 8), transport.controlOut(6, 0, Uint8Array.of(1))]);
    expect(max).toBe(1);
  });

  it("retries a BUSY reply and then succeeds", async () => {
    let n = 0;
    const { transport } = setup({ reply: () => (++n < 3 ? { status: BleStatus.Busy } : { payload: Uint8Array.of(9) }) });
    await transport.open();
    const view = await transport.controlIn(0x02, 0, 8);
    expect(view.getUint8(0)).toBe(9);
    expect(n).toBe(3);
  });

  it("maps STALL to a TransportError, REFUSED to BleRefusedError, USB_ONLY to a logged BleUsbOnlyError", async () => {
    const status = { current: BleStatus.Stall as number };
    const { transport } = setup({ reply: () => ({ status: status.current }) });
    await transport.open();
    await expect(transport.controlIn(0x02, 0, 8)).rejects.toBeInstanceOf(TransportError);
    status.current = BleStatus.Refused;
    await expect(transport.controlOut(0x06, 0, Uint8Array.of(27))).rejects.toBeInstanceOf(BleRefusedError);
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    status.current = BleStatus.UsbOnly;
    await expect(transport.controlIn(0x09, 0, 8)).rejects.toBeInstanceOf(BleUsbOnlyError);
    expect(spy).toHaveBeenCalledOnce();
    spy.mockRestore();
  });

  it("times out after 15 s and keeps working afterwards", async () => {
    vi.useFakeTimers();
    let hang = true;
    const { transport } = setup({ reply: () => (hang ? new Promise(() => {}) : { payload: Uint8Array.of(1) }) });
    await transport.open();
    const p = transport.controlIn(0x02, 0, 8);
    const assertion = expect(p).rejects.toBeInstanceOf(BleTimeoutError);
    await vi.advanceTimersByTimeAsync(15_001);
    await assertion;
    hang = false;
    await expect(transport.controlIn(0x02, 0, 8)).resolves.toBeInstanceOf(DataView);
  });

  it("a timed-out send writes no further fragments into the next request", async () => {
    vi.useFakeTimers();
    const { gatt, transport } = setup({}, helloBytes({ maxFrag: 32 }));
    await transport.open();
    const real = gatt.receive.bind(gatt);
    let release: () => void = () => {};
    let first = true;
    gatt.receive = async (frag: Uint8Array) => {
      await real(frag);
      if (first) {
        first = false;
        await new Promise<void>((r) => (release = r)); // the link stalls on the first fragment
      }
    };
    const p = transport.controlOut(0x06, 0, new Uint8Array(512));
    const assertion = expect(p).rejects.toBeInstanceOf(BleTimeoutError);
    await vi.advanceTimersByTimeAsync(15_001);
    await assertion;
    const before = gatt.writes.length;
    release();
    await vi.advanceTimersByTimeAsync(10);
    expect(gatt.writes.length).toBe(before);
  });

  it("retries the first encrypted access once (the OS pairing prompt)", async () => {
    const { transport } = setup({ startNotificationsFailures: 1 });
    await expect(transport.open()).resolves.toBeUndefined();
  });

  it("reports a pairing that never completes as BleSecurityError and disconnects", async () => {
    const { gatt, transport } = setup({ startNotificationsFailures: 2 });
    await expect(transport.open()).rejects.toBeInstanceOf(BleSecurityError);
    expect(gatt.connected).toBe(false);
  });

  it("refuses up front when not bonded and the window is closed (no bit 7: old firmware)", async () => {
    const { transport } = setup({}, helloBytes({ maxFrag: 244, state: 0 }));
    const err = await transport.open().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(BleNeedsAllowError);
    expect((err as BleNeedsAllowError).reason).toBe("oldFirmware");
  });

  it("full slots are not reported as a refusal (the approval replaces the oldest phone)", async () => {
    const { transport } = setup({}, helloBytes({ maxFrag: 244, state: 0x04 }));
    const err = await transport.open().catch((e: unknown) => e);
    expect((err as BleNeedsAllowError).reason).toBe("oldFirmware");
  });

  it("goes ahead when the window is open, even unbonded", async () => {
    const { transport } = setup({}, helloBytes({ maxFrag: 244, state: 0x02 }));
    await expect(transport.open()).resolves.toBeUndefined();
  });

  it("goes ahead on a closed window when this browser connected before (bond from an earlier visit)", async () => {
    const gatt = new FakeGatt({ hello: helloBytes({ state: 0 }), reply: () => ({}) });
    const transport = new BleTransport({ device: gatt.device, knownBonded: true, sleep: noSleep });
    await expect(transport.open()).resolves.toBeUndefined();
  });

  it("rejects an unknown ble_proto", async () => {
    const { transport } = setup({}, helloBytes({ proto: 2 }));
    await expect(transport.open()).rejects.toBeInstanceOf(BleIncompatibleError);
  });

  it("re-reads hello after encryption and paces from the connection interval (about once a second, never below 1 s)", async () => {
    const { gatt, transport } = setup({}, helloBytes({ maxFrag: 244, intervalUnits: 300 }));
    await transport.open();
    expect(gatt.helloReads).toBe(2);
    expect(transport.minPollIntervalMs).toBe(1500);
    const fast = setup({}, helloBytes({ maxFrag: 244, intervalUnits: 24 }));
    await fast.transport.open();
    expect(fast.transport.minPollIntervalMs).toBe(1000);
  });

  it("refreshes hello while polling so a renegotiated interval reaches the pacing", async () => {
    let t = 0;
    const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244, intervalUnits: 36 }), reply: () => ({}) });
    const transport = new BleTransport({ device: gatt.device, sleep: noSleep, now: () => t });
    await transport.open();
    expect(transport.minPollIntervalMs).toBe(1000);
    gatt.hello = helloBytes({ maxFrag: 244, intervalUnits: 300 });
    await transport.controlIn(2, 0, 8);
    expect(transport.minPollIntervalMs).toBe(1000);
    t = 6000;
    await transport.controlIn(2, 0, 8);
    expect(transport.minPollIntervalMs).toBe(1500);
  });

  it("decodes hello bit 3 as slowed", () => {
    const view = (b: Uint8Array) => new DataView(b.buffer);
    expect(decodeHello(view(helloBytes({ state: 0x09 })))?.slowed).toBe(true);
    expect(decodeHello(view(helloBytes({ state: 0x01 })))?.slowed).toBe(false);
  });

  describe("slowedForAudio", () => {
    async function slowedSetup() {
      let t = 0;
      const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244, state: 0x09 }), reply: () => ({}) });
      const transport = new BleTransport({ device: gatt.device, sleep: noSleep, now: () => t });
      const seen: boolean[] = [];
      transport.slowedForAudio.subscribe(() => seen.push(transport.slowedForAudio.getSnapshot()));
      const poll = async () => {
        t += 6000; // past the 5 s refresh, as a poll about once a second does
        await transport.controlIn(2, 0, 8);
      };
      return { gatt, transport, seen, poll };
    }

    it("is set by the first hello with bit 3, before any request", async () => {
      const { transport } = await slowedSetup();
      expect(transport.slowedForAudio.getSnapshot()).toBe(false);
      await transport.open();
      expect(transport.slowedForAudio.getSnapshot()).toBe(true);
    });

    it("hides only after two consecutive hello reads without the bit; a single clear read does not flicker", async () => {
      const { gatt, transport, seen, poll } = await slowedSetup();
      await transport.open();
      gatt.hello = helloBytes({ maxFrag: 244, state: 0x01 });
      await poll();
      expect(transport.slowedForAudio.getSnapshot()).toBe(true); // one clear read
      gatt.hello = helloBytes({ maxFrag: 244, state: 0x09 });
      await poll();
      gatt.hello = helloBytes({ maxFrag: 244, state: 0x01 });
      await poll();
      expect(transport.slowedForAudio.getSnapshot()).toBe(true); // the slow read reset the count
      await poll();
      expect(transport.slowedForAudio.getSnapshot()).toBe(false);
      expect(seen).toEqual([true, false]);
    });

    it("hello is re-read at most every 5 s, so the hide takes two refreshes (about 10 s of polling)", async () => {
      const { gatt, transport } = await slowedSetup();
      await transport.open();
      gatt.hello = helloBytes({ maxFrag: 244, state: 0x01 });
      const reads = gatt.helloReads;
      for (let i = 0; i < 4; i++) await transport.controlIn(2, 0, 8); // polls inside one refresh window
      expect(gatt.helloReads).toBe(reads);
      expect(transport.slowedForAudio.getSnapshot()).toBe(true);
    });

    it("clears on close", async () => {
      const { transport } = await slowedSetup();
      await transport.open();
      await transport.close();
      expect(transport.slowedForAudio.getSnapshot()).toBe(false);
    });
  });

  it("fires onDisconnect, rejects the in-flight request, and unsubscribes", async () => {
    const { gatt, transport } = setup({ reply: () => new Promise(() => {}) });
    await transport.open();
    const cb = vi.fn();
    const off = transport.onDisconnect(cb);
    const inflight = transport.controlIn(2, 0, 8);
    const assertion = expect(inflight).rejects.toBeInstanceOf(TransportError);
    await Promise.resolve();
    gatt.drop();
    await assertion;
    expect(cb).toHaveBeenCalledOnce();
    off();
    gatt.drop();
    expect(cb).toHaveBeenCalledOnce();
  });

  it("close disconnects the GATT server", async () => {
    const { gatt, transport } = setup();
    await transport.open();
    await transport.close();
    expect(gatt.connected).toBe(false);
    await expect(transport.controlIn(2, 0, 8)).rejects.toBeInstanceOf(TransportError);
  });
});
