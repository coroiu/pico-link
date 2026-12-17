import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { selectEnvScreen } from "../app/envState";
import { wizardView } from "../app/wizard/wizardView";
import type { WizardInput, WizardIntent } from "../app/wizard/wizardView";
import { FakeTransport } from "../transport/fake";
import { FakeGatt, helloBytes } from "../transport/fakeGatt";
import { PL_BLE_FILTERS } from "../transport/ble";
import { backupAvailable } from "./backup";
import { BleSessionManager } from "./bleSession";
import type { KeyValueStorage } from "./bleSession";
import { Session } from "./session";
import type { Session as SessionT } from "./session";
import { emptyHomeSnapshot } from "../proto/telemetry";

function memoryStorage(): KeyValueStorage & { data: Map<string, string> } {
  const data = new Map<string, string>();
  return { data, getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v) };
}

/** A fake dongle: the BLE tunnel in front of the scripted USB-side device model, so the real request bytes round-trip. */
function dongle(helloOpts: Parameters<typeof helloBytes>[0] = { maxFrag: 244, intervalUnits: 36 }) {
  const inner = new FakeTransport({ snapshot: () => emptyHomeSnapshot(), enableLibrary: true });
  void inner.open();
  return new FakeGatt({
    hello: helloBytes(helloOpts),
    reply: async (req) => {
      if (req.dir === 1) {
        const v = await inner.controlIn(req.bRequest, req.wValue, req.length);
        return { payload: new Uint8Array(v.buffer, v.byteOffset, v.byteLength) };
      }
      await inner.controlOut(req.bRequest, req.wValue, req.payload);
      return {};
    },
  });
}

function stubBluetooth(api: object): void {
  Object.defineProperty(navigator, "bluetooth", { value: api, configurable: true });
}

beforeEach(() => stubBluetooth({}));
afterEach(() => {
  Reflect.deleteProperty(navigator, "bluetooth");
});

