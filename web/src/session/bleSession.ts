// The Web Bluetooth counterpart of `webusbSession.ts`: opens a `Session` over a `BleTransport` for the phone path.
// Reconnect after a reload uses `navigator.bluetooth.getDevices()` where the browser has it (VERIFY on Android Chrome,
// design section 10); otherwise the user presses Connect again.
import { Session } from "./session";
import type { SessionOptions } from "./session";
import { createStore } from "./store";
import type { Store } from "./store";
import type { BleTransportOptions } from "../transport/ble";
import { BleAbortedError } from "../transport/approval";
import type { PairView } from "../transport/approval";
import type { PairingController } from "./pairing";
import { BleConnectTimeoutError, BleIncompatibleError, BleNeedsAllowError, BleSecurityError, BleTransport, isWebBluetoothSupported, PL_BLE_FILTERS, withConnectDeadline } from "../transport/ble";

/** Why the last Bluetooth connect attempt did not reach a ready session; null when there is nothing to report. */
export type BleIssue =
  /** No bond and the dongle is not letting new phones in: the user presses the button. */
  | { kind: "needsAllow"; reason: "cooldown" | "oldFirmware" | "full" }
  /** The OS pairing did not complete. */
  | { kind: "security" }
  /** The page waited for the confirm on the dongle and the dongle did not give this phone access (declined, ignored, timed out or cancelled: the page cannot tell which). */
  | { kind: "declined"; headless: boolean }
  /** This phone switched Phone control off over Bluetooth, so the link is gone. */
  | { kind: "phoneControlOff"; headless: boolean }
  | { kind: "incompatible" }
  | { kind: "failed" };

/** What a Bluetooth connect is doing right now; null when idle. */
export type BleProgress = "choosing" | "connecting" | "reconnecting";

const BONDED_KEY = "pl-ble-bonded";

/** Minimal storage seam (`localStorage` in the page, a Map in tests). */
export interface KeyValueStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

function defaultStorage(): KeyValueStorage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

export interface BleSessionManagerOptions extends SessionOptions {
  /** Called once a session reaches ready. A failed or refused attempt is reported through `issue`, never here. */
  onSession: (session: Session) => void;
  /** Gate for the automatic reopen on load: false when another transport (USB) already holds the page. Default true. */
  canAutoOpen?: () => boolean;
  storage?: KeyValueStorage | null;
  /** Overall limit on one connect attempt, ms. Default 60 s. */
  connectDeadlineMs?: number;
  /** Test seam: passed to every `BleTransport` this manager opens (an instant `sleep`, for the confirm retry). */
  transportOptions?: Pick<BleTransportOptions, "sleep">;
}

/**
 * One page's Bluetooth session lifecycle. Opens are serialised through one chain (the same race the USB manager fixed:
 * two openers must not both tear down and then both assign the current session).
 */
export class BleSessionManager implements PairingController {
  /** The reason the last attempt failed, for the connect screen. */
  readonly issue: Store<BleIssue | null> = createStore<BleIssue | null>(null);

  /** Set while a connect waits for a person at the dongle to give this phone access; `headless` picks the words. */
  readonly confirming: Store<{ headless: boolean } | null> = createStore<{ headless: boolean } | null>(null);

  /** The pairing dialog (approval gate firmware): the stage while this phone waits to be approved on the dongle; null otherwise. */
  readonly view: Store<PairView | null> = createStore<PairView | null>(null);

  /** Counts the phones this page paired with after a wait for the dongle (a "Phone paired." toast listens). */
  readonly paired: Store<number> = createStore(0);

  /** Where a connect attempt is, for the connect screen. */
  readonly progress: Store<BleProgress | null> = createStore<BleProgress | null>(null);

  /** Live attempts, one token each: a finishing attempt removes only its own, so it cannot clear another's state. */
  private readonly attempts = new Set<{ kind: BleProgress }>();
  private readonly options: BleSessionManagerOptions;
  private readonly storage: KeyValueStorage | null;
  private currentSession: Session | undefined;
  private liveTransport: BleTransport | null = null;
  private lastDevice: BluetoothDevice | null = null;
  private openChain: Promise<void> = Promise.resolve();

  constructor(options: BleSessionManagerOptions) {
    this.options = options;
    this.storage = options.storage === undefined ? defaultStorage() : options.storage;
  }

