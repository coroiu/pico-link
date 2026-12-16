// Per-session owner of the Backup / Restore flow (UX spec sec 8). Thin: the
// state machine is `pages/dongle/restoreFlow.ts`; this runs the S6 session
// functions (`session/backup.ts`) and dispatches their outcomes. The flow
// store is passed in (CompanionApp keeps it across reconnects so a held file
// survives a replug); the controller itself is created and stopped with the
// session, beside `LibraryController`, so tab switches never kill a restore.
import { parseBackupFile, serializeBackupFile, backupFileName } from "../proto/backupFile";
import type { RestoreStatus } from "../proto/ops";
import { backupAvailable, backupExport, restoreAbort, restoreApply, restorePlan, restoreStatus } from "./backup";
import type { BackupFailure, BackupOptions, RestorePlanSummary } from "./backup";
import type { Session } from "./session";
import { createStore } from "./store";
import type { Store } from "./store";
import { backupCardReducer, plansEqual, restoreReducer } from "../pages/dongle/restoreFlow";
import type { BackupCardEvent, BackupCardState, HeldBackup, RestoreEvent, RestoreState } from "../pages/dongle/restoreFlow";
import type { FailurePhase } from "../pages/dongle/backupCopy";

/** A real backup is about 2 KB; anything above this is not one. */
export const MAX_BACKUP_FILE_BYTES = 64 * 1024;

export interface BackupControllerOptions {
  /** Passed to every S6 call (tests use zero delays). */
  backup?: BackupOptions;
  /** Saves `text` as `filename`. Default: Blob + anchor click. */
  download?: (filename: string, text: string) => void;
  /** Where `beforeunload` is attached while applying. Default `window`. */
  eventTarget?: Pick<Window, "addEventListener" | "removeEventListener">;
}

