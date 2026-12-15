// The web device-management session API: `GET_RADIO` refresh driven by
// telemetry's `radio_rev`, and the scan/connect/cancel/disconnect/forget/
// quality `HOST_OP`s -- section 13 of
// `.planning/design/2026-09-27-iface6-eq-management-protocol.md`.
//
// Every call is gated on `DeviceInfo.v2.opMask` (bit N = HOST_OP N), so
// firmware without ops 7..12 is never sent a request it cannot answer;
// `FakeTransport({ enableRadio: true })` emulates the device.
//
// `DONE` only means queued: outcomes are observed from `GET_RADIO`
// (attempt, last outcome, scan list) and `GET_LIBRARY` (paired devices).
import type { Session } from "./session";
import { sendHostOp } from "./hostOp";
import { BleRefusedError } from "../transport/ble";
import { createStore } from "./store";
import type { Store } from "./store";
import { decodeRadioSnapshot, emptyRadioSnapshot, RADIO_SNAPSHOT_MAX_LEN } from "../proto/radio";
import type { ConnectStep, RadioOutcome, RadioSnapshot } from "../proto/radio";
import { opMaskSupports } from "../proto/info";
import {
  encodeConnectCancelRequest,
  encodeConnectRequest,
  encodeDisconnectRequest,
  encodeForgetRequest,
  encodeScanStartRequest,
  encodeScanStopRequest,
  encodeSetDeviceQualityRequest,
  HOST_OP_CONNECT,
  HOST_OP_CONNECT_CANCEL,
  HOST_OP_DISCONNECT,
  HOST_OP_FORGET,
  HOST_OP_SCAN_START,
  HOST_OP_SCAN_STOP,
  HOST_OP_SET_DEVICE_QUALITY,
  OpError,
} from "../proto/ops";
import { PL_CFG_REQ_GET_RADIO } from "../transport/types";

export type RadioPhase = "unavailable" | "loading" | "ready" | "error";

/** The conclusion of an attempt this page saw, with the last step it saw (the wire drops the step once it concludes). */
export type WatchedOutcome = RadioOutcome & { step: ConnectStep | undefined };

export interface RadioState {
  phase: RadioPhase;
  snapshot: RadioSnapshot;
  /** `undefined` until an attempt seen here concludes, and after `dismissOutcome()`. */
  outcome: WatchedOutcome | undefined;
  /** `scan_seq` of the last scan this page started; `null` if none. */
  ownScanSeq: number | null;
  /** This page asked for a search and has not seen it end (the dongle can stall every request meanwhile). */
  scanPending: boolean;
}

/** `word` is `scan_seq` for `SCAN_START`, `attempt_seq` for `CONNECT` (`0` = already connected), else `0`. */
export type RadioOpOutcome =
  | { kind: "done"; word: number }
  | { kind: "rejected"; error: OpError }
  | { kind: "timeout" }
  | { kind: "failed" }
  | { kind: "tryLater" }
  | { kind: "unavailable" };

export interface RadioControllerOptions {
  /** How often an in-flight `HOST_OP`'s status is repolled. Default 15ms. */
  opStatusPollMs?: number;
  /** How long to wait for a `HOST_OP` status. Default 3000ms. */
  opStatusTimeoutMs?: number;
  /** Injectable for tests; defaults to `performance.now`. */
  now?: () => number;
  /** How long the dongle may stall requests (it does while searching) before that counts as an error. Default 40000ms: one search lasts about 30s. */
  stallToleranceMs?: number;
}

const REQUIRED_OPS = [HOST_OP_SCAN_START, HOST_OP_SCAN_STOP, HOST_OP_CONNECT, HOST_OP_DISCONNECT, HOST_OP_FORGET, HOST_OP_SET_DEVICE_QUALITY];

function initialState(): RadioState {
  return { phase: "unavailable", snapshot: emptyRadioSnapshot(), outcome: undefined, ownScanSeq: null, scanPending: false };
}

/**
 * Owns the radio traffic for one `Session`; same lifecycle as
 * `LibraryController`. It runs no timer: the caller invokes
 * `checkForRadioChange()` on the cadence it already reads
 * `session.snapshotRef`.
 */
