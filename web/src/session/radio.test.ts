import { describe, expect, it, vi } from "vitest";
import { Session } from "./session";
import { RadioController } from "./radio";
import { LibraryController } from "./library";
import { FakeTransport } from "../transport/fake";
import type { FakeTransportOptions } from "../transport/fake";
import { emptyHomeSnapshot } from "../proto/telemetry";
import type { HomeSnapshot } from "../proto/telemetry";
import { OpError } from "../proto/ops";
import { PL_CFG_REQ_GET_RADIO } from "../transport/types";

function snapshotWithRadioRev(rev: number): HomeSnapshot {
  return { ...emptyHomeSnapshot(), snapSeq: 1, extras: { libraryRev: 0, hostPreviewActive: false, deviceEditorOpen: false, deviceEditorEffectId: 0, presetsReady: true, codecFallbackReason: 0, radioRev: rev, batteryPercent: null } };
}

async function startedSession(fakeOpts: FakeTransportOptions = {}): Promise<{ session: Session; transport: FakeTransport }> {
  const transport = new FakeTransport({ enableRadio: true, snapshot: () => snapshotWithRadioRev(1), ...fakeOpts });
  const session = new Session(transport, { now: () => 0, visibilityDocument: undefined });
  await session.start();
  return { session, transport };
}

describe("RadioController.opsAvailable", () => {
  it("is false without enableRadio (info_ver 1, no op_mask)", async () => {
    const { session } = await startedSession({ enableRadio: false });
    const controller = new RadioController(session);
    expect(controller.opsAvailable()).toBe(false);
    await session.stop();
  });

  it("is true once GET_INFO reports v2 with the radio op bits (7..12) set", async () => {
    const { session } = await startedSession();
    const controller = new RadioController(session);
    expect(controller.opsAvailable()).toBe(true);
    await session.stop();
  });
});

describe("RadioController.checkForRadioChange / refreshRadio", () => {
  it("refreshes on the first check and populates the store", async () => {
    const { session } = await startedSession();
    const controller = new RadioController(session);
    await controller.refreshRadio();
    const state = controller.store.getSnapshot();
    expect(state.phase).toBe("ready");
    expect(state.snapshot.radioRev).toBe(1);
    await session.stop();
  });

  it("does not refetch when radio_rev is unchanged", async () => {
    const { session, transport } = await startedSession();
    const controller = new RadioController(session);
    // Prime `lastKnownRev` deterministically -- `checkForRadioChange`
    // itself races Session's own background telemetry poll for
    // `snapshotRef.current` (same race `LibraryController.
    // checkForLibraryChange` has), which this test isn't exercising.
    await controller.refreshRadio();
    const spy = vi.spyOn(transport, "controlIn");
    await controller.checkForRadioChange();
    const radioCalls = spy.mock.calls.filter((call) => call[0] === PL_CFG_REQ_GET_RADIO).length;
    expect(radioCalls).toBe(0); // no new GET_RADIO call -- radio_rev is still 1
    await session.stop();
  });

  it("goes to phase unavailable when ops aren't supported", async () => {
    const { session } = await startedSession({ enableRadio: false });
    const controller = new RadioController(session);
    await controller.checkForRadioChange();
    expect(controller.store.getSnapshot().phase).toBe("unavailable");
    await session.stop();
  });
});

describe("RadioController fetch errors", () => {
  it("retries on the next check after a failed read, even at the same radio_rev", async () => {
    const { session, transport } = await startedSession();
    const controller = new RadioController(session, { stallToleranceMs: 0 });
    await vi.waitFor(() => expect(session.snapshotRef.current).not.toBeNull());
    await controller.checkForRadioChange();
    expect(controller.store.getSnapshot().phase).toBe("ready");

    const read = transport.controlIn.bind(transport);
    let fail = true;
    vi.spyOn(transport, "controlIn").mockImplementation((bRequest, wValue, length) => {
      if (bRequest === PL_CFG_REQ_GET_RADIO && fail) {
        fail = false;
        return Promise.reject(new Error("stall"));
      }
      return read(bRequest, wValue, length);
    });
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().phase).toBe("error");
    await controller.checkForRadioChange();
    expect(controller.store.getSnapshot().phase).toBe("ready");
    await session.stop();
  });
});

