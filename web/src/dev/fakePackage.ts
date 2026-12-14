// DEMO: `?fake=1&pkg=<scenario>&pkgRun=1` shows the update wizard against a fake board, fake
// release and fake ESP32 (bead pico-link-zj1c.20). No hardware. Real controllers, fake environments.
import { EspController, type EspEnv } from "../session/espController";
import { PackageController, type BoardContext, type PackageRecord, type PackageStorage } from "../session/packageController";
import { UpdateController, type UpdateEnv } from "../session/updateController";
import { FakePicoboot } from "../update/fakePicoboot";
import { ApprovedMissingError, parseApproved } from "../update/esp/approved";
import { FakeEspRom } from "../update/esp/fakeEspRom";
import { FakeUpdaterPipe } from "../update/esp/fakeUpdaterPipe";
import { checkRelease, parseEsp32Entry } from "../update/esp/manifest";
import { approvedText, makeRelease } from "../update/esp/testImages";
import { UpdaterLink } from "../update/esp/updaterLink";
import { fakeRelease } from "../update/testRelease";
import { patternUf2 } from "../update/testUf2";

export const PKG_SCENARIOS = ["idle", "firmware", "switching", "controller", "done", "current", "unapproved", "pimoroni", "failed", "resume", "halfwritten", "repair", "writing", "chipwriting", "chipreboot", "chipstuck", "mainonly", "chipa", "chipb"] as const;
export type PkgScenario = (typeof PKG_SCENARIOS)[number];

export function parsePkgScenario(v: string | null): PkgScenario | null {
  return (PKG_SCENARIOS as readonly string[]).includes(v ?? "") ? (v as PkgScenario) : null;
}

export interface FakePackage {
  pkg: PackageController;
  rp: UpdateController;
  esp: EspController;
  ctx: BoardContext;
  /** The device reports its Bluetooth controller as not responding (`repair`). */
  controllerDown: boolean;
  /** The fake RP2350 boot ROM (flash contents and ops, to prove what was written). */
  picoboot: FakePicoboot;
  /** How often each browser chooser was asked for (the E7 mapping test checks which one the wizard used). */
  chooserCalls: { running: number; bootrom: number; updater: number };
  /** Runs the scenario's flow to the state it is meant to show. */
  run(): Promise<void>;
}

const never = <T>(): Promise<T> => new Promise<T>(() => {});