export class RadioController {
  readonly store: Store<RadioState> = createStore<RadioState>(initialState());

  private readonly session: Session;
  private readonly timing: { opStatusPollMs: number; opStatusTimeoutMs: number; now: () => number; stallToleranceMs: number };
  private failingSince: number | null = null;
  private scanPendingSince = 0;
  private lastKnownRev: number | null = null;
  private refreshing: Promise<void> | null = null;
  /** Attempt seqs seen in flight or returned by `connect()`, with their last seen step. */
  private readonly watched = new Map<number, ConnectStep | undefined>();
  private dismissedSeq: number | null = null;

  constructor(session: Session, options: RadioControllerOptions = {}) {
    this.session = session;
    this.timing = {
      opStatusPollMs: options.opStatusPollMs ?? 15,
      opStatusTimeoutMs: options.opStatusTimeoutMs ?? 3_000,
      now: options.now ?? (() => performance.now()),
      stallToleranceMs: options.stallToleranceMs ?? 40_000,
    };
  }

  private opSupported(op: number): boolean {
    const v2 = this.session.statusStore.getSnapshot().info?.v2;
    return !!v2 && opMaskSupports(v2.opMask, op);
  }

  /** `true` once the firmware implements every device-management op (7..12). */
  opsAvailable(): boolean {
    return REQUIRED_OPS.every((op) => this.opSupported(op));
  }

  /** `true` when a connect in progress can be cancelled (op 13). */
  cancelAvailable(): boolean {
    return this.opSupported(HOST_OP_CONNECT_CANCEL);
  }

  async checkForRadioChange(): Promise<void> {
    if (!this.opsAvailable()) {
      if (this.store.getSnapshot().phase !== "unavailable") this.store.set(initialState());
      return;
    }
    // Never keep claiming a search whose end was not seen.
    if (this.store.getSnapshot().scanPending && this.timing.now() - this.scanPendingSince >= this.timing.stallToleranceMs) this.setScanPending(false);
    const rev = this.session.snapshotRef.current?.extras?.radioRev;
    if (rev === undefined) return;
    if (this.lastKnownRev !== null && rev === this.lastKnownRev) return;
    await this.refreshRadio();
  }

  /** Re-fetches `GET_RADIO`. Concurrent callers share one request. */
  refreshRadio(): Promise<void> {
    if (!this.opsAvailable()) return Promise.resolve();
    this.refreshing ??= this.fetchRadio().finally(() => {
      this.refreshing = null;
    });
    return this.refreshing;
  }

  dismissOutcome(): void {
    const current = this.store.getSnapshot();
    if (!current.outcome) return;
    this.dismissedSeq = current.outcome.seq;
    this.store.set({ ...current, outcome: undefined });
  }

  private async fetchRadio(): Promise<void> {
    const before = this.store.getSnapshot();
    if (before.phase === "unavailable") this.store.set({ ...before, phase: "loading" });
    try {
      const bytes = await this.session.enqueueCommand(async () => {
        const view = await this.session.transport.controlIn(PL_CFG_REQ_GET_RADIO, 0, RADIO_SNAPSHOT_MAX_LEN);
        return new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
      });
      const snapshot = decodeRadioSnapshot(bytes);
      if (!snapshot) {
        this.fetchFailed();
        return;
      }
      this.lastKnownRev = snapshot.radioRev;
      this.failingSince = null;
      const { ownScanSeq, scanPending } = this.store.getSnapshot();
      const scanOver = snapshot.scanSeq === ownScanSeq && !snapshot.discovering && snapshot.scanOwner !== "host";
      if (snapshot.attempt) this.watched.set(snapshot.attempt.seq, snapshot.attempt.step ?? this.watched.get(snapshot.attempt.seq));
      this.store.set({ ...this.store.getSnapshot(), phase: "ready", snapshot, outcome: this.outcomeFor(snapshot), scanPending: scanPending && !scanOver });
    } catch {
      this.fetchFailed();
    }
  }