/** Makes every request fail, as EP0 does while the dongle searches, until `release()`. */
function stall(transport: FakeTransport) {
  let stalled = false;
  const controlIn = transport.controlIn.bind(transport);
  const controlOut = transport.controlOut.bind(transport);
  vi.spyOn(transport, "controlIn").mockImplementation((r, v, l) => (stalled ? Promise.reject(new Error("stall")) : controlIn(r, v, l)));
  vi.spyOn(transport, "controlOut").mockImplementation((r, v, b) => (stalled ? Promise.reject(new Error("stall")) : controlOut(r, v, b)));
  return {
    begin: () => (stalled = true),
    release: () => (stalled = false),
  };
}

describe("RadioController during a search's stalls", () => {
  it("keeps the page's state and retries an op until the dongle answers", async () => {
    const { session, transport } = await startedSession();
    const controller = new RadioController(session);
    await controller.refreshRadio();
    const stalls = stall(transport);

    stalls.begin();
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().phase).toBe("ready");

    const op = controller.startScan();
    await new Promise((r) => setTimeout(r, 60));
    expect(controller.store.getSnapshot().scanPending).toBe(true);
    stalls.release();
    expect((await op).kind).toBe("done");
    await session.stop();
  });

  it("gives up once the stall outlasts the tolerance", async () => {
    const { session, transport } = await startedSession();
    const controller = new RadioController(session, { stallToleranceMs: 40 });
    await controller.refreshRadio();
    stall(transport).begin();
    expect((await controller.startScan()).kind).toBe("failed");
    expect(controller.store.getSnapshot().scanPending).toBe(false);
    await controller.refreshRadio();
    await new Promise((r) => setTimeout(r, 50));
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().phase).toBe("error");
    await session.stop();
  });
});

describe("RadioController.startScan / stopScan", () => {
  it("starts a scan and surfaces the seeded candidates via a refresh", async () => {
    const { session, transport } = await startedSession();
    transport.setScanCandidates([{ addr: "02:00:00:00:00:20", bars: 3, alreadyPaired: false, name: "Cans" }]);
    const controller = new RadioController(session);

    const outcome = await controller.startScan();
    expect(outcome.kind).toBe("done");
    if (outcome.kind === "done") expect(outcome.word).toBeGreaterThan(0);

    await controller.refreshRadio();
    const snap = controller.store.getSnapshot().snapshot;
    expect(snap.discovering).toBe(true);
    expect(snap.scanOwner).toBe("host");
    expect(snap.scan).toHaveLength(1);
    expect(snap.scan[0].name).toBe("Cans");
    await session.stop();
  });

  it("SCAN_START is idempotent against its own running scan", async () => {
    const { session } = await startedSession();
    const controller = new RadioController(session);
    const first = await controller.startScan();
    const second = await controller.startScan();
    expect(first.kind).toBe("done");
    expect(second.kind).toBe("done");
    if (first.kind === "done" && second.kind === "done") expect(second.word).toBe(first.word);
    await session.stop();
  });

  it("stops a running scan", async () => {
    const { session } = await startedSession();
    const controller = new RadioController(session);
    await controller.startScan();
    const outcome = await controller.stopScan();
    expect(outcome.kind).toBe("done");
    expect(controller.store.getSnapshot().snapshot.discovering).toBe(false);
    await session.stop();
  });
});