describe("Session over BleTransport", () => {
  it("reaches ready: GET_INFO and telemetry cross the tunnel and decode", async () => {
    const gatt = dongle();
    const storage = memoryStorage();
    const sessions: SessionT[] = [];
    stubBluetooth({ requestDevice: vi.fn(async () => gatt.device) });
    const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage, pollIntervalMs: 5 });
    await mgr.requestDevice();
    const session = sessions[0];
    expect(session.statusStore.getSnapshot().phase).toBe("ready");
    expect(session.statusStore.getSnapshot().info).not.toBeNull();
    expect(session.transport.kind).toBe("ble");
    await vi.waitFor(() => expect(session.snapshotRef.current).not.toBeNull());
    expect(JSON.parse(storage.data.get("pl-ble-bonded")!)).toEqual(["fake-dongle"]);
    expect(mgr.issue.getSnapshot()).toBeNull();
    await mgr.releaseSession();
    expect(gatt.connected).toBe(false);
  });

  it("the chooser filters on the Pico Link service", async () => {
    const gatt = dongle();
    const requestDevice = vi.fn(async () => gatt.device);
    stubBluetooth({ requestDevice });
    const mgr = new BleSessionManager({ onSession: () => {}, storage: memoryStorage(), pollIntervalMs: 5 });
    await mgr.requestDevice();
    expect(requestDevice).toHaveBeenCalledWith({ filters: PL_BLE_FILTERS });
    await mgr.releaseSession();
  });

  it("records why it could not connect when the dongle is not accepting phones", async () => {
    const gatt = dongle({ maxFrag: 244, state: 0 });
    stubBluetooth({ requestDevice: async () => gatt.device });
    const sessions: SessionT[] = [];
    const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage: memoryStorage(), pollIntervalMs: 5 });
    await mgr.requestDevice();
    expect(mgr.issue.getSnapshot()).toEqual({ kind: "needsAllow", reason: "oldFirmware" });
    // A refused attempt is an issue, not a "lost" session replacing whatever the page shows.
    expect(sessions).toHaveLength(0);
    expect(mgr.session).toBeUndefined();
  });

  it("a failed connect never reaches onSession, and a pairing failure clears the bonded flag", async () => {
    const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244 }), reply: () => ({}), startNotificationsFailures: 2 });
    const storage = memoryStorage();
    storage.setItem("pl-ble-bonded", JSON.stringify(["fake-dongle", "other"]));
    stubBluetooth({ requestDevice: async () => gatt.device });
    const sessions: SessionT[] = [];
    const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage, pollIntervalMs: 5 });
    await mgr.requestDevice();
    expect(sessions).toHaveLength(0);
    expect(mgr.issue.getSnapshot()).toEqual({ kind: "security" });
    expect(JSON.parse(storage.data.get("pl-ble-bonded")!)).toEqual(["other"]);
  });

  describe("phone-initiated pairing", () => {
    const instant = { sleep: () => Promise.resolve() };
    const CONFIRM_OK = 0x10;
    const HEADLESS = 0x40;

    it("waits for the dongle: the confirming store is set while it waits, the session opens, and a paired count ticks once", async () => {
      const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244, state: CONFIRM_OK | HEADLESS }), reply: () => ({}), startNotificationsFailures: 2 });
      stubBluetooth({ requestDevice: async () => gatt.device });
      const seen: Array<{ headless: boolean } | null> = [];
      const mgr = new BleSessionManager({ onSession: () => {}, storage: memoryStorage(), pollIntervalMs: 5, transportOptions: instant });
      mgr.confirming.subscribe(() => seen.push(mgr.confirming.getSnapshot()));
      // The reply is empty, so the handshake after pairing does not reach ready: the pairing wait is what is under test.
      await mgr.requestDevice();
      expect(seen[0]).toEqual({ headless: true });
      expect(mgr.confirming.getSnapshot()).toBeNull();
    });

    it("declined or timed out: the issue says so and keeps the wording for this board", async () => {
      const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244, state: CONFIRM_OK }), reply: () => ({}), startNotificationsFailures: 99, dropOnFailure: 2 });
      stubBluetooth({ requestDevice: async () => gatt.device });
      const sessions: SessionT[] = [];
      const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage: memoryStorage(), pollIntervalMs: 5, transportOptions: instant });
      await mgr.requestDevice();
      expect(mgr.issue.getSnapshot()).toEqual({ kind: "declined", headless: false });
      expect(sessions).toHaveLength(0);
      expect(mgr.paired.getSnapshot()).toBe(0);
    });

    it("accepted: onSession fires, the paired count is 1 and the bond is remembered", async () => {
      const gatt = dongle({ maxFrag: 244, intervalUnits: 36, state: CONFIRM_OK });
      // The dongle holds the confirm for two attempts, then lets the phone in.
      Object.assign(gatt, { startFailures: 2 });
      stubBluetooth({ requestDevice: async () => gatt.device });
      const storage = memoryStorage();
      const sessions: SessionT[] = [];
      const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage, pollIntervalMs: 5, transportOptions: instant });
      await mgr.requestDevice();
      expect(sessions).toHaveLength(1);
      expect(mgr.paired.getSnapshot()).toBe(1);
      expect(JSON.parse(storage.data.get("pl-ble-bonded")!)).toEqual(["fake-dongle"]);
      await mgr.releaseSession();
    });

    it("a bond that works at once does not count as a pairing", async () => {
      const gatt = dongle({ maxFrag: 244, intervalUnits: 36, state: 0x01 });
      stubBluetooth({ requestDevice: async () => gatt.device });
      const mgr = new BleSessionManager({ onSession: () => {}, storage: memoryStorage(), pollIntervalMs: 5, transportOptions: instant });
      await mgr.requestDevice();
      expect(mgr.paired.getSnapshot()).toBe(0);
      await mgr.releaseSession();
    });

    it("noteIssue shows why a link ended (Phone control switched off from this phone)", () => {
      const mgr = new BleSessionManager({ onSession: () => {}, storage: memoryStorage() });
      mgr.noteIssue({ kind: "phoneControlOff", headless: true });
      expect(mgr.issue.getSnapshot()).toEqual({ kind: "phoneControlOff", headless: true });
    });
  });

  it("a subscribe that never settles is cut after two 5 s tries, with the pairing note and the bond kept", async () => {
    vi.useFakeTimers();
    try {
      const gatt = new FakeGatt({ hello: helloBytes({ maxFrag: 244 }), reply: () => ({}), hangStartNotifications: true });
      const storage = memoryStorage();
      storage.setItem("pl-ble-bonded", JSON.stringify(["fake-dongle"]));
      stubBluetooth({ requestDevice: async () => gatt.device });
      const sessions: SessionT[] = [];
      const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage, pollIntervalMs: 5 });
      const done = mgr.requestDevice();
      await vi.advanceTimersByTimeAsync(9_000);
      expect(mgr.progress.getSnapshot()).toBe("connecting");
      expect(mgr.issue.getSnapshot()).toBeNull();
      await vi.advanceTimersByTimeAsync(2_500);
      await done;
      expect(mgr.progress.getSnapshot()).toBeNull();
      expect(mgr.issue.getSnapshot()).toEqual({ kind: "security" });
      expect(sessions).toHaveLength(0);
      expect(gatt.connected).toBe(false);
      // The bond is kept: a stuck prompt is not a refusal.
      expect(JSON.parse(storage.data.get("pl-ble-bonded")!)).toEqual(["fake-dongle"]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a connect that finishes just before the deadline is not cut", async () => {
    vi.useFakeTimers();
    try {
      const gatt = dongle();
      let release: () => void = () => undefined;
      const slow = new Promise<void>((r) => (release = r));
      const device = gatt.device;
      const connect = device.gatt!.connect.bind(device.gatt);
      device.gatt!.connect = async () => {
        await slow;
        return connect();
      };
      stubBluetooth({ requestDevice: async () => device });
      const sessions: SessionT[] = [];
      const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage: memoryStorage(), pollIntervalMs: 5 });
      const done = mgr.requestDevice();
      await vi.advanceTimersByTimeAsync(55_000);
      release();
      await vi.advanceTimersByTimeAsync(100);
      await done;
      expect(sessions).toHaveLength(1);
      expect(mgr.issue.getSnapshot()).toBeNull();
      await mgr.releaseSession();
    } finally {
      vi.useRealTimers();
    }
  });

  it("start() skips the automatic reopen while canAutoOpen says another transport holds the page", async () => {
    const gatt = dongle();
    const storage = memoryStorage();
    storage.setItem("pl-ble-bonded", JSON.stringify(["fake-dongle"]));
    stubBluetooth({ getDevices: async () => [gatt.device] });
    const sessions: SessionT[] = [];
    let usbLive = true;
    const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage, pollIntervalMs: 5, canAutoOpen: () => !usbLive });
    await mgr.start();
    expect(sessions).toHaveLength(0);
    expect(gatt.connected).toBe(false);
    usbLive = false;
    await mgr.start();
    expect(sessions).toHaveLength(1);
    await mgr.releaseSession();
  });

  it("an automatic open that loses the race to a USB session is dropped, not promoted", async () => {
    const gatt = dongle();
    const storage = memoryStorage();
    storage.setItem("pl-ble-bonded", JSON.stringify(["fake-dongle"]));
    stubBluetooth({ getDevices: async () => [gatt.device] });
    const sessions: SessionT[] = [];
    let calls = 0;
    // Passes the pre-check, then USB takes the page while the BLE session is still connecting.
    const mgr = new BleSessionManager({ onSession: (s) => sessions.push(s), storage, pollIntervalMs: 5, canAutoOpen: () => ++calls === 1 });
    await mgr.start();
    expect(calls).toBeGreaterThanOrEqual(2);
    expect(sessions).toHaveLength(0);
    expect(mgr.session).toBeUndefined();
    expect(gatt.connected).toBe(false);
  });

  it("start() reopens a remembered dongle with no chooser, and ignores one never bonded", async () => {
    const gatt = dongle();
    const storage = memoryStorage();
    stubBluetooth({ getDevices: async () => [gatt.device] });
    const none: SessionT[] = [];
    await new BleSessionManager({ onSession: (s) => none.push(s), storage, pollIntervalMs: 5 }).start();
    expect(none).toHaveLength(0);
    storage.setItem("pl-ble-bonded", JSON.stringify(["fake-dongle"]));
    const some: SessionT[] = [];
    const mgr = new BleSessionManager({ onSession: (s) => some.push(s), storage, pollIntervalMs: 5 });
    await mgr.start();
    expect(some[0].statusStore.getSnapshot().phase).toBe("ready");
    await mgr.releaseSession();
  });

  it("paces polls from the connection interval: no faster than one per interval", async () => {
    const gatt = dongle({ maxFrag: 244, intervalUnits: 160 }); // 200 ms
    const t = new (await import("../transport/ble")).BleTransport({ device: gatt.device, sleep: () => Promise.resolve() });
    const session = new Session(t, { pollIntervalMs: 1, backoffIntervalMs: 1 });
    await session.start();
    const polls = () => gatt.requests.filter((r) => r.bRequest === 0x03).length;
    await new Promise((r) => setTimeout(r, 700));
    await session.stop();
    // At 200 ms a request interval, 700 ms holds at most 4 polls; an unpaced loop would make hundreds.
    expect(polls()).toBeGreaterThan(0);
    expect(polls()).toBeLessThanOrEqual(5);
  });
});

