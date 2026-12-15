// "Check controller" flow owner (bead pico-link-zj1c.17, design sec 4 and 8).
// Pure of WebUSB: every hardware touch goes through `EspEnv`, so tests drive it
// with `FakeUpdaterPipe` over `FakeEspRom`. Nothing here writes the ESP32.
import { type ApprovedList, ApprovedMissingError, assertApproved } from "../update/esp/approved";
import { EspRomClient } from "../update/esp/client";
import { type EspProgress, flashController } from "../update/esp/flashController";
import { type ControllerReport, compareController, identifyController } from "../update/esp/identify";
import { EspImageError } from "../update/esp/image";
import { type Esp32Entry, type EspSegment, checkBaudPair } from "../update/esp/manifest";
import { EspRomError } from "../update/esp/protocol";
import { UI_PHASE, UpdaterError, type UpdaterLink } from "../update/esp/updaterLink";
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
  /** Downloads and checks the bundled segments (sha256 against the manifest). */
  loadRelease(entry: Esp32Entry): Promise<EspSegment[]>;
  /** The deployed approved-controller list (esp32-approved.sha256). Rejects if there is none. */
  loadApproved(): Promise<ApprovedList>;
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
  /**
   * An updater-mode board is on the bus and nobody asked for it from this page: a write was interrupted
   * (the board comes back into updater mode by itself until it is finished) or the page was reloaded
   * mid-update. `Finish update` resumes there without ENTER.
   */
  | { kind: "recovery" }
  | { kind: "identifying" }
  /** `rebooting`: the board was told to leave updater mode and has not come back yet. */
  | { kind: "result"; report: ControllerReport; rebooting: boolean }
  
  | { kind: "failed"; message: string; rebooting: boolean; retry?: boolean }
  /** Write flow (bead pico-link-zj1c.18). `progress` is null until the board is open. */
  | { kind: "updating"; progress: EspProgress | null }
  | { kind: "updated"; written: string[]; skipped: string[]; rebooting: boolean };

/** True while the board dropping off the bus is part of the flow: the "unplugged" overlay must stay out of the way. */
export function expectsEspDisconnect(s: EspCheckState): boolean {
  if (s.kind === "entering" || s.kind === "needAllow" || s.kind === "identifying" || s.kind === "updating") return true;
  if (s.kind === "result") return s.rebooting;
  if (s.kind === "updated") return s.rebooting;
  if (s.kind === "failed") return s.rebooting;
  return false;
}

export interface EspCheckOptions {
  /** Polls for the updater after ENTER. Tests use tiny values. */
  pollMs?: number;
  pollTries?: number;
  /**
   * Loads the release manifest `bundled()` reads from, when it is not loaded yet (a board in updater mode has
   * no session to have triggered it). Rejects when it cannot be fetched; never leaves a silent "no controller update".
   */
  ensureBundled?: () => Promise<void>;
}

const MANIFEST_UNAVAILABLE = "The release information could not be fetched. Check your connection and try again.";

/** What the write flow needs, loaded and checked BEFORE the board is restarted. */
interface UpdatePlan {
  entry: Esp32Entry;
  segments: EspSegment[];
  approved: ApprovedList;
  rpHciBaud: number | undefined;
}