export async function buildFakePackage(scenario: PkgScenario): Promise<FakePackage> {
  // chipa: a Pico 2 W (RP2350A) running the Pimoroni build. chipb: an RP2350B running the Pico 2 W build.
  const pimoroni = scenario === "pimoroni" || scenario === "chipa";
  const fake = new FakePicoboot();
  fake.installBoardName(scenario === "chipb" ? "pico2_w" : pimoroni ? "pimoroni_pico_plus2_w_rp2350" : "pico_link_hw");
  if (scenario === "chipa") fake.numGpios = 30;
  const fetchFn = await fakeRelease({ pico_link_hw: patternUf2(8192, false, "pico_link_hw"), pimoroni_plus2w: patternUf2(8192, false, "pimoroni_pico_plus2_w_rp2350"), pico2_w: patternUf2(8192, false, "pico2_w") });
  const dev = {} as USBDevice;
  const chooserCalls = { running: 0, bootrom: 0, updater: 0 };
  const hold = scenario === "firmware";
  const rpEnv: UpdateEnv = {
    runningDevice: () => dev,
    requestBootsel: () => (hold ? never<void>() : Promise.resolve()),
    chooseRunning: async () => (chooserCalls.running++, dev),
    findBootrom: async () => dev,
    chooseBootrom: async () => (chooserCalls.bootrom++, dev),
    openPicoboot: async () => fake,
  };
  const rp = new UpdateController(rpEnv, { bootromPollMs: 1, bootromPollTries: 3, fetchFn });
  await rp.refreshLatest();

  const { files, json } = await makeRelease();
  const entry = parseEsp32Entry(json)!;
  const segments = await checkRelease(entry, files);
  const rom = new FakeEspRom();
  if (scenario === "current") for (const s of segments) rom.flash.set(s.data, s.offset);
  if (scenario === "failed") rom.deafSyncs = 1000;
  const pipe = new FakeUpdaterPipe(rom);
  let entered = false;
  const espEnv: EspEnv = {
    runningDevice: () => dev,
    enterUpdater: async () => void (entered = true),
    findUpdater: async () => (entered ? dev : null),
    chooseUpdater: async () => (chooserCalls.updater++, dev),
    isUpdater: () => true,
    openUpdater: () => (scenario === "controller" ? never() : Promise.resolve({ link: new UpdaterLink(pipe, { pollMs: 1 }), close: async () => {} })),
    loadRelease: async () => segments,
    async loadApproved() {
      if (scenario === "unapproved") throw new ApprovedMissingError("No approved controller list is deployed.");
      return parseApproved(await approvedText(segments));
    },
  };
  const esp = new EspController(espEnv, () => ({ entry, rpHciBaud: 3_000_000 }), { pollMs: 5 });
  let rec: PackageRecord | null = scenario === "resume" ? { release: "v0.2.0", stage: "controller" } : null;
  const storage: PackageStorage = { load: () => rec, save: (r) => void (rec = r), clear: () => void (rec = null) };
  const pkg = new PackageController(rp, esp, storage);
  const rpOnly = pimoroni || scenario === "chipb";
  const old: BoardContext = { connected: true, espSupported: !rpOnly, board: scenario === "chipb" ? "pico2w" : pimoroni ? "other" : "custom", version: "v0.1.0" };
  const fresh: BoardContext = { connected: true, espSupported: !pimoroni, board: pimoroni ? "other" : "custom", version: "v0.2.0" };
  // Gap scenarios (W3, review carry-over 4): the board is off the bus while the step runs, so no session.
  const away: BoardContext = { connected: false, espSupported: scenario !== "mainonly", board: scenario === "mainonly" ? "other" : "custom" };
  const gap = scenario === "writing" || scenario === "chipwriting" || scenario === "chipreboot" || scenario === "chipstuck" || scenario === "mainonly";
  return {
    pkg,
    picoboot: fake,
    chooserCalls,
    rp,
    esp,
    ctx: gap ? away : scenario === "done" || scenario === "current" || scenario === "failed" || scenario === "switching" || scenario === "controller" || scenario === "resume" || scenario === "halfwritten" || scenario === "repair" ? fresh : old,
    controllerDown: scenario === "repair",
    async run() {
      if (scenario === "idle" || scenario === "resume" || scenario === "repair") return;
      if (scenario === "halfwritten") {
        // The shape a failed chip write after an erase leaves behind (a real one needs a pulled cable mid-write).
        pkg.state.set({ kind: "failed", stage: "controller", message: "The Bluetooth chip stopped answering during the write.", changed: true, retry: true, halfWritten: true });
        return;
      }
      // The gaps the wizard fills (UX doc G2, G5-G8): states set directly, the shape a real run passes through.
      if (scenario === "writing") {
        pkg.state.set({ kind: "firmware", plan: "update" });
        rp.state.set({ kind: "updating", progress: { phase: "writing", done: 40, total: 100 }, board: "pico_link_hw" });
        return;
      }
      if (scenario === "chipwriting") {
        esp.state.set({ kind: "updating", progress: { phase: "writing", done: 62, total: 100 } });
        pkg.state.set({ kind: "controller", firmware: "updated" });
        return;
      }
      if (scenario === "chipreboot" || scenario === "chipstuck") {
        // chipreboot: G6 (the board was told to leave updater mode). chipstuck: G7 (it did not come back).
        esp.state.set({ kind: "updated", written: ["app.bin"], skipped: [], rebooting: scenario === "chipreboot" });
        pkg.state.set({ kind: "controller", firmware: "updated" });
        return;
      }
      if (scenario === "mainonly") {
        pkg.state.set({ kind: "done", firmware: "updated", controller: "no-updater", release: "v0.2.0" });
        return;
      }
      void pkg.start(old).then(async () => {
        // The chip warnings are the state to show; the board has not come back.
        if (scenario === "firmware" || scenario === "chipa" || scenario === "chipb") return;
        // The board re-enumerates running the new firmware.
        rp.boardReturned();
        esp.boardReturned();
        if (scenario !== "switching") await pkg.boardReturned(fresh);
      });
    },
  };
}