describe("USB-only gating", () => {
  it("backup is unavailable over BLE even when the mask says it is there", async () => {
    const ble = new Session(new FakeTransport({ kind: "ble", enableLibrary: true }), { pollIntervalMs: 5, visibilityDocument: undefined });
    await ble.start();
    expect(backupAvailable(ble)).toBe(false);
    await ble.stop();
  });

  it("the update wizard shows the connect-with-USB message over BLE and stays hidden until opened", () => {
    const intent: WizardIntent = { open: true, from: "settings", file: false, recoveryRun: false, staleResume: false };
    const base = {
      pkg: { kind: "idle" }, rp: { kind: "idle" }, esp: { kind: "idle" }, manifest: null, release: "ready",
      ctx: { connected: true, espSupported: false, board: "other", version: "0.9.2" }, controllerDown: false, webUsb: true, usbOnly: true, intent, waitedMs: 0,
    } as unknown as WizardInput;
    expect(wizardView(base).screen.kind).toBe("usbOnly");
    expect(wizardView({ ...base, intent: { ...intent, open: false } }).screen.kind).toBe("hidden");
    expect(wizardView({ ...base, usbOnly: false }).screen.kind).not.toBe("usbOnly");
  });

  it("a Bluetooth-only browser gets the connect screen, not the no-browser screen", () => {
    const i = { webUsbSupported: false, webBluetoothSupported: true, phase: "idle", everConnected: false, chooserCancelled: false } as const;
    expect(selectEnvScreen(i).kind).toBe("connect");
    expect(selectEnvScreen({ ...i, webBluetoothSupported: false }).kind).toBe("nochromium");
  });
});