export function browserDownload(filename: string, text: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: "application/json" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function createFlowStore(initial: RestoreState = { kind: "idle" }): Store<RestoreState> {
  return createStore<RestoreState>(initial);
}

export class BackupController {
  readonly flow: Store<RestoreState>;
  readonly card: Store<BackupCardState> = createStore<BackupCardState>({ kind: "idle" });
  private readonly session: Session;
  private readonly o: BackupControllerOptions;
  private stopped = false;
  /** An apply/poll loop of this controller is in flight. */
  private running = false;
  private unsubscribe: (() => void) | null = null;
  private readonly onBeforeUnload = (e: BeforeUnloadEvent): void => {
    e.preventDefault();
  };
  private unloadAttached = false;

  constructor(session: Session, flow: Store<RestoreState>, options: BackupControllerOptions = {}) {
    this.session = session;
    this.flow = flow;
    this.o = options;
  }

  start(): void {
    this.unsubscribe = this.flow.subscribe(() => this.syncUnloadGuard());
    this.syncUnloadGuard();
  }

  stop(): void {
    this.stopped = true;
    this.unsubscribe?.();
    this.detachUnload();
  }

  /** Backup stays on the cable: over Bluetooth the gate is about transport, not firmware age. */
  viaBle(): boolean {
    return this.session.transport.kind === "ble";
  }

  available(): boolean {
    return backupAvailable(this.session);
  }

  private get target(): Pick<Window, "addEventListener" | "removeEventListener"> | undefined {
    return this.o.eventTarget ?? (typeof window === "undefined" ? undefined : window);
  }

  private syncUnloadGuard(): void {
    const k = this.flow.getSnapshot().kind;
    if (k === "applying" || k === "backingUp") {
      if (!this.unloadAttached) {
        this.target?.addEventListener("beforeunload", this.onBeforeUnload as EventListener);
        this.unloadAttached = true;
      }
    } else this.detachUnload();
  }

  private detachUnload(): void {
    if (this.unloadAttached) {
      this.target?.removeEventListener("beforeunload", this.onBeforeUnload as EventListener);
      this.unloadAttached = false;
    }
  }

  private send(e: RestoreEvent): void {
    if (this.stopped) return;
    this.flow.update((s) => restoreReducer(s, e));
  }

  private sendCard(e: BackupCardEvent): void {
    if (this.stopped) return;
    this.card.update((s) => backupCardReducer(s, e));
  }

  private download(filename: string, text: string): void {
    (this.o.download ?? browserDownload)(filename, text);
  }

  // --- Backup card ---------------------------------------------------------------

  async downloadBackup(): Promise<void> {
    if (this.card.getSnapshot().kind === "preparing") return;
    this.sendCard({ type: "start" });
    const res = await backupExport(this.session, this.o.backup);
    if (!res.ok) return this.sendCard({ type: "failed", failure: res.failure });
    const filename = backupFileName(res.value);
    try {
      this.download(filename, serializeBackupFile(res.value));
    } catch {
      return this.sendCard({ type: "failed", failure: { kind: "transport", message: "download failed" } });
    }
    this.sendCard({ type: "saved", file: res.value, filename });
  }

  // --- Restore ---------------------------------------------------------------------

  /** Reads, validates and stages a picked/dropped file. */
  async loadFile(file: File): Promise<void> {
    this.send({ type: "pick", filename: file.name });
    if (this.flow.getSnapshot().kind !== "checking") return;
    if (file.size > MAX_BACKUP_FILE_BYTES) return this.send({ type: "fileRejected", error: { kind: "notBackup" } });
    let text: string;
    try {
      text = await file.text();
    } catch {
      return this.send({ type: "fileRejected", error: { kind: "notBackup" } });
    }
    const loaded = await parseBackupFile(text);
    if (!loaded.ok) return this.send({ type: "fileRejected", error: loaded.error });
    this.send({ type: "fileLoaded", held: { filename: file.name, loaded } });
    await this.stage();
  }

  /** Runs staging for the `staging` state's held file. */
  private async stage(): Promise<void> {
    const s = this.flow.getSnapshot();
    if (s.kind !== "staging") return;
    const res = await restorePlan(this.session, s.held.loaded, this.o.backup);
    if (res.ok) return this.send({ type: "planned", plan: res.value });
    if (res.failure.kind === "storeFull") return this.send({ type: "storeFull", effectsOver: res.failure.effectsOver, devicesOver: res.failure.devicesOver });
    this.send({ type: "stageFailed", failure: res.failure });
  }

  /** Re-runs staging with the held file ("Try again", "Check again", "Restore again"). */
  async retry(forceNoBackup = false): Promise<void> {
    this.send({ type: "restage", forceNoBackup });
    await this.stage();
  }

  /** Cancel / Done / Choose another: free the device's staging and return to idle. Never during an apply. */
  async dismiss(): Promise<void> {
    const kind = this.flow.getSnapshot().kind;
    if (kind === "staging" || kind === "applying" || kind === "backingUp") return;
    this.send({ type: "reset" });
    if (kind !== "idle" && kind !== "fileError" && kind !== "checking" && this.available()) await restoreAbort(this.session, this.o.backup);
  }

  toggleBackupFirst(): void {
    this.send({ type: "toggleBackupFirst" });
  }

  /** The review's primary button. `backupFirst` is the effective value (false when the checkbox is hidden). */
  async confirm(backupFirst: boolean): Promise<void> {
    const s = this.flow.getSnapshot();
    if (s.kind !== "review" && s.kind !== "backupFailed") return;
    const { held, plan } = s;
    this.send({ type: "confirm", backupFirst });
    if (backupFirst) {
      const res = await backupExport(this.session, this.o.backup);
      if (this.stopped) return;
      if (!res.ok) return this.send({ type: "backupFailed", failure: res.failure });
      try {
        this.download(backupFileName(res.value), serializeBackupFile(res.value));
      } catch {
        return this.send({ type: "backupFailed", failure: { kind: "transport", message: "download failed" } });
      }
      this.send({ type: "backupSaved" });
    }
    await this.runApply(held, plan);
  }

  private phaseFor(f: BackupFailure, progressSeen: boolean): FailurePhase {
    if (progressSeen || f.kind === "transport" || f.kind === "timeout" || f.kind === "badReply") return "during";
    return "applyRefused";
  }

  private async runApply(held: HeldBackup, plan: RestorePlanSummary): Promise<void> {
    this.running = true;
    try {
      let current = plan;
      let progressSeen = false;
      let retried = false;
      for (;;) {
        const res = await restoreApply(this.session, current.planToken, {
          ...this.o.backup,
          onProgress: (st) => {
            progressSeen = true;
            this.send({ type: "progress", status: st });
          },
        });
        if (this.stopped) return;
        if (res.ok) return this.send({ type: "applied", status: res.value.status });
        const f = res.failure;
        // The 2 s host lease drops staging whenever polling pauses (a hidden
        // tab): re-plan once, silently, and apply if nothing changed.
        if ((f.kind === "noSession" || f.kind === "conflict") && !progressSeen && !retried) {
          retried = true;
          const re = await restorePlan(this.session, held.loaded, this.o.backup);
          if (this.stopped) return;
          if (re.ok) {
            if (plansEqual(current, re.value)) {
              current = re.value;
              continue;
            }
            return this.send({ type: "planned", plan: re.value, notice: true });
          }
          if (re.failure.kind === "storeFull") return this.send({ type: "storeFull", effectsOver: re.failure.effectsOver, devicesOver: re.failure.devicesOver });
          return this.send({ type: "applyFailed", failure: re.failure, phase: "applyRefused" });
        }
        return this.send({ type: "applyFailed", failure: f, phase: this.phaseFor(f, progressSeen) });
      }
    } finally {
      this.running = false;
    }
  }

  /**
   * On Settings mount (and after a reconnect): one RESTORE_STATUS read. An
   * apply still running on the device is followed to its end; a finished
   * result is only shown if this page-load's flow was waiting for it.
   */
  async resume(): Promise<void> {
    if (this.running || !this.available()) return;
    const s = this.flow.getSnapshot();
    if (s.kind !== "idle" && s.kind !== "applying") return;
    this.running = true;
    try {
      const first = await restoreStatus(this.session, this.o.backup);
      if (this.stopped) return;
      if (!first.ok) {
        if (s.kind === "applying") this.send({ type: "applyFailed", failure: first.failure, phase: "during" });
        return;
      }
      let st: RestoreStatus = first.value;
      if (st.state === "complete" && s.kind === "applying") return this.send({ type: "applied", status: st });
      if (st.state !== "applying") {
        if (s.kind === "applying") this.send({ type: "applyFailed", failure: { kind: "noSession" }, phase: "during" });
        return;
      }
      this.send({ type: "resumeStatus", status: st });
      for (;;) {
        await new Promise((r) => setTimeout(r, this.o.backup?.applyPollMs ?? 100));
        if (this.stopped) return;
        const next = await restoreStatus(this.session, this.o.backup);
        if (this.stopped) return;
        if (!next.ok) return this.send({ type: "applyFailed", failure: next.failure, phase: "during" });
        st = next.value;
        if (st.state === "complete") return this.send({ type: "applied", status: st });
        if (st.state !== "applying") return this.send({ type: "applyFailed", failure: { kind: "noSession" }, phase: "during" });
        this.send({ type: "progress", status: st });
      }
    } finally {
      this.running = false;
    }
  }
}