  /** Reopens a previously permitted and bonded dongle with no chooser, where the browser supports it. Call once. */
  async start(): Promise<void> {
    if (!isWebBluetoothSupported() || typeof navigator.bluetooth?.getDevices !== "function") return;
    let devices: BluetoothDevice[];
    try {
      devices = await navigator.bluetooth.getDevices();
    } catch {
      return;
    }
    const bonded = this.bondedIds();
    const known = devices.find((d) => bonded.has(d.id));
    if (known) await this.enqueueOpen(known, true).catch(() => undefined);
  }

  /** Shows the chooser and opens what the user picks. Call from a click handler with no `await` before it. */
  async requestDevice(): Promise<void> {
    if (!isWebBluetoothSupported()) return;
    // The chooser must run inside the user gesture; only opening the result goes through the chain.
    const choosing = this.beginAttempt("choosing");
    let device: BluetoothDevice;
    let connecting: { kind: BleProgress };
    try {
      device = await navigator.bluetooth!.requestDevice({ filters: PL_BLE_FILTERS });
      // Counted before the chooser's token goes, so the screen never drops to idle between the two.
      connecting = this.beginAttempt("connecting");
    } finally {
      this.endAttempt(choosing);
    }
    await this.enqueueOpen(device, false, connecting);
  }

  /** Stops whatever session this manager holds (USB took over, or the page is unmounting). */
  releaseSession(): Promise<void> {
    const attempt = this.openChain.then(() => this.stopCurrentSession());
    this.openChain = attempt.then(
      () => undefined,
      () => undefined,
    );
    return attempt;
  }

  stop(): void {
    void this.releaseSession();
  }

  ask(): void {
    void this.liveTransport?.requestApproval().catch(() => undefined);
  }

  cancel(): void {
    void this.liveTransport?.cancelApproval().catch(() => undefined);
  }

  /** The dialog's Close: the connect ends without an error note, the dialog goes. */
  close(): void {
    this.liveTransport?.abort();
    this.view.set(null);
  }

  /** The dongle dropped the link while this phone waited: connect to the same dongle again. */
  reconnect(): void {
    const device = this.lastDevice;
    if (!device) return;
    this.view.set(null);
    void this.enqueueOpen(device, false, this.beginAttempt("connecting")).catch(() => undefined);
  }

  /** Tells the connect screen why the link ended (set by a page action, not by a failed connect). */
  noteIssue(issue: BleIssue): void {
    this.issue.set(issue);
  }

  /** Test/debug hook. */
  get session(): Session | undefined {
    return this.currentSession;
  }

  private enqueueOpen(device: BluetoothDevice, auto = false, token?: { kind: BleProgress }): Promise<void> {
    // Checked when the open actually runs, not when it was queued: USB may have opened in between.
    const attempt = this.openChain.then(() => (auto && this.options.canAutoOpen?.() === false ? undefined : this.performOpen(device, auto, token)));
    this.openChain = attempt.then(
      () => undefined,
      () => undefined,
    );
    return attempt;
  }

  private async performOpen(device: BluetoothDevice, auto: boolean, token?: { kind: BleProgress }): Promise<void> {
    const attempt = token ?? this.beginAttempt(auto ? "reconnecting" : "connecting");
    try {
      await this.openNow(device, auto);
    } finally {
      this.endAttempt(attempt);
    }
  }

  private beginAttempt(kind: BleProgress): { kind: BleProgress } {
    const token = { kind };
    this.attempts.add(token);
    this.publishProgress();
    return token;
  }

  private endAttempt(token: { kind: BleProgress }): void {
    this.attempts.delete(token);
    this.publishProgress();
  }

  /** A running connect wins over an open chooser, which wins over a background reopen. */
  private publishProgress(): void {
    const kinds = new Set([...this.attempts].map((a) => a.kind));
    const next: BleProgress | null = kinds.has("connecting") ? "connecting" : kinds.has("choosing") ? "choosing" : kinds.has("reconnecting") ? "reconnecting" : null;
    if (this.progress.getSnapshot() !== next) this.progress.set(next);
  }

