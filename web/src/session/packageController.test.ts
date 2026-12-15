// @vitest-environment node
import { describe, expect, it, vi } from "vitest";
import { type BoardContext, type PackageRecord, type PackageState, PackageController, type PackageStorage, expectsPackageDisconnect, firmwareIsRelease } from "./packageController";
import { EspController, type EspEnv } from "./espController";
import { UpdateController, type UpdateEnv } from "./updateController";
import { FakePicoboot } from "../update/fakePicoboot";
import { patternUf2 } from "../update/testUf2";
import { fakeRelease } from "../update/testRelease";
import { ApprovedMissingError, parseApproved } from "../update/esp/approved";
import { FakeEspRom } from "../update/esp/fakeEspRom";
import { FakeUpdaterPipe } from "../update/esp/fakeUpdaterPipe";
import { checkRelease, parseEsp32Entry } from "../update/esp/manifest";
import { approvedText, makeRelease } from "../update/esp/testImages";
import { UpdaterLink } from "../update/esp/updaterLink";
import { type FirmwareManifest } from "../update/sources";

const rpDev = {} as USBDevice;
const running = { id: "running" } as unknown as USBDevice;
const updater = { id: "updater" } as unknown as USBDevice;

const CUSTOM: BoardContext = { connected: true, espSupported: true, version: "v0.1.0" };

function memStorage(initial: PackageRecord | null = null): PackageStorage & { rec: PackageRecord | null } {
  const s = {
    rec: initial,
    load: () => s.rec,
    save: (r: PackageRecord) => void (s.rec = r),
    clear: () => void (s.rec = null),
  };
  return s;
}

interface Opts {
  /** The board the RP image identifies. */
  board?: "pico_link_hw" | "pimoroni_pico_plus2_w_rp2350";
  controllerOnBoard?: "current" | "blank";
  approved?: boolean;
  rpHciBaud?: number;
  corruptRp?: boolean;
  storage?: PackageStorage;
  /** The release's Pimoroni entry holds a pico_link_hw image (a mislabelled release). */
  mislabelledPimoroni?: boolean;
}

async function setup(o: Opts = {}) {
  const board = o.board ?? "pico_link_hw";
  const fake = new FakePicoboot();
  fake.installBoardName(board);
  const events: string[] = [];
  const uf2s = { pico_link_hw: patternUf2(8192, false, "pico_link_hw"), pimoroni_plus2w: patternUf2(8192, false, o.mislabelledPimoroni ? "pico_link_hw" : "pimoroni_pico_plus2_w_rp2350") };
  const fetchFn = await fakeRelease(uf2s, { events, corrupt: o.corruptRp ? "pico_link-hw.uf2" : undefined });
  const rpEnv: UpdateEnv = {
    runningDevice: () => rpDev,
    requestBootsel: async () => void events.push("rp:bootsel"),
    chooseRunning: async () => rpDev,
    findBootrom: async () => rpDev,
    chooseBootrom: async () => rpDev,
    openPicoboot: async () => fake,
  };
  const rp = new UpdateController(rpEnv, { bootromPollMs: 1, bootromPollTries: 3, fetchFn });
  await rp.refreshLatest();
  const m = rp.latest.getSnapshot() as FirmwareManifest;
  expect(m.boards.pico_link_hw?.version).toBe("v0.2.0");

  const { files, json } = await makeRelease();
  const entry = parseEsp32Entry(json)!;
  const segments = await checkRelease(entry, files);
  const rom = new FakeEspRom();
  if (o.controllerOnBoard === "current") for (const s of segments) rom.flash.set(s.data, s.offset);
  const pipe = new FakeUpdaterPipe(rom);
  const env = { entered: false, approvedText: null as string | null, approvedMissing: o.approved === false, approvedFetchFails: false };
  const espEnv: EspEnv = {
    runningDevice: () => running,
    async enterUpdater() {
      events.push("esp:enter");
      env.entered = true;
    },
    findUpdater: async () => (env.entered ? updater : null),
    chooseUpdater: async () => updater,
    isUpdater: (d) => d === updater,
    openUpdater: async () => ({ link: new UpdaterLink(pipe, { sleep: async () => {} }), close: async () => {} }),
    loadRelease: async () => segments,
    async loadApproved() {
      if (env.approvedFetchFails) throw new Error("Failed to fetch");
      if (env.approvedMissing) throw new ApprovedMissingError("No approved controller list is deployed.");
      return parseApproved(env.approvedText ?? (await approvedText(segments)));
    },
  };
  const bundled = { entry, rpHciBaud: o.rpHciBaud ?? 3_000_000 };
  const esp = new EspController(espEnv, () => bundled, { pollMs: 0, pollTries: 3 });
  const storage = (o.storage as ReturnType<typeof memStorage> | undefined) ?? memStorage();
  const pkg = new PackageController(rp, esp, storage);
  const states: PackageState["kind"][] = [];
  pkg.state.subscribe(() => states.push(pkg.state.getSnapshot().kind));
  /** What the page does when the board re-enumerates after the main firmware. */
  const boardBack = async (ctx: BoardContext) => {
    rp.boardReturned();
    esp.boardReturned();
    await pkg.boardReturned(ctx);
  };
  const romWrites = () => rom.ops.filter((x) => x.op === "begin" || x.op === "data").length;
  return { pkg, rp, esp, fake, rom, pipe, env, events, storage, states, boardBack, romWrites, segments };
}
const snap = (p: PackageController) => p.state.getSnapshot();