describe("RadioController.connect / disconnect / forget / setDeviceQuality", () => {
  it("connect to an unknown address rejects UNKNOWN_DEVICE", async () => {
    const { session } = await startedSession();
    const controller = new RadioController(session);
    const outcome = await controller.connect("02:00:00:00:00:99");
    expect(outcome).toEqual({ kind: "rejected", error: OpError.UnknownDevice });
    await session.stop();
  });

  it("connect to a discovered audio sink records an in-flight attempt with a nonzero attempt_seq", async () => {
    const { session, transport } = await startedSession();
    transport.setScanCandidates([{ addr: "02:00:00:00:00:20", bars: 3, alreadyPaired: false, name: "Cans" }]);
    const controller = new RadioController(session);

    const outcome = await controller.connect("02:00:00:00:00:20");
    expect(outcome.kind).toBe("done");
    if (outcome.kind === "done") expect(outcome.word).toBeGreaterThan(0);

    await controller.refreshRadio();
    const snap = controller.store.getSnapshot().snapshot;
    expect(snap.connecting).toBe(true);
    expect(snap.attempt?.addr).toBe("02:00:00:00:00:20");
    expect(snap.attempt?.initiator).toBe("host");
    await session.stop();
  });

  it("a second CONNECT while one is in flight is RADIO_BUSY", async () => {
    const { session, transport } = await startedSession();
    transport.setScanCandidates([
      { addr: "02:00:00:00:00:20", bars: 3, alreadyPaired: false, name: "Cans" },
      { addr: "02:00:00:00:00:21", bars: 3, alreadyPaired: false, name: "Other" },
    ]);
    const controller = new RadioController(session);
    await controller.connect("02:00:00:00:00:20");
    const second = await controller.connect("02:00:00:00:00:21");
    expect(second).toEqual({ kind: "rejected", error: OpError.RadioBusy });
    await session.stop();
  });

  it("resolving a connect attempt ok, then DISCONNECT, round-trips through GET_RADIO", async () => {
    const { session, transport } = await startedSession();
    transport.setScanCandidates([{ addr: "02:00:00:00:00:20", bars: 3, alreadyPaired: false, name: "Cans" }]);
    const controller = new RadioController(session);
    await controller.connect("02:00:00:00:00:20");
    transport.resolveConnectAttempt("ok");

    await controller.refreshRadio();
    let snap = controller.store.getSnapshot().snapshot;
    expect(snap.connecting).toBe(false);
    expect(snap.attempt).toBeUndefined();
    expect(snap.lastOutcome?.result).toBe("ok");

    const disconnectOutcome = await controller.disconnect("02:00:00:00:00:20");
    expect(disconnectOutcome.kind).toBe("done");

    const notConnected = await controller.disconnect("02:00:00:00:00:20");
    expect(notConnected).toEqual({ kind: "rejected", error: OpError.NotConnected });
    await session.stop();
  });

  it("FORGET an unknown device rejects UNKNOWN_DEVICE; a known one succeeds", async () => {
    const { session, transport } = await startedSession({
      library: { libraryRev: 1, presetsReady: true, maxEffects: 8, maxDevices: 8, effects: [], devices: [{ addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans" }] },
    });
    const controller = new RadioController(session);
    const unknown = await controller.forget("02:00:00:00:00:99");
    expect(unknown).toEqual({ kind: "rejected", error: OpError.UnknownDevice });

    const known = await controller.forget("02:00:00:00:00:20");
    expect(known.kind).toBe("done");
    expect(transport.currentLibrarySnapshotForTest().devices).toHaveLength(0);
    await session.stop();
  });

  it("SET_DEVICE_QUALITY out of range rejects INVALID_REQUEST", async () => {
    const { session } = await startedSession({
      library: { libraryRev: 1, presetsReady: true, maxEffects: 8, maxDevices: 8, effects: [], devices: [{ addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans" }] },
    });
    const controller = new RadioController(session);
    const outcome = await controller.setDeviceQuality("02:00:00:00:00:20", 9);
    expect(outcome).toEqual({ kind: "rejected", error: OpError.InvalidRequest });
    await session.stop();
  });

  it("unavailable when radio ops aren't advertised", async () => {
    const { session } = await startedSession({ enableRadio: false });
    const controller = new RadioController(session);
    expect(await controller.startScan()).toEqual({ kind: "unavailable" });
    expect(await controller.connect("02:00:00:00:00:20")).toEqual({ kind: "unavailable" });
    await session.stop();
  });
});

const CANS = "02:00:00:00:00:20";
const pairedLibrary = (connected: boolean) => ({ libraryRev: 1, presetsReady: true, maxEffects: 8, maxDevices: 8, effects: [], devices: [{ addr: CANS, presetId: 0, connected, name: "Cans" }] });
const candidate = { addr: "02:00:00:00:00:21", bars: 3, alreadyPaired: false, name: "New" };

describe("RadioController outcomes and cancel", () => {
  it("reports the outcome of its own attempt once, with the last step seen", async () => {
    const { session, transport } = await startedSession({ library: pairedLibrary(false) });
    const controller = new RadioController(session);
    await controller.connect(CANS);
    transport.patchRadio({ attempt: { seq: 1, addr: CANS, initiator: "host", step: "settingUpAudio", retries: 0 } });
    await controller.refreshRadio();
    transport.resolveConnectAttempt("failed", 2);
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().outcome).toMatchObject({ result: "failed", reason: 2, step: "settingUpAudio" });
    controller.dismissOutcome();
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().outcome).toBeUndefined();
    await session.stop();
  });

  it("ignores an outcome left over from before the page loaded", async () => {
    const { session, transport } = await startedSession();
    transport.patchRadio({ lastOutcome: { seq: 9, addr: CANS, result: "failed", reason: 1 } });
    const controller = new RadioController(session);
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().outcome).toBeUndefined();
    await session.stop();
  });

  it("cancels its own attempt", async () => {
    const { session } = await startedSession({ library: pairedLibrary(false) });
    const controller = new RadioController(session);
    await controller.connect(CANS);
    expect(await controller.cancelConnect(CANS)).toEqual({ kind: "done", word: 0 });
    expect(controller.store.getSnapshot().snapshot.attempt).toBeUndefined();
    expect(controller.store.getSnapshot().outcome?.result).toBe("cancelled");
    await session.stop();
  });

  it("is DEVICE_BUSY while the dongle's own wizard is open", async () => {
    const { session, transport } = await startedSession({ library: pairedLibrary(true) });
    transport.patchRadio({ deviceWizardOpen: true });
    const controller = new RadioController(session);
    expect(await controller.startScan()).toEqual({ kind: "rejected", error: OpError.DeviceBusy });
    expect(await controller.disconnect(CANS)).toEqual({ kind: "rejected", error: OpError.DeviceBusy });
    await session.stop();
  });

  it("a scripted scan and pair plays through to a saved, connected device", async () => {
    let t = 0;
    const { session, transport } = await startedSession({ radioScript: { now: () => t, foundEveryMs: 100, scanMs: 1000, stepMs: 100 } });
    transport.setScanCandidates([candidate]);
    const controller = new RadioController(session);
    await controller.startScan();
    expect(controller.store.getSnapshot().snapshot.scan).toHaveLength(0);
    t = 150;
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().snapshot.scan.map((e) => e.name)).toEqual(["New"]);
    await controller.connect(candidate.addr);
    expect(controller.store.getSnapshot().snapshot.discovering).toBe(false);
    t = 260;
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().snapshot.attempt?.step).toBe("pairing");
    t = 1000;
    await controller.refreshRadio();
    expect(controller.store.getSnapshot().outcome?.result).toBe("ok");
    expect(transport.currentLibrarySnapshotForTest().devices).toMatchObject([{ name: "New", connected: true }]);
    await session.stop();
  });
});

describe("shared HOST_OP sequence", () => {
  it("never hands the library and radio controllers the same seq", async () => {
    const { session, transport } = await startedSession({ enableLibrary: true, library: pairedLibrary(true) });
    const radio = new RadioController(session);
    const library = new LibraryController(session);
    const spy = vi.spyOn(transport, "controlOut");
    await Promise.all([radio.disconnect(CANS), library.assign(CANS, 0), radio.forget(CANS)]);
    const seqs = spy.mock.calls.map((call) => call[2][2]);
    expect(new Set(seqs).size).toBe(3);
    await session.stop();
  });
});
