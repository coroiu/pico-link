// WizardModel (bead pico-link-hzhp.4, W2): plain TS, no React. Holds the wizard's intent, the wait tracker that
// feeds `waitedMs`, the auto-open edge, the release prefetch, and the action-id -> controller-method dispatch
// table. No guard lives here: every controller call is an existing method that keeps its own checks.
// Design: .planning/design/2026-12-09-update-wizard-viewmodel.md sec 2.1, 3, 4.
import type { BoardContext, PackageController } from "../../session/packageController";
import type { EspController } from "../../session/espController";
import type { UpdateController } from "../../session/updateController";
import { createStore, type Store } from "../../session/store";
import { autoOpenReason, FALLBACK_MS, waitKey, wizardView } from "./wizardView";
import type { GapId, WizardActionArg, WizardActionHandlers, WizardActionId, WizardInput, WizardIntent, WizardView } from "./wizardTypes";

export interface UpdateControllers { rp: UpdateController; esp: EspController; pkg: PackageController }

/** What only the page knows; the host supplies it on every render via `setEnv`. */
export interface WizardEnv { ctx: BoardContext; controllerDown: boolean; webUsb: boolean }

export const CLOSED_INTENT: WizardIntent = { open: false, from: "settings", file: false, recoveryRun: false, staleResume: false };

/** Time enters purely: the selector gets `waitedMs`, this class owns the clock reading. */
export class WaitTracker {
  key: GapId | null = null;
  since = 0;
  observe(key: GapId | null, now: number): number {
    if (key !== this.key) {
      this.key = key;
      this.since = now;
    }
    return key ? now - this.since : 0;
  }
}

export interface WizardModelOpts {
  controllers: UpdateControllers;
  env: WizardEnv;
  clock: () => number;
  onConnect: () => void;
  /** Injected so tests can drive time; defaults to the global timers. */
  setTimer?: (fn: () => void, ms: number) => unknown;
  clearTimer?: (h: unknown) => void;
}

export class WizardModel {
  readonly intent: Store<WizardIntent> = createStore<WizardIntent>(CLOSED_INTENT);
  readonly release: Store<"loading" | "ready" | "unavailable">;
  readonly tick: Store<number> = createStore(0);
  readonly tracker = new WaitTracker();
  readonly dispatchTable: WizardActionHandlers;
  private readonly c: UpdateControllers;
  get controllers(): UpdateControllers {
    return this.c;
  }
  private env: WizardEnv;
  private readonly clock: () => number;
  private readonly onConnect: () => void;
  private readonly setTimer: (fn: () => void, ms: number) => unknown;
  private readonly clearTimer: (h: unknown) => void;
  private timer: unknown = null;
  private timerKey: GapId | null = null;
  private lastReason: ReturnType<typeof autoOpenReason> = null;
  private readonly unsubs: Array<() => void> = [];

