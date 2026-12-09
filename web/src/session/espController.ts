// "Check controller" flow owner (bead pico-link-zj1c.17, design sec 4 and 8).
// Pure of WebUSB: every hardware touch goes through `EspEnv`, so tests drive it
// with `FakeUpdaterPipe` over `FakeEspRom`. Nothing here writes the ESP32.
import { EspRomClient } from "../update/esp/client";
import { type ControllerReport, compareController, identifyController } from "../update/esp/identify";
import { EspImageError } from "../update/esp/image";
import type { Esp32Entry } from "../update/esp/manifest";
import { EspRomError } from "../update/esp/protocol";
import { UpdaterError, type UpdaterLink } from "../update/esp/updaterLink";
import { createStore } from "./store";
import type { Store } from "./store";

export interface EspUpdaterSession {
  link: UpdaterLink;
  close(): Promise<void>;
}

export interface EspEnv {
  /** The running Pico Link (for the iface-6 ENTER request), if any. */
  runningDevice(): USBDevice | null;
  /** Asks the running firmware to reboot into updater mode. Rejects if it refuses. */
  enterUpdater(device: USBDevice): Promise<void>;
  /** An already-permitted device that is in updater mode. */
  findUpdater(): Promise<USBDevice | null>;
  /** Chooser; must be called straight from a click. */
  chooseUpdater(): Promise<USBDevice>;
  isUpdater(device: USBDevice): boolean;
  openUpdater(device: USBDevice): Promise<EspUpdaterSession>;
}

/** What the release offers for the board: the ESP32 entry and the board firmware's HCI baud. */
export interface BundledController {
  entry?: Esp32Entry;
  rpHciBaud?: number;
}

export type EspCheckState =
  | { kind: "idle" }
  /** ENTER was sent; waiting for the board to come back as the updater. */
  | { kind: "entering" }
  /** The board is in updater mode but the browser needs a click to grant access. */
  | { kind: "needAllow"; error?: string }
  | { kind: "identifying" }
  /** `rebooting`: the board was told to leave updater mode and has not come back yet. */
  | { kind: "result"; report: ControllerReport; rebooting: boolean }
  
  | { kind: "failed"; message: string; rebooting: boolean };

/** True while the board dropping off the bus is part of the flow: the "unplugged" overlay must stay out of the way. */
export function expectsEspDisconnect(s: EspCheckState): boolean {
  if (s.kind === "entering" || s.kind === "needAllow" || s.kind === "identifying") return true;
  if (s.kind === "result") return s.rebooting;
  if (s.kind === "failed") return s.rebooting;
  return false;
}

export interface EspCheckOptions {
  /** Polls for the updater after ENTER. Tests use tiny values. */
  pollMs?: number;
  pollTries?: number;
}

function describe(e: unknown): string {
  if (e instanceof UpdaterError || e instanceof EspRomError || e instanceof EspImageError) return e.message;
  return String(e);
}

export class EspController {
  readonly state: Store<EspCheckState> = createStore<EspCheckState>({ kind: "idle" });
  private readonly env: EspEnv;
  private readonly bundled: () => BundledController;
  private readonly opts: EspCheckOptions;

  constructor(env: EspEnv, bundled: () => BundledController, opts: EspCheckOptions = {}) {
    this.env = env;
    this.bundled = bundled;
    this.opts = opts;
  }

  reset(): void {
    this.state.set({ kind: "idle" });
  }

  /** The board is running normal firmware again. */
  boardReturned(): void {
    const s = this.state.getSnapshot();
    if (s.kind === "result" && s.rebooting) this.state.set({ ...s, rebooting: false });
    else if (s.kind === "failed" && s.rebooting) this.state.set({ ...s, rebooting: false });
    else if (s.kind === "entering" || s.kind === "needAllow" || s.kind === "identifying") {
      this.state.set({ kind: "failed", message: "The board restarted before the check finished.", rebooting: false });
    }
  }

  /** Connected board: reboot it into updater mode, identify the controller, and come back. */
  async start(): Promise<void> {
    const dev = this.env.runningDevice();
    if (!dev) return this.state.set({ kind: "failed", message: "No board is connected.", rebooting: false });
    this.state.set({ kind: "entering" });
    try {
      await this.env.enterUpdater(dev);
    } catch (e) {
      return this.state.set({ kind: "failed", message: `The board did not enter the updater: ${describe(e)}`, rebooting: false });
    }
    const tries = this.opts.pollTries ?? 40;
    const ms = this.opts.pollMs ?? 250;
    for (let i = 0; i < tries; i++) {
      const found = await this.env.findUpdater();
      if (found) return this.run(found);
      await new Promise((r) => setTimeout(r, ms));
    }
    this.state.set({ kind: "needAllow" });
  }

  /** Click handler for "Continue" (the chooser needs a user gesture). */
  async continueInUpdater(): Promise<void> {
    let dev = await this.env.findUpdater();
    if (!dev) {
      try {
        dev = await this.env.chooseUpdater();
      } catch {
        return; // chooser cancelled: stay where we are
      }
    }
    if (!this.env.isUpdater(dev)) return this.state.set({ kind: "needAllow", error: "That is the running board, not the updater. Choose the entry named Pico Link ESP Updater." });
    await this.run(dev);
  }

  private async run(device: USBDevice): Promise<void> {
    this.state.set({ kind: "identifying" });
    let session: EspUpdaterSession | null = null;
    let report: ControllerReport | null = null;
    let failure: string | null = null;
    let strapsDownload = false;
    try {
      session = await this.env.openUpdater(device);
      const { link } = session;
      const status = await link.status();
      if (!status.hasEsp32) throw new UpdaterError("This board has no ESP32 controller to check.", 23);
      const { entry, rpHciBaud } = this.bundled();
      strapsDownload = true;
      await link.straps("download");
      const identity = await identifyController(new EspRomClient(link), entry);
      report = compareController(identity, entry, rpHciBaud);
    } catch (e) {
      failure = `Could not check the controller: ${describe(e)}`;
    }
    // Whatever happened, leave the ESP32 in normal boot straps, then leave updater mode.
    let stuck = false;
    if (session) {
      try {
        if (strapsDownload) await session.link.straps("normal");
      } catch (e) {
        failure ??= `Could not check the controller: ${describe(e)}`;
      }
      try {
        await session.link.exit();
      } catch {
        stuck = true;
      }
      await session.close().catch(() => {});
    } else {
      stuck = true;
    }
    if (report && !failure) this.state.set({ kind: "result", report, rebooting: !stuck });
    else this.state.set({ kind: "failed", message: `${failure ?? "Could not check the controller."}${stuck ? " The board stays in updater mode and returns to normal by itself after about two minutes." : ""}`, rebooting: true });
  }
}