describe("PackageController", () => {
  it("regression 2h2c: a mislabelled Pimoroni entry does not block a pico_link_hw board", async () => {
    const t = await setup({ controllerOnBoard: "blank", mislabelledPimoroni: true });
    await t.pkg.start(CUSTOM);
    expect(snap(t.pkg)).toMatchObject({ kind: "switching", plan: "update" });
    expect(t.fake.rebooted).toBe(true);
  });

  it("a mislabelled Pimoroni entry still refuses a Pimoroni board, writing nothing", async () => {
    const t = await setup({ board: "pimoroni_pico_plus2_w_rp2350", mislabelledPimoroni: true });
    await t.pkg.start({ connected: true, espSupported: false, version: "v0.1.0" });
    // The refusal is the update card's own failed state (the package card shows the step as running).
    expect(t.rp.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board" });
    expect(t.fake.ops.some((o) => o.op === "erase" || o.op === "write")).toBe(false);
  });

  it("from BOOTSEL (no session) the installed image picks the board: hw ok, mislabelled Pimoroni entry ignored", async () => {
    const t = await setup({ controllerOnBoard: "blank", mislabelledPimoroni: true });
    await t.pkg.start({ connected: false, espSupported: true });
    expect(snap(t.pkg)).toMatchObject({ kind: "switching", plan: "update" });
  });

  it("custom board: main firmware first, then the controller, in one run", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    await t.pkg.start(CUSTOM);
    // Step 1 done, the controller step has not started and nothing touched the ESP32 yet.
    expect(snap(t.pkg)).toMatchObject({ kind: "switching", plan: "update" });
    expect(t.fake.rebooted).toBe(true);
    expect(t.romWrites()).toBe(0);
    expect(t.events).not.toContain("esp:enter");
    expect(t.storage.rec).toMatchObject({ stage: "controller" });
    expect(expectsPackageDisconnect(snap(t.pkg))).toBe(true);

    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "updated", controller: "updated", release: "v0.2.0" });
    expect(t.events.indexOf("rp:bootsel")).toBeLessThan(t.events.indexOf("esp:enter"));
    expect(t.romWrites()).toBeGreaterThan(0);
    expect(t.pipe.straps).toBe("normal");
    expect(t.pipe.exited).toBe(true);
    expect(t.storage.rec).toBeNull();
    expect(t.states).toEqual(["preparing", "firmware", "switching", "controller", "done"]);
  });

  it("a controller that is already current is skipped: nothing is erased or written", async () => {
    const t = await setup({ controllerOnBoard: "current" });
    await t.pkg.start(CUSTOM);
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "updated", controller: "current" });
    expect(t.romWrites()).toBe(0);
  });

  it("main firmware already this release: skips step 1 and still checks the controller", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    await t.pkg.start({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(t.events).not.toContain("rp:bootsel");
    expect(t.fake.rebooted).toBe(false);
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "current", controller: "updated" });
  });

  it("the controller state records what step 1 did: current when skipped, updated when rewritten", async () => {
    const seen = async (ctx: BoardContext, after?: (t: Awaited<ReturnType<typeof setup>>) => Promise<void>) => {
      const t = await setup({ controllerOnBoard: "blank" });
      const kinds: PackageState[] = [];
      t.pkg.state.subscribe(() => {
        const x = snap(t.pkg);
        if (x.kind === "controller") kinds.push(x);
      });
      await t.pkg.start(ctx);
      if (after) await after(t);
      return kinds;
    };
    expect(await seen({ connected: true, espSupported: true, version: "v0.2.0" })).toEqual([{ kind: "controller", firmware: "current" }]);
    const updated = await seen(CUSTOM, (t) => t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" }));
    expect(updated).toEqual([{ kind: "controller", firmware: "updated" }]);
  });

  it("firmwareIsRelease is the start() test: custom board, known version equal to the manifest's", async () => {
    const t = await setup({});
    await t.pkg.start({ connected: true, espSupported: false, version: "v0.0.1" }); // loads the manifest
    const m = (t.pkg as unknown as { rp: UpdateController }).rp.latest.getSnapshot();
    expect(m).not.toBeNull();
    const v = m!.boards.pico_link_hw!.version;
    expect(firmwareIsRelease({ connected: true, espSupported: true, version: v }, m)).toBe(true);
    expect(firmwareIsRelease({ connected: true, espSupported: true, version: ` ${v} ` }, m)).toBe(true);
    expect(firmwareIsRelease({ connected: false, espSupported: true, version: v }, m)).toBe(true);
    expect(firmwareIsRelease({ connected: true, espSupported: false, version: v }, m)).toBe(false);
    expect(firmwareIsRelease({ connected: true, espSupported: true, version: "v0.0.1" }, m)).toBe(false);
    expect(firmwareIsRelease({ connected: true, espSupported: true }, m)).toBe(false);
    expect(firmwareIsRelease({ connected: true, espSupported: true, version: v }, null)).toBe(false);
  });

  it("main firmware current and controller current: nothing at all is written", async () => {
    const t = await setup({ controllerOnBoard: "current" });
    await t.pkg.start({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "current", controller: "current" });
    expect(t.fake.rebooted).toBe(false);
    expect(t.romWrites()).toBe(0);
  });

  it("l9py.4: the board reports the release's controller version: no restart into the updater, nothing written", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    await t.pkg.start({ connected: true, espSupported: true, version: "v0.2.0", espVersion: "pl-ctrl 1.1.0 b3000000 sco1" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "current", controller: "current" });
    expect(t.events).not.toContain("esp:enter");
    expect(t.romWrites()).toBe(0);
    expect(t.storage.rec).toBeNull();
  });

  it("l9py.4: after the main firmware, a matching reported version skips step 2 too", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    await t.pkg.start(CUSTOM);
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0", espVersion: "pl-ctrl 1.1.0 b3000000 sco1" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "updated", controller: "current" });
    expect(t.events).not.toContain("esp:enter");
    expect(t.romWrites()).toBe(0);
  });

  it("l9py.4: a different or missing reported version still goes through the updater", async () => {
    for (const espVersion of ["pl-ctrl 1.0.0 b3000000 sco0", "", undefined]) {
      const t = await setup({ controllerOnBoard: "blank" });
      await t.pkg.start({ connected: true, espSupported: true, version: "v0.2.0", ...(espVersion === undefined ? {} : { espVersion }) });
      expect(t.events).toContain("esp:enter");
      expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
    }
  });

  it("an unapproved controller: main firmware only, the ESP32 is never entered or written", async () => {
    const t = await setup({ approved: false, controllerOnBoard: "blank" });
    await t.pkg.start(CUSTOM);
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "updated", controller: "not-offered" });
    expect(t.fake.rebooted).toBe(true);
    expect(t.events).not.toContain("esp:enter");
    expect(t.romWrites()).toBe(0);
    expect(t.rom.ops.length).toBe(0);
  });

  it("an approved list that does not name the bundled bytes is also main firmware only", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    t.env.approvedText = `${"0".repeat(64)}  esp32-controller.bin`;
    await t.pkg.start(CUSTOM);
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "not-offered" });
    expect(t.events).not.toContain("esp:enter");
  });

  it("a board without updater support (Pimoroni): main firmware only", async () => {
    const t = await setup({ board: "pimoroni_pico_plus2_w_rp2350" });
    await t.pkg.start({ connected: true, espSupported: false, version: "v0.1.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "updated", controller: "no-updater" });
    expect(t.events).not.toContain("esp:enter");
    expect(t.rom.ops.length).toBe(0);
  });

  it("a custom board whose OLD firmware has no updater gets the controller step once the new firmware is running", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    await t.pkg.start({ connected: true, espSupported: false, version: "v0.0.1" });
    expect(snap(t.pkg)).toMatchObject({ kind: "switching", plan: "no-updater" });
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
  });

  it("custom board on firmware v0.9.0 (VOICE bit, no updater bit) still continues to the controller step", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    await t.pkg.start({ connected: true, espSupported: false, board: "custom", version: "v0.9.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "switching", plan: "no-updater" });
    await t.boardBack({ connected: true, espSupported: true, board: "custom", version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
  });

  it("... but not if the release offers no approved controller", async () => {
    const t = await setup({ approved: false });
    await t.pkg.start({ connected: true, espSupported: false, version: "v0.0.1" });
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "not-offered" });
    expect(t.events).not.toContain("esp:enter");
  });

  it("a baud pair that does not match changes nothing at all", async () => {
    const t = await setup({ rpHciBaud: 921_600 });
    await t.pkg.start(CUSTOM);
    expect(snap(t.pkg)).toMatchObject({ kind: "failed", stage: "prepare", changed: false });
    expect(t.events).toEqual([]);
    expect(t.fake.rebooted).toBe(false);
    expect(t.storage.rec).toBeNull();
  });

  it("a main-firmware download that fails changes nothing", async () => {
    const t = await setup({ corruptRp: true });
    await t.pkg.start(CUSTOM);
    const s = snap(t.pkg);
    expect(s).toMatchObject({ kind: "failed", stage: "firmware", changed: false });
    expect(t.events).not.toContain("rp:bootsel");
    expect(t.storage.rec).toBeNull();
  });

  it("an interrupted main-firmware step stays in step 1 and carries on when it is resumed", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    t.fake.corruptWriteAt = 0x10001000;
    await t.pkg.start(CUSTOM);
    expect(snap(t.pkg)).toMatchObject({ kind: "firmware" });
    expect(t.rp.state.getSnapshot().kind).toBe("failed");
    expect(t.storage.rec).toMatchObject({ stage: "firmware" });
    t.fake.corruptWriteAt = null;
    await t.rp.resume();
    expect(snap(t.pkg)).toMatchObject({ kind: "switching" });
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
  });

  it("cancelling out of the main-firmware step ends the package flow", async () => {
    const t = await setup();
    t.fake.corruptWriteAt = 0x10001000;
    await t.pkg.start(CUSTOM);
    t.rp.reset();
    expect(snap(t.pkg)).toEqual({ kind: "idle" });
    expect(t.storage.rec).toBeNull();
  });

  it("a controller failure is reported as such, the firmware stays updated, and retry finishes it", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    t.rom.deafSyncs = 1000;
    await t.pkg.start(CUSTOM);
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    const f = snap(t.pkg);
    expect(f).toMatchObject({ kind: "failed", stage: "controller", changed: true, retry: true, halfWritten: false });
    expect(t.storage.rec).toMatchObject({ stage: "controller" });
    t.rom.deafSyncs = 0;
    await t.pkg.resume({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
  });

  it("after a reload mid controller step it asks, then resumes straight into the controller step", async () => {
    const t = await setup({ controllerOnBoard: "blank", storage: memStorage({ release: "v0.2.0", stage: "controller" }) });
    expect(snap(t.pkg)).toEqual({ kind: "resume", stage: "controller" });
    await t.pkg.resume({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
    expect(t.fake.rebooted).toBe(false); // the main firmware is not touched again
    expect(t.storage.rec).toBeNull();
  });

  it("after a reload mid firmware step: still old firmware -> starts over; already new -> goes to the controller", async () => {
    const old = await setup({ storage: memStorage({ release: "v0.2.0", stage: "firmware" }), controllerOnBoard: "current" });
    expect(snap(old.pkg)).toEqual({ kind: "resume", stage: "firmware" });
    await old.pkg.resume({ connected: true, espSupported: true, version: "v0.1.0" });
    expect(old.fake.rebooted).toBe(true);
    expect(snap(old.pkg)).toMatchObject({ kind: "switching" });

    const fresh = await setup({ storage: memStorage({ release: "v0.2.0", stage: "firmware" }), controllerOnBoard: "blank" });
    await fresh.pkg.resume({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(fresh.fake.rebooted).toBe(false);
    expect(snap(fresh.pkg)).toMatchObject({ kind: "done", firmware: "current", controller: "updated" });
  });

  it("a reload with the board sitting in update mode resumes through the bootrom path", async () => {
    const t = await setup({ storage: memStorage({ release: "v0.2.0", stage: "firmware" }), controllerOnBoard: "blank" });
    await t.pkg.resume({ connected: false, espSupported: false });
    expect(t.events).not.toContain("rp:bootsel"); // no running board to restart: it was already in update mode
    expect(t.fake.rebooted).toBe(true);
    expect(snap(t.pkg)).toMatchObject({ kind: "switching" });
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
  });

  it("a stale record (different release) never writes the controller", async () => {
    const t = await setup({ controllerOnBoard: "blank", storage: memStorage({ release: "v0.1.9", stage: "controller" }) });
    await t.pkg.resume({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toEqual({ kind: "idle" });
    expect(t.romWrites()).toBe(0);
    expect(t.events).not.toContain("esp:enter");
    expect(t.storage.rec).toBeNull();
  });

  it.each([
    ["running firmware is a different version", { connected: true, espSupported: true, version: "v0.1.0" }],
    ["version unknown", { connected: true, espSupported: true, version: "dev" }],
    ["no connected board", { connected: false, espSupported: false }],
    ["board without updater", { connected: true, espSupported: false, version: "v0.2.0" }],
  ] as Array<[string, BoardContext]>)("a controller-stage record is not resumed when %s", async (_n, ctx) => {
    const t = await setup({ controllerOnBoard: "blank", storage: memStorage({ release: "v0.2.0", stage: "controller" }) });
    await t.pkg.resume(ctx);
    expect(snap(t.pkg)).toEqual({ kind: "idle" });
    expect(t.romWrites()).toBe(0);
    expect(t.events).not.toContain("esp:enter");
    expect(t.storage.rec).toBeNull();
  });

  it("a firmware-stage record of a different release does not skip step 1 or write the controller", async () => {
    const t = await setup({ controllerOnBoard: "blank", storage: memStorage({ release: "v0.1.9", stage: "firmware" }) });
    await t.pkg.resume({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toEqual({ kind: "idle" });
    expect(t.romWrites()).toBe(0);
    expect(t.fake.rebooted).toBe(false);
  });

  it("a failing approved-list fetch is transient: blocked, nothing changed (not 'not offered')", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    t.env.approvedFetchFails = true;
    await t.pkg.start(CUSTOM);
    expect(snap(t.pkg)).toMatchObject({ kind: "failed", stage: "prepare", changed: false, retry: true, message: expect.stringContaining("could not be fetched") });
    expect(t.fake.rebooted).toBe(false);
    expect(t.events).toEqual([]);
    expect(t.storage.rec).toBeNull();
    // a retry once the network is back works
    t.env.approvedFetchFails = false;
    t.pkg.reset();
    await t.pkg.start(CUSTOM);
    expect(snap(t.pkg)).toMatchObject({ kind: "switching", plan: "update" });
  });

  it("preflight: 404 / unapproved list -> not-offered, fetch failure -> blocked", async () => {
    const t = await setup();
    expect((await t.esp.preflight()).kind).toBe("ok");
    t.env.approvedFetchFails = true;
    expect((await t.esp.preflight()).kind).toBe("blocked");
    t.env.approvedFetchFails = false;
    t.env.approvedMissing = true;
    expect((await t.esp.preflight()).kind).toBe("not-offered");
    t.env.approvedMissing = false;
    t.env.approvedText = `${"0".repeat(64)}  esp32-controller.bin`;
    expect((await t.esp.preflight()).kind).toBe("not-offered");
    t.env.approvedText = "# empty";
    expect((await t.esp.preflight()).kind).toBe("not-offered");
  });

  it("discarding a resume prompt clears the record", async () => {
    const t = await setup({ storage: memStorage({ release: "v0.2.0", stage: "controller" }) });
    t.pkg.discardResume();
    expect(snap(t.pkg)).toEqual({ kind: "idle" });
    expect(t.storage.rec).toBeNull();
  });

  it("never writes an unapproved controller even if start is called again after a swap of the list", async () => {
    const t = await setup({ approved: false, controllerOnBoard: "blank" });
    await t.pkg.start(CUSTOM);
    await t.pkg.resume({ connected: true, espSupported: true });
    t.pkg.reset();
    await t.pkg.start({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(t.romWrites()).toBe(0);
  });

  it("E7: a running board with no session is picked and restarted via startFromRunning, same steps after", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    const fromRunning = vi.spyOn(t.rp, "startFromRunning");
    const fromBootsel = vi.spyOn(t.rp, "startFromBootsel");
    const start = vi.spyOn(t.rp, "start");
    await t.pkg.start({ connected: false, espSupported: true, version: "v0.1.0", runningWithoutSession: true });
    expect(fromRunning).toHaveBeenCalledWith(true);
    expect(fromBootsel).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
    expect(snap(t.pkg)).toMatchObject({ kind: "switching", plan: "update" });
    expect(t.fake.rebooted).toBe(true);
    expect(t.storage.rec).toMatchObject({ stage: "controller" });
    expect(t.romWrites()).toBe(0);
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "updated", controller: "updated" });
  });

  it("E7 keeps the approved gate: unapproved controller is never written, main firmware only", async () => {
    const t = await setup({ approved: false, controllerOnBoard: "blank" });
    const fromRunning = vi.spyOn(t.rp, "startFromRunning");
    await t.pkg.start({ connected: false, espSupported: true, version: "v0.1.0", runningWithoutSession: true });
    expect(fromRunning).toHaveBeenCalledWith(true);
    expect(snap(t.pkg)).toMatchObject({ kind: "done", firmware: "updated", controller: "not-offered" });
    expect(t.romWrites()).toBe(0);
    expect(t.events).not.toContain("esp:enter");
  });

  it("existing routing: connected uses start, no session without the flag uses startFromBootsel", async () => {
    const a = await setup({ controllerOnBoard: "blank" });
    const aStart = vi.spyOn(a.rp, "start");
    const aRun = vi.spyOn(a.rp, "startFromRunning");
    await a.pkg.start(CUSTOM);
    expect(aStart).toHaveBeenCalledWith(true);
    expect(aRun).not.toHaveBeenCalled();
    const b = await setup({ controllerOnBoard: "blank" });
    const bBoot = vi.spyOn(b.rp, "startFromBootsel");
    const bRun = vi.spyOn(b.rp, "startFromRunning");
    await b.pkg.start({ connected: false, espSupported: true });
    expect(bBoot).toHaveBeenCalledWith(true);
    expect(bRun).not.toHaveBeenCalled();
  });

  it("delta 3: a recovery finish that reaches updated discards a stale package resume record", async () => {
    const t = await setup({ storage: memStorage({ release: "v0.2.0", stage: "controller" }), controllerOnBoard: "blank" });
    expect(snap(t.pkg)).toEqual({ kind: "resume", stage: "controller" });
    t.env.entered = true; // the board came up in updater mode by itself
    await t.esp.detectUpdaterMode();
    expect(t.esp.state.getSnapshot().kind).toBe("recovery");
    await t.esp.update();
    expect(t.esp.state.getSnapshot().kind).toBe("updated");
    expect(snap(t.pkg)).toEqual({ kind: "idle" });
    expect(t.storage.rec).toBeNull();
  });

  it("delta 3 does not fire for the package flow's own controller step", async () => {
    const t = await setup({ controllerOnBoard: "blank" });
    await t.pkg.start(CUSTOM);
    await t.boardBack({ connected: true, espSupported: true, version: "v0.2.0" });
    expect(snap(t.pkg)).toMatchObject({ kind: "done", controller: "updated" });
  });
});

// Bead pico-link-g40i.15: the finish screen must not claim pairings were kept after a build switch.
describe("PackageController, build switch", () => {
  it.each([
    [30, "pico2_w", true],
    [30, "pimoroni_plus2w", false],
  ] as const)("NUM_GPIOS %i, picked %s: switched=%s reaches the package result", async (gpios, pick, switched) => {
    const t = await setup({ board: "pimoroni_pico_plus2_w_rp2350" });
    t.fake.numGpios = gpios;
    // The shared release has no Pico 2 W image; this one does.
    const fetchFn = await fakeRelease({ pimoroni_plus2w: patternUf2(8192, false, "pimoroni_pico_plus2_w_rp2350"), pico2_w: patternUf2(8192, false, "pico2_w") });
    const rp = new UpdateController(
      { runningDevice: () => rpDev, requestBootsel: async () => {}, chooseRunning: async () => rpDev, findBootrom: async () => rpDev, chooseBootrom: async () => rpDev, openPicoboot: async () => t.fake },
      { bootromPollMs: 1, bootromPollTries: 3, fetchFn },
    );
    await rp.refreshLatest();
    const pkg = new PackageController(rp, t.esp, memStorage());
    await pkg.start({ connected: true, espSupported: false, version: "v0.1.0" });
    await rp.chooseChip(pick);
    const s = snap(pkg);
    expect(s).toMatchObject({ kind: "done", controller: "no-updater" });
    expect("switched" in s).toBe(switched);
  });
});
