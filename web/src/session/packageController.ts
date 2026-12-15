// Whole-package update flow (bead pico-link-zj1c.20, design sec 8 ESP-8): ONE
// whole-package path = RP2350 firmware first (UpdateController), then the
// ESP32 controller (EspController), in that order because the updater mode and
// the ROM proxy live in the RP firmware. Pure of WebUSB: it only drives the two
// controllers and a small progress record.
//
// Safety rules kept here (never weakened):
//  - The ESP32 is only ever written by EspController.update(), which re-checks
//    the approved-hash gate and the baud pair itself. This class never writes it.
//  - Before the board is touched at all, `EspController.preflight()` has run the
//    same checks, so an inconsistent release changes nothing.
//  - An unapproved or missing controller image means "main firmware only", and
//    the card says so; it is never a reason to write something unapproved.
import { createStore } from "./store";
import type { Store } from "./store";
import type { EspController } from "./espController";
import type { UpdateController } from "./updateController";
import type { FirmwareManifest } from "../update/sources";
import type { BoardKind } from "../proto/info";

/** What the page knows about the connected board right now. */
export interface BoardContext {
  /** A normal-firmware session is ready (false = no session, e.g. a board in update mode or a fresh page). */
  connected: boolean;
  /** GET_INFO says the board has the ESP32 updater (custom board). */
  espSupported: boolean;
  /** What GET_INFO implies about the board; absent = unknown. Only "other" and "pico2w" may be told they have no Bluetooth chip. */
  board?: BoardKind;
  /** GET_INFO version string of the running firmware. */
  version?: string;
  /** The controller version the board reports in GET_INFO (valid reading only); undefined = not known. */
  espVersion?: string;
  /**
   * Entry E7: a board running normal firmware is plugged in but this page has no session for it
   * (`connected` is false). The board is picked and restarted into update mode via `rp.startFromRunning`
   * instead of being expected to already be in update mode.
   */
  runningWithoutSession?: boolean;
}

/**
 * What will happen to the ESP32 controller.
 * `update` = written unless already current; `not-offered` = this release has no approved controller;
 * `no-updater` = the running firmware reports no updater (re-checked after the main firmware is replaced).
 */
export type ControllerPlan = "update" | "not-offered" | "no-updater";
export type ControllerOutcome = "updated" | "current" | "not-offered" | "no-updater";
export type PackageStage = "prepare" | "firmware" | "controller";

export type PackageState =
  | { kind: "idle" }
  | { kind: "preparing" }
  /** Step 1. Detail (progress, Continue, confirm board, resume) is the UpdateController's own state. */
  | { kind: "firmware"; plan: ControllerPlan }
  /** Main firmware is on; waiting for the board to come back before step 2. */
  | { kind: "switching"; plan: ControllerPlan }
  /** Step 2. Detail is the EspController's own state. */
  /** `firmware`: what step 1 did, so the wizard can say "already this release, not rewritten". */
  | { kind: "controller"; firmware: "updated" | "current" }
  /** A reload found an unfinished package update; needs a click. */
  | { kind: "resume"; stage: "firmware" | "controller" }
  | { kind: "done"; firmware: "updated" | "current"; controller: ControllerOutcome; release: string; /** As `UpdateState`'s `done`. */ switched?: true }
  | { kind: "failed"; stage: PackageStage; message: string; /** The main firmware was already replaced. */ changed: boolean; retry: boolean; /** The controller may be half-written (an erase was issued). */ halfWritten?: boolean };

/** True while the board dropping off the bus is part of the flow. */
export function expectsPackageDisconnect(s: PackageState): boolean {
  return s.kind === "preparing" || s.kind === "firmware" || s.kind === "switching" || s.kind === "controller";
}

/** Survives a reload; localStorage in the page, a map in tests. */
export interface PackageStorage {
  load(): PackageRecord | null;
  save(r: PackageRecord): void;
  clear(): void;
}
export interface PackageRecord {
  release: string;
  /** The step that was in progress. */
  stage: "firmware" | "controller";
}

const KEY = "pico-link.package-update.v1";

export function localPackageStorage(): PackageStorage {
  return {
    load() {
      try {
        const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "null");
        if (typeof v !== "object" || v === null) return null;
        const { release, stage } = v as Record<string, unknown>;
        if (typeof release !== "string" || (stage !== "firmware" && stage !== "controller")) return null;
        return { release, stage };
      } catch {
        return null;
      }
    },
    save(r) {
      try {
        localStorage.setItem(KEY, JSON.stringify(r));
      } catch {
        // private mode: the flow still works, it just cannot be resumed after a reload
      }
    },
    clear() {
      try {
        localStorage.removeItem(KEY);
      } catch {
        // ignore
      }
    },
  };
}