function screenPhase(p: EspProgress["phase"]): number {
  if (p === "verifying") return UI_PHASE.verifying;
  if (p === "erasing" || p === "writing") return UI_PHASE.writing;
  return UI_PHASE.checking;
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
  /** Set while an update waits for the browser's permission click. */
  private plan: UpdatePlan | null = null;

  constructor(env: EspEnv, bundled: () => BundledController, opts: EspCheckOptions = {}) {
    this.env = env;
    this.bundled = bundled;
    this.opts = opts;
  }

  reset(): void {
    this.plan = null;
    this.state.set({ kind: "idle" });
  }

  /** The board is running normal firmware again. */
  boardReturned(): void {
    const s = this.state.getSnapshot();
    if (s.kind === "result" && s.rebooting) this.state.set({ ...s, rebooting: false });
    else if (s.kind === "failed" && s.rebooting) this.state.set({ ...s, rebooting: false });
    else if (s.kind === "updated" && s.rebooting) this.state.set({ ...s, rebooting: false });
    else if (s.kind === "entering" || s.kind === "needAllow" || s.kind === "identifying") {
      this.plan = null;
      this.state.set({ kind: "failed", message: "The board restarted before the check finished.", rebooting: false });
    } else if (s.kind === "updating") {
      this.plan = null;
      // retry: normal firmware is back (the board restarted before the first erase, or the escape button
      // was used), so Update controller can send ENTER again.
      this.state.set({ kind: "failed", message: "The board restarted during the update. The update can be repeated.", rebooting: false, retry: true });
    } else if (s.kind === "recovery") {
      this.state.set({ kind: "idle" });
    }
  }

  /**
   * Looks for a board that is already in updater mode (permission granted earlier) and offers to finish.
   * Call on load and on every USB connect/disconnect. Only moves idle <-> recovery.
   */
  async detectUpdaterMode(): Promise<void> {
    const s = this.state.getSnapshot();
    if (s.kind !== "idle" && s.kind !== "recovery") return;
    let found: USBDevice | null = null;
    try {
      found = await this.env.findUpdater();
    } catch {
      found = null;
    }
    const now = this.state.getSnapshot();
    if (found && now.kind === "idle") {
      this.state.set({ kind: "recovery" });
      void this.ensureLoaded(); // warm the manifest so Finish update has it; a failure is reported when it is used
    }
    else if (!found && now.kind === "recovery") this.state.set({ kind: "idle" });
  }

  /** Connected board: reboot it into updater mode, identify the controller, and come back. */
  async start(): Promise<void> {
    const dev = this.env.runningDevice();
    if (!dev) return this.state.set({ kind: "failed", message: "No board is connected.", rebooting: false });
    this.state.set({ kind: "entering" });
    const found = await this.enterAndFind(dev);
    if (found === "failed") return;
    if (found) return this.run(found);
    this.state.set({ kind: "needAllow" });
  }

  /** ENTER, then poll for the updater. "failed" = state already set; null = it needs a click. */
  private async enterAndFind(dev: USBDevice): Promise<USBDevice | "failed" | null> {
    try {
      await this.env.enterUpdater(dev);
    } catch (e) {
      this.plan = null;
      this.state.set({ kind: "failed", message: `The board did not enter the updater: ${describe(e)}`, rebooting: false });
      return "failed";
    }
    const tries = this.opts.pollTries ?? 40;
    const ms = this.opts.pollMs ?? 250;
    for (let i = 0; i < tries; i++) {
      const found = await this.env.findUpdater();
      if (found) return found;
      await new Promise((r) => setTimeout(r, ms));
    }
    return null;
  }

  /** Makes sure the release manifest is loaded; returns an honest message when it cannot be. */
  private async ensureLoaded(): Promise<string | null> {
    if (!this.opts.ensureBundled) return null;
    try {
      await this.opts.ensureBundled();
      return null;
    } catch {
      return MANIFEST_UNAVAILABLE;
    }
  }

  /** The `esp32.version` of the release this page offers, once the manifest is loaded. */
  bundledVersion(): string | undefined {
    return this.bundled().entry?.version;
  }

  /** True when this report offers an update: a bundled, baud-matching controller that differs from what is installed. */
  canUpdate(report: ControllerReport, bundled: BundledController = this.bundled()): boolean {
    return bundled.entry !== undefined && report.bundledProblem === undefined && report.verdict !== "current";
  }

  /**
   * Everything `update()` checks before it touches the board, without touching it (bead pico-link-zj1c.20):
   * the whole-package flow asks this BEFORE it restarts the board for the main firmware.
   * `not-offered` = this release does not carry an approved controller (no entry, no approved list, or an
   * image that has not passed a hardware check): the honest outcome is "main firmware only".
   * `blocked` = the release is inconsistent or could not be fetched: nothing should be changed.
   */
  async preflight(): Promise<{ kind: "ok" } | { kind: "not-offered"; why: string } | { kind: "blocked"; why: string }> {
    const unavailable = await this.ensureLoaded();
    if (unavailable) return { kind: "blocked", why: unavailable };
    const { entry, rpHciBaud } = this.bundled();
    if (!entry) return { kind: "not-offered", why: "This release has no controller update." };
    try {
      checkBaudPair(rpHciBaud, entry);
    } catch (e) {
      return { kind: "blocked", why: describe(e) };
    }
    let approved: ApprovedList;
    try {
      approved = await this.env.loadApproved();
    } catch (e) {
      // Only "not published" (404) means the release offers no controller; a network or 5xx failure is transient.
      if (e instanceof ApprovedMissingError) return { kind: "not-offered", why: describe(e) };
      return { kind: "blocked", why: `The approved controller list could not be fetched (${describe(e)}). Check your connection and try again.` };
    }
    if (approved.size === 0) return { kind: "not-offered", why: "No approved controller list is available." };
    let segments: EspSegment[];
    try {
      segments = await this.env.loadRelease(entry);
    } catch (e) {
      return { kind: "blocked", why: `The controller files could not be downloaded: ${describe(e)}` };
    }
    try {
      await assertApproved(segments, approved);
    } catch (e) {
      return { kind: "not-offered", why: describe(e) };
    }
    return { kind: "ok" };
  }

  /**
   * Writes the bundled controller. Everything that can fail without the board
   * (download, sha256, the approved list, the baud pair) is done first, while the
   * board is still running normally. If the board is already in updater mode (an
   * earlier update was interrupted) it resumes there.
   */
  async update(): Promise<void> {
    const unavailable = await this.ensureLoaded();
    if (unavailable) return this.state.set({ kind: "failed", message: unavailable, rebooting: false, retry: true });
    const { entry, rpHciBaud } = this.bundled();
    if (!entry) return this.state.set({ kind: "failed", message: "This release has no controller update.", rebooting: false });
    this.state.set({ kind: "entering" });
    let plan: UpdatePlan;
    try {
      checkBaudPair(rpHciBaud, entry);
      const [segments, approved] = await Promise.all([this.env.loadRelease(entry), this.env.loadApproved()]);
      await assertApproved(segments, approved);
      plan = { entry, segments, approved, rpHciBaud };
    } catch (e) {
      return this.state.set({ kind: "failed", message: `The controller update cannot be installed: ${describe(e)}`, rebooting: false });
    }
    this.plan = plan;
    const waiting = await this.env.findUpdater();
    if (waiting) return this.runUpdate(waiting, plan);
    const dev = this.env.runningDevice();
    if (!dev) {
      this.plan = null;
      return this.state.set({ kind: "failed", message: "No board is connected.", rebooting: false });
    }
    const found = await this.enterAndFind(dev);
    if (found === "failed") return;
    if (found) return this.runUpdate(found, plan);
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
    if (this.plan) await this.runUpdate(dev, this.plan);
    else await this.run(dev);
  }

  private async runUpdate(device: USBDevice, plan: UpdatePlan): Promise<void> {
    this.plan = null;
    this.state.set({ kind: "updating", progress: null });
    let session: EspUpdaterSession | null = null;
    let result: { written: string[]; skipped: string[] } | null = null;
    let failure: string | null = null;
    let strapsDownload = false;
    // True once the ROM confirmed a FLASH_BEGIN (reported as the first "writing" progress): from then on the chip may hold a partial image.
    let touched = false;
    let lastPct = -1;
    // SET_UI calls run strictly one after another and are awaited before the final done/failed: a tick that
    // lands after "done" would leave the board's screen and phase on WRITING.
    let uiChain: Promise<unknown> = Promise.resolve();
    try {
      session = await this.env.openUpdater(device);
      const { link } = session;
      const status = await link.status();
      if (!status.hasEsp32) throw new UpdaterError("This board has no ESP32 controller to update.", 23);
      strapsDownload = true;
      await link.straps("download");
      await link.setUi(UI_PHASE.checking, 0);
      const onProgress = (p: EspProgress): void => {
        if (p.phase === "writing") touched = true;
        this.state.set({ kind: "updating", progress: p });
        const pct = p.total > 0 ? Math.floor((p.done / p.total) * 100) : 0;
        // One SET_UI per percent (and per phase change) keeps the transfers well below the block rate.
        const key = pct * 8 + screenPhase(p.phase);
        if (key !== lastPct) {
          lastPct = key;
          const phase = screenPhase(p.phase);
          uiChain = uiChain.then(() => link.setUi(phase, pct));
        }
      };
      const r = await flashController(new EspRomClient(link), plan.entry, plan.segments, { approved: plan.approved, rpHciBaud: plan.rpHciBaud, onProgress });
      result = { written: r.written, skipped: r.skipped };
      await uiChain;
      await link.setUi(UI_PHASE.done, 100);
    } catch (e) {
      failure = `The controller update failed: ${describe(e)}`;
      if (session) {
        await uiChain;
        // Best effort. If this does not reach the board (the pipe is gone) the board finds out by itself: it
        // abandons WRITING when USB drops or after three minutes of silence.
        await session.link.setUi(UI_PHASE.failed, Math.max(lastPct, 0) >> 3);
      }
    }
    if (!session) {
      return this.state.set({ kind: "failed", message: `${failure ?? "The controller update failed."} The board stays in updater mode and returns to normal by itself after about two minutes.`, rebooting: true });
    }
    // A failure after the erase leaves the board in updater mode so the same page (or a reload) can finish the job.
    if (failure && touched) {
      try {
        if (strapsDownload) await session.link.straps("normal");
      } catch {
        // the link may be gone; the board's own timeout handles the rest
      }
      await session.close().catch(() => {});
      return this.state.set({ kind: "failed", message: `${failure} The controller may be half-written, so Bluetooth is down until an update completes. Keep the board connected and use Update controller to try again. If the board is unplugged or restarts, it starts in updater mode by itself (holding B while it powers up skips that, without Bluetooth) and this page offers to finish the update.`, rebooting: false, retry: true });
    }
    let stuck = false;
    try {
      if (strapsDownload) await session.link.straps("normal");
    } catch (e) {
      failure ??= `The controller update failed: ${describe(e)}`;
    }
    try {
      // VERIFIED only on a fully successful write: the board then clears its in-progress record.
      await session.link.exit(result !== null && failure === null);
    } catch {
      stuck = true;
    }
    await session.close().catch(() => {});
    if (result && !failure) this.state.set({ kind: "updated", written: result.written, skipped: result.skipped, rebooting: !stuck });
    else this.state.set({ kind: "failed", message: `${failure ?? "The controller update failed."}${stuck ? " The board stays in updater mode and returns to normal by itself after about two minutes." : " No firmware was written to the controller."}`, rebooting: true });
  }

  private async run(device: USBDevice): Promise<void> {
    this.state.set({ kind: "identifying" });
    const unavailable = await this.ensureLoaded();
    let session: EspUpdaterSession | null = null;
    let report: ControllerReport | null = null;
    let failure: string | null = null;
    let strapsDownload = false;
    try {
      if (unavailable) throw new Error(unavailable);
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