  constructor(o: WizardModelOpts) {
    this.c = o.controllers;
    this.env = o.env;
    this.clock = o.clock;
    this.onConnect = o.onConnect;
    this.setTimer = o.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
    this.clearTimer = o.clearTimer ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));
    this.release = createStore(this.c.rp.latest.getSnapshot() ? "ready" : "loading");
    this.dispatchTable = this.buildTable();
    this.attach();
  }

  /** Subscribes to the controllers. Idempotent; a StrictMode remount calls it again after `dispose`. */
  attach(): void {
    if (this.unsubs.length > 0) return;
    const check = () => this.checkEdge();
    for (const s of [this.c.pkg.state, this.c.rp.state, this.c.rp.latest, this.c.esp.state, this.release]) this.unsubs.push(s.subscribe(check));
    this.checkEdge();
  }

  dispose(): void {
    for (const u of this.unsubs) u();
    this.unsubs.length = 0;
    this.cancelTimer();
  }

  /** Called by the host every render (assignment only, safe during render). Follow with `syncEdge()` in an effect. */
  setEnv(env: WizardEnv): void {
    this.env = env;
  }

  /** Re-evaluates the auto-open edge; the host calls it from an effect after the environment changed. */
  syncEdge(): void {
    this.checkEdge();
  }

  // ------------------------------------------------------------ intent

  open(from: WizardIntent["from"]): void {
    this.intent.update((p) => ({ ...p, open: true, from }));
    void this.prefetch();
  }

  close(): void {
    this.intent.update((p) => (p.open ? { ...p, open: false } : p));
  }

  /** A .uf2 was chosen in the wizard: hands it to the controller (which parses it and refuses a bad one) and marks the run as a file run. */
  loadFile(name: string, bytes: Uint8Array): void {
    this.intent.update((p) => ({ ...p, open: true, file: true }));
    this.c.rp.loadFile(name, bytes);
  }

  /** The host calls this when a session becomes ready. */
  onSessionReady(): void {
    void this.prefetch();
  }

  /** Prefetch of the release list so a later chooser click is not preceded by a network await. */
  async prefetch(): Promise<void> {
    this.release.set("loading");
    await this.c.rp.refreshLatest();
    this.release.set(this.c.rp.latest.getSnapshot() ? "ready" : "unavailable");
  }

  // ------------------------------------------------------------ view

  private pre(): Omit<WizardInput, "waitedMs"> {
    return {
      pkg: this.c.pkg.state.getSnapshot(),
      rp: this.c.rp.state.getSnapshot(),
      esp: this.c.esp.state.getSnapshot(),
      manifest: this.c.rp.latest.getSnapshot(),
      release: this.release.getSnapshot(),
      ctx: this.env.ctx,
      controllerDown: this.env.controllerDown,
      webUsb: this.env.webUsb,
      intent: this.intent.getSnapshot(),
    };
  }

  /** The current view. Arms at most one fallback timer (no interval, no 1 Hz re-render). Idempotent per key. */
  compose(): WizardView {
    const base = this.pre();
    const key = waitKey(base);
    const waitedMs = this.tracker.observe(key, this.clock());
    this.armTimer(key, waitedMs);
    return wizardView({ ...base, waitedMs });
  }

  private armTimer(key: GapId | null, waitedMs: number): void {
    if (key === null || waitedMs >= FALLBACK_MS) {
      this.cancelTimer();
      return;
    }
    if (this.timer !== null && this.timerKey === key) return;
    this.cancelTimer();
    this.timerKey = key;
    this.timer = this.setTimer(() => {
      this.timer = null;
      this.timerKey = null;
      this.tick.update((n) => n + 1);
    }, FALLBACK_MS - waitedMs);
  }

  private cancelTimer(): void {
    if (this.timer !== null) this.clearTimer(this.timer);
    this.timer = null;
    this.timerKey = null;
  }

  /** Auto-open edge: opens once when the reason changes to a non-null value; Close sticks until it changes. */
  private checkEdge(): void {
    const reason = autoOpenReason(this.pre());
    if (reason === this.lastReason) return;
    this.lastReason = reason;
    if (reason !== null) this.intent.update((p) => ({ ...p, open: true, from: "auto" }));
  }

  // ------------------------------------------------------------ dispatch (sec 2.1)

  dispatch(id: WizardActionId, arg?: WizardActionArg): void | Promise<void> {
    return this.dispatchTable[id](arg);
  }

  private fileReady(): boolean {
    return this.intent.getSnapshot().file && this.c.rp.state.getSnapshot().kind === "ready";
  }

  private buildTable(): WizardActionHandlers {
    const { rp, esp, pkg } = this.c;
    const ctx = () => this.env.ctx;
    const intent = (patch: Partial<WizardIntent>) => this.intent.update((p) => ({ ...p, ...patch }));
    // Chooser-opening handlers call the controller synchronously (no await before it): user activation must survive.
    return {
      start: () => pkg.start(ctx()),
      // With a chosen .uf2 these two are the file run's start click (same controller calls the old card made).
      chooseBootsel: () => (this.fileReady() ? rp.startFromBootsel() : pkg.start({ connected: false, espSupported: false, board: "unknown" })),
      chooseRunning: () => (this.fileReady() ? rp.startFromRunning() : pkg.start({ connected: false, espSupported: false, board: "unknown", runningWithoutSession: true })),
      allowBootrom: () => rp.continueInBootsel(),
      confirmBoard: (arg) => {
        if (arg === undefined) return;
        return rp.confirmAndInstall(arg);
      },
      chipSwitch: (arg) => {
        const s = rp.state.getSnapshot();
        if (s.kind !== "needChip") return;
        const to = s.switchTo.length === 1 ? s.switchTo[0] : arg;
        return to && s.switchTo.includes(to) ? rp.chooseChip(to) : undefined;
      },
      chipKeep: () => {
        const s = rp.state.getSnapshot();
        return s.kind === "needChip" && s.keep ? rp.chooseChip(s.keep) : undefined;
      },
      restartWithoutUpdating: () => rp.restartWithoutUpdating(),
      rpResume: () => rp.resume(),
      rpDismiss: () => rp.reset(),
      allowUpdater: () => esp.continueInUpdater(),
      finish: () => {
        intent({ recoveryRun: true });
        return esp.update();
      },
      continueResume: async () => {
        await pkg.resume(ctx());
        if (pkg.state.getSnapshot().kind === "idle") intent({ staleResume: true });
      },
      discard: () => pkg.discardResume(),
      retryStart: () => {
        pkg.reset();
        return pkg.start(ctx());
      },
      retryController: () => pkg.resume(ctx()),
      connect: () => this.onConnect(),
      fileStart: () => {
        intent({ file: true });
        return ctx().connected ? rp.start() : rp.startFromBootsel();
      },
      chooseFile: () => {}, // the picker is the component's click handler; the bytes arrive through `loadFile`
      refreshRelease: () => this.prefetch(),
      done: () => {
        const was = this.intent.getSnapshot();
        pkg.reset();
        if (was.recoveryRun) esp.reset();
        if (was.file) rp.reset();
        intent({ open: false, file: false, recoveryRun: false, staleResume: false });
      },
      close: () => {
        const s = pkg.state.getSnapshot();
        if (s.kind === "failed" && !s.halfWritten) pkg.reset();
        this.close();
      },
    };
  }
}