/** A version string that names a release (not "", not the "dev" build default). */
/** True when the running main firmware is already this manifest's custom-board release (so step 1 is skipped). */
export function firmwareIsRelease(ctx: BoardContext, manifest: FirmwareManifest | null): boolean {
  const hw = manifest?.boards.pico_link_hw;
  return ctx.espSupported && hw !== undefined && knownVersion(ctx.version) && ctx.version.trim() === hw.version;
}

function knownVersion(v: string | undefined): v is string {
  return v !== undefined && v.trim() !== "" && v.trim() !== "dev";
}

export class PackageController {
  readonly state: Store<PackageState> = createStore<PackageState>({ kind: "idle" });
  private readonly rp: UpdateController;
  private readonly esp: EspController;
  private readonly storage: PackageStorage;
  private advancing = false;
  /** The current esp run began from a board already in updater mode (recovery), not from this flow. */
  private espFromRecovery = false;
  private running = false;
  /** What step 1 did, for the summary. */
  private firmware: "updated" | "current" = "updated";
  private switched = false;

  constructor(rp: UpdateController, esp: EspController, storage: PackageStorage) {
    this.rp = rp;
    this.esp = esp;
    this.storage = storage;
    const rec = storage.load();
    if (rec) this.state.set({ kind: "resume", stage: rec.stage });
    rp.state.subscribe(() => this.onRp());
    esp.state.subscribe(() => this.onEsp());
  }

  private release(): string {
    return this.rp.latest.getSnapshot()?.release ?? "";
  }

  private fail(stage: PackageStage, message: string, changed: boolean, retry: boolean, halfWritten = false): void {
    this.running = false;
    this.state.set({ kind: "failed", stage, message, changed, retry, halfWritten });
  }

  /** Drop any outcome and go back to the start. */
  reset(): void {
    this.running = false;
    this.switched = false;
    this.storage.clear();
    this.state.set({ kind: "idle" });
  }

  /** Cancels an unfinished record (the "resume" prompt's other button). */
  discardResume(): void {
    if (this.state.getSnapshot().kind === "resume") this.reset();
  }

  /**
   * The wizard's start. From a click. With a running board (`ctx.connected`) it restarts it into update
   * mode; without one it expects the board to already be in update mode.
   */
  async start(ctx: BoardContext): Promise<void> {
    const s = this.state.getSnapshot();
    if (this.running || s.kind === "preparing" || s.kind === "firmware" || s.kind === "switching" || s.kind === "controller") return;
    this.running = true;
    this.switched = false;
    this.state.set({ kind: "preparing" });
    if (!this.rp.latest.getSnapshot()) await this.rp.refreshLatest();
    const manifest = this.rp.latest.getSnapshot();
    if (!manifest || Object.keys(manifest.boards).length === 0) {
      return this.fail("prepare", "No firmware release is available right now. The board was not changed.", false, true);
    }
    let plan: ControllerPlan = "no-updater";
    if (ctx.espSupported) {
      const pf = await this.esp.preflight();
      if (pf.kind === "blocked") return this.fail("prepare", `${pf.why} The board was not changed.`, false, true);
      plan = pf.kind === "ok" ? "update" : "not-offered";
    }
    if (firmwareIsRelease(ctx, manifest)) {
      // The main firmware is already this release: only the controller can still need work.
      this.firmware = "current";
      if (plan === "update" && this.reportedCurrent(ctx)) return this.finish("current", "current");
      if (plan !== "update") return this.finish("current", plan === "not-offered" ? "not-offered" : "no-updater");
      return this.runController();
    }
    this.storage.save({ release: manifest.release, stage: "firmware" });
    this.firmware = "updated";
    this.rp.reset();
    this.state.set({ kind: "firmware", plan });
    if (ctx.connected) await this.rp.start(true);
    else if (ctx.runningWithoutSession) await this.rp.startFromRunning(true);
    else await this.rp.startFromBootsel(true);
    this.afterRpCall();
  }

  /** `rp.start` returned: a download failure leaves the update card idle with an error, nothing touched. */
  private afterRpCall(): void {
    const s = this.rp.state.getSnapshot();
    if (this.state.getSnapshot().kind === "firmware" && s.kind === "idle" && s.error) {
      this.storage.clear();
      this.fail("firmware", s.error, false, true);
    }
  }