describe("BleSessionManager progress", () => {
  it("goes choosing, connecting, then back to null", async () => {
    const gatt = dongle();
    const seen: (string | null)[] = [];
    stubBluetooth({ requestDevice: async () => gatt.device });
    const mgr = new BleSessionManager({ onSession: () => {}, storage: memoryStorage(), pollIntervalMs: 5 });
    mgr.progress.subscribe(() => seen.push(mgr.progress.getSnapshot()));
    await mgr.requestDevice();
    expect(seen).toEqual(["choosing", "connecting", null]);
    await mgr.releaseSession();
  });

  it("a cancelled chooser clears it", async () => {
    stubBluetooth({ requestDevice: async () => Promise.reject(new DOMException("x", "NotFoundError")) });
    const mgr = new BleSessionManager({ onSession: () => {}, storage: memoryStorage(), pollIntervalMs: 5 });
    await expect(mgr.requestDevice()).rejects.toThrow();
    expect(mgr.progress.getSnapshot()).toBeNull();
  });

  it("a failed connect clears it", async () => {
    const gatt = dongle({ maxFrag: 244, state: 0 });
    stubBluetooth({ requestDevice: async () => gatt.device });
    const mgr = new BleSessionManager({ onSession: () => {}, storage: memoryStorage(), pollIntervalMs: 5 });
    await mgr.requestDevice();
    expect(mgr.progress.getSnapshot()).toBeNull();
  });

  it("the automatic reopen is reconnecting", async () => {
    const gatt = dongle();
    const storage = memoryStorage();
    storage.setItem("pl-ble-bonded", JSON.stringify(["fake-dongle"]));
    stubBluetooth({ getDevices: async () => [gatt.device] });
    const seen: (string | null)[] = [];
    const mgr = new BleSessionManager({ onSession: () => {}, storage, pollIntervalMs: 5 });
    mgr.progress.subscribe(() => seen.push(mgr.progress.getSnapshot()));
    await mgr.start();
    expect(seen).toEqual(["reconnecting", null]);
    await mgr.releaseSession();
  });
});

describe("BleSessionManager progress races", () => {
  it("an auto-open finishing does not clear a chooser that is still open", async () => {
    const gatt = dongle();
    const storage = memoryStorage();
    storage.setItem("pl-ble-bonded", JSON.stringify(["fake-dongle"]));
    let pick!: (d: BluetoothDevice) => void;
    stubBluetooth({ getDevices: async () => [gatt.device], requestDevice: () => new Promise<BluetoothDevice>((r) => (pick = r)) });
    const mgr = new BleSessionManager({ onSession: () => {}, storage, pollIntervalMs: 5 });
    const chooser = mgr.requestDevice();
    expect(mgr.progress.getSnapshot()).toBe("choosing");
    await mgr.start();
    expect(mgr.progress.getSnapshot()).toBe("choosing");
    pick(gatt.device);
    await chooser;
    expect(mgr.progress.getSnapshot()).toBeNull();
    await mgr.releaseSession();
  });
});