  private fetchFailed(): void {
    // Forget the revision, so the next check retries even if it has not moved.
    this.lastKnownRev = null;
    this.failingSince ??= this.timing.now();
    const current = this.store.getSnapshot();
    // A page that already shows the dongle's state keeps showing it through a passing stall.
    if (current.phase === "ready" && this.timing.now() - this.failingSince < this.timing.stallToleranceMs) return;
    this.store.set({ ...current, phase: "error" });
  }

  private setScanPending(scanPending: boolean): void {
    if (scanPending) this.scanPendingSince = this.timing.now();
    this.store.set({ ...this.store.getSnapshot(), scanPending });
  }

  private outcomeFor(snapshot: RadioSnapshot): WatchedOutcome | undefined {
    const last = snapshot.lastOutcome;
    // A new attempt replaces the old result on screen.
    if (snapshot.attempt || !last || last.seq === this.dismissedSeq || !this.watched.has(last.seq)) return undefined;
    return { ...last, step: this.watched.get(last.seq) };
  }

  async startScan(): Promise<RadioOpOutcome> {
    this.dismissOutcome();
    // The sequence is not known yet: an older search's snapshot must not end this one.
    this.store.set({ ...this.store.getSnapshot(), ownScanSeq: null });
    this.setScanPending(true);
    const result = await this.runOp(HOST_OP_SCAN_START, encodeScanStartRequest);
    if (result.kind !== "done") {
      this.setScanPending(false);
      return result;
    }
    const current = this.store.getSnapshot();
    const { snapshot } = current;
    const scanOver = snapshot.scanSeq === result.word && !snapshot.discovering && snapshot.scanOwner !== "host";
    this.store.set({ ...current, ownScanSeq: result.word, scanPending: current.scanPending && !scanOver });
    return result;
  }

  async stopScan(): Promise<RadioOpOutcome> {
    const result = await this.runOp(HOST_OP_SCAN_STOP, encodeScanStopRequest);
    if (result.kind === "done") this.setScanPending(false);
    return result;
  }

  async connect(addr: string): Promise<RadioOpOutcome> {
    this.dismissOutcome();
    const result = await this.runOp(HOST_OP_CONNECT, (seq) => encodeConnectRequest(seq, addr));
    if (result.kind === "done" && result.word !== 0 && !this.watched.has(result.word)) {
      this.watched.set(result.word, undefined);
      // The attempt may have concluded before the refresh inside `runOp` recorded interest in it.
      const current = this.store.getSnapshot();
      this.store.set({ ...current, outcome: this.outcomeFor(current.snapshot) });
    }
    return result;
  }

  cancelConnect(addr: string): Promise<RadioOpOutcome> {
    return this.runOp(HOST_OP_CONNECT_CANCEL, (seq) => encodeConnectCancelRequest(seq, addr));
  }

  /** `addr` is an intent guard: the dongle refuses unless it is the connected device. */
  disconnect(addr: string): Promise<RadioOpOutcome> {
    return this.runOp(HOST_OP_DISCONNECT, (seq) => encodeDisconnectRequest(seq, addr));
  }

  forget(addr: string): Promise<RadioOpOutcome> {
    return this.runOp(HOST_OP_FORGET, (seq) => encodeForgetRequest(seq, addr));
  }

  /** `ldacQuality`: 1 = 990, 2 = 660, 3 = 330, 4 = Adaptive. */
  setDeviceQuality(addr: string, ldacQuality: number): Promise<RadioOpOutcome> {
    return this.runOp(HOST_OP_SET_DEVICE_QUALITY, (seq) => encodeSetDeviceQualityRequest(seq, addr, ldacQuality));
  }

  private async runOp(op: number, build: (seq: number) => Uint8Array): Promise<RadioOpOutcome> {
    if (!this.opSupported(op)) return { kind: "unavailable" };
    let result;
    try {
      result = await sendHostOp(this.session, op, build, this.timing);
    } catch (err) {
      return err instanceof BleRefusedError ? { kind: "tryLater" } : { kind: "failed" };
    }
    if (result === "timeout") return { kind: "timeout" };
    // A request already in flight may predate this op; wait it out and fetch again.
    await this.refreshing;
    await this.refreshRadio();
    if (result.state === "rejected") return { kind: "rejected", error: result.error };
    return { kind: "done", word: result.effectId };
  }
}