  private async openNow(device: BluetoothDevice, auto: boolean): Promise<void> {
    await this.stopCurrentSession();
    this.issue.set(null);
    const transport = new BleTransport({ device, knownBonded: this.bondedIds().has(device.id), ...this.options.transportOptions });
    const session = new Session(transport, this.options);
    this.lastDevice = device;
    this.liveTransport = transport;
    this.view.set(null);
    let waited = false;
    let lastStage: PairView["stage"] | null = null;
    let lastHeadless = false;
    // The dialog is up while a person has to act: the connect deadline stops then and restarts on approval.
    const holding = createStore(false);
    const unsubscribePairing = transport.pairing.subscribe(() => {
      const v = transport.pairing.getSnapshot();
      if (v) {
        lastStage = v.stage;
        lastHeadless = v.headless;
      }
      holding.set(v !== null);
      this.view.set(v);
    });
    const unsubscribeConfirming = transport.confirming.subscribe(() => {
      const c = transport.confirming.getSnapshot();
      if (c) waited = true;
      this.confirming.set(c);
    });
    try {
      await withConnectDeadline(session.start(), this.options.connectDeadlineMs, holding);
    } catch (err) {
      // After a deadline the link may be wedged mid-pairing: do not wait for the close, it must not hold up the retry.
      const stopping = session.stop().catch(() => undefined);
      if (!(err instanceof BleConnectTimeoutError)) await stopping;
      if (err instanceof BleAbortedError) {
        this.view.set(null);
        return;
      }
      // The dongle closed the link while this phone waited for its answer (it does after a minute with no request).
      if (lastStage !== null && lastStage !== "phone" && !(err instanceof BleConnectTimeoutError)) {
        this.view.set({ stage: "dropped", headless: lastHeadless, secondsLeft: 0, cooldownS: null });
        return;
      }
      this.view.set(null);
      if (err instanceof BleSecurityError) this.forgetBonded(device.id);
      this.issue.set(issueOf(err));
      return;
    } finally {
      unsubscribePairing();
      if (this.liveTransport === transport) this.liveTransport = null;
      unsubscribeConfirming();
      this.confirming.set(null);
    }
    if (session.statusStore.getSnapshot().phase !== "ready") {
      await session.stop().catch(() => undefined);
      this.issue.set({ kind: "failed" });
      return;
    }
    // Re-check after the slow connect: USB may have set its session while this open was in flight, and a
    // bonded dongle in range must never replace a plugged-in one.
    if (auto && this.options.canAutoOpen?.() === false) {
      await session.stop().catch(() => undefined);
      return;
    }
    this.rememberBonded(device.id);
    if (waited) this.paired.set(this.paired.getSnapshot() + 1);
    this.currentSession = session;
    this.options.onSession(session);
  }

  private async stopCurrentSession(): Promise<void> {
    const previous = this.currentSession;
    this.currentSession = undefined;
    if (previous) await previous.stop();
  }

  private bondedIds(): Set<string> {
    try {
      const raw = this.storage?.getItem(BONDED_KEY);
      const parsed: unknown = raw ? JSON.parse(raw) : [];
      return new Set(Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : []);
    } catch {
      return new Set();
    }
  }

  private forgetBonded(id: string): void {
    const ids = this.bondedIds();
    if (!ids.delete(id)) return;
    try {
      this.storage?.setItem(BONDED_KEY, JSON.stringify([...ids]));
    } catch {
      // Storage unavailable: nothing to clear.
    }
  }

  private rememberBonded(id: string): void {
    const ids = this.bondedIds();
    if (ids.has(id)) return;
    ids.add(id);
    try {
      this.storage?.setItem(BONDED_KEY, JSON.stringify([...ids]));
    } catch {
      // Storage unavailable: the next visit just shows the chooser.
    }
  }
}

function issueOf(err: unknown): BleIssue {
  if (err instanceof BleNeedsAllowError) return { kind: "needsAllow", reason: err.reason };
  // A pairing that never finished: the same advice (try again, accept the request). The bond is kept, unlike a refusal.
  if (err instanceof BleSecurityError && err.afterConfirm) return { kind: "declined", headless: err.afterConfirm.headless };
  if (err instanceof BleSecurityError || err instanceof BleConnectTimeoutError) return { kind: "security" };
  if (err instanceof BleIncompatibleError) return { kind: "incompatible" };
  return { kind: "failed" };
}