  private onRp(): void {
    const mine = this.state.getSnapshot();
    if (mine.kind !== "firmware") return;
    const s = this.rp.state.getSnapshot();
    if (s.kind === "done") {
      this.switched = s.switched === true;
      // The firmware step is over; step 2 (if any) is the persisted resume point.
      if (mine.plan === "not-offered") return this.finish("updated", "not-offered");
      if (mine.plan === "no-updater" && s.board !== "pico_link_hw") return this.finish("updated", "no-updater");
      this.storage.save({ release: this.release(), stage: "controller" });
      this.state.set({ kind: "switching", plan: mine.plan });
    } else if (s.kind === "idle" && !s.error && !s.rebooting) {
      // The user cancelled out of the update card (or restarted the board without updating): not our flow any more.
      this.storage.clear();
      this.running = false;
      this.state.set({ kind: "idle" });
    }
  }

  /**
   * The board is running normal firmware again (call after the controllers' own `boardReturned`).
   * Step 1 -> step 2 happens here.
   */
  async boardReturned(ctx: BoardContext): Promise<void> {
    const s = this.state.getSnapshot();
    if (s.kind !== "switching" || this.advancing) return;
    this.advancing = true;
    try {
      await this.advance(s.plan, ctx);
    } finally {
      this.advancing = false;
    }
  }

  private async advance(plan: ControllerPlan, ctx: BoardContext): Promise<void> {
    if (!ctx.espSupported) return this.finish("updated", "no-updater");
    if (plan !== "update") {
      // The old firmware had no updater (or we did not know): now it does, so the controller may be offered.
      const pf = await this.esp.preflight();
      if (pf.kind === "blocked") return this.fail("controller", `The main firmware was updated, but the controller step could not start: ${pf.why}`, true, true);
      if (pf.kind === "not-offered") return this.finish("updated", "not-offered");
    }
    // The board says its controller is already this release's: no restart into the updater.
    if (this.reportedCurrent(ctx)) return this.finish("updated", "current");
    await this.runController();
  }

  /** True when GET_INFO's reported controller version equals the release's `esp32.version` (a restart would only find "already current"). */
  private reportedCurrent(ctx: BoardContext): boolean {
    const want = this.esp.bundledVersion();
    return want !== undefined && ctx.espSupported && ctx.espVersion !== undefined && ctx.espVersion === want;
  }

  /** Click on "Continue update" after a reload, or on "Try again" after a controller failure. */
  async resume(ctx: BoardContext): Promise<void> {
    const s = this.state.getSnapshot();
    if (s.kind === "failed" && s.stage === "controller" && s.retry) return this.runController();
    if (s.kind !== "resume") return;
    // The record outlives the page, so it is checked against what is true NOW before anything is written.
    const rec = this.storage.load();
    if (!this.rp.latest.getSnapshot()) await this.rp.refreshLatest();
    const manifest = this.rp.latest.getSnapshot();
    const hw = manifest?.boards.pico_link_hw;
    const sameRelease = rec !== null && manifest !== null && rec.release === manifest.release;
    if (rec === null) return this.reset();
    const runningIsRelease = ctx.connected && ctx.espSupported && hw !== undefined && knownVersion(ctx.version) && ctx.version.trim() === hw.version;
    if (!sameRelease || (rec.stage === "controller" && !runningIsRelease)) {
      // A different release, or main firmware that is not the one this controller goes with (the baud could
      // differ): never write the controller from a stale record. Start over from a click instead.
      this.reset();
      return;
    }
    if (rec.stage === "controller" || runningIsRelease) {
      this.firmware = runningIsRelease ? "current" : "updated";
      return this.runController();
    }
    this.state.set({ kind: "idle" });
    await this.start(ctx);
  }

  private async runController(): Promise<void> {
    this.running = true;
    this.storage.save({ release: this.release(), stage: "controller" });
    this.esp.reset();
    this.state.set({ kind: "controller", firmware: this.firmware });
    await this.esp.update();
  }

  private onEsp(): void {
    const s = this.esp.state.getSnapshot();
    if (s.kind === "recovery") this.espFromRecovery = true;
    else if (s.kind === "idle") this.espFromRecovery = false;
    else if (s.kind === "updated" && this.espFromRecovery) {
      // A recovery finish completed the controller on its own: a stale package record must not offer a later resume.
      this.espFromRecovery = false;
      this.discardResume();
    }
    if (this.state.getSnapshot().kind !== "controller") return;
    if (s.kind === "updated") {
      this.finish(this.firmware, s.written.length > 0 ? "updated" : "current");
    } else if (s.kind === "failed") {
      this.fail("controller", s.message, true, true, s.retry === true);
    }
  }

  private finish(firmware: "updated" | "current", controller: ControllerOutcome): void {
    this.running = false;
    this.storage.clear();
    this.state.set({ kind: "done", firmware, controller, release: this.release(), ...(this.switched ? { switched: true as const } : {}) });
  }
}
