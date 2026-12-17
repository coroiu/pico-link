import { BLE_PROTO, BleStatus, decodeHello, DIR_IN, DIR_OUT, encodeRequest, FrameError, HELLO_LEN, ResponseAssembler } from "./bleFrame";
import type { Hello, Response } from "./bleFrame";
import { createStore } from "../session/store";
import type { Store } from "../session/store";
import { TransportError } from "./types";
import type { Transport, Unsubscribe } from "./types";

// GATT identifiers from `.planning/design/2026-12-15-ble-control.md` section 2.1.
export const PL_BLE_SERVICE = "642d021e-28db-47d5-a828-64fbf702ca54";
export const PL_BLE_HELLO = "c96f5fc6-02be-495b-8488-78a8fd4b0a98";
export const PL_BLE_RPC_IN = "a184202b-e2a7-463f-8844-a44d34d0f42d";
export const PL_BLE_RPC_OUT = "7ea002db-417b-4634-bba4-65483d55245f";

/** The chooser filter. The firmware puts the 128-bit service UUID in its advertising payload. */
export const PL_BLE_FILTERS: BluetoothLEScanFilter[] = [{ services: [PL_BLE_SERVICE] }];

/** The page waits up to 15 s for a reply, as over USB (the dongle stalls requests during an inquiry). */
const REQUEST_TIMEOUT_MS = 15_000;
/** Re-read `hello` this often so a connection interval the phone renegotiates after connect reaches the pacing. */
const HELLO_REFRESH_MS = 5_000;
/**
 * Status polls over Bluetooth run about once a second, never faster. A 240-300 ms round trip makes every poll a
 * real share of the link while audio streams, and queues user actions behind it; the page hides the level meter
 * here (`kind === "ble"`), so nothing needs the fast cadence.
 */
const MIN_POLL_MS = 1_000;
/** Round trips of headroom per connection interval, so a long interval stretches the poll rather than saturating it. */
const POLL_INTERVALS_PER_POLL = 4;
/** The banner hides after this many hello reads in a row without the slowed bit (no flicker on a single clear read). */
export const SLOWED_CLEAR_READS = 2;
/** A connect attempt (connect, pairing, handshake) is cut after this long. */
export const CONNECT_DEADLINE_MS = 60_000;
const BUSY_RETRIES = 5;
const BUSY_BACKOFF_MS = 120;
const PAIRING_RETRY_DELAY_MS = 800;
/**
 * A phone-initiated pairing waits on a person at the dongle (the dongle holds the confirm for 15 s), so the subscribe is
 * retried this often, this many times: about 30 s, twice the dongle's own limit.
 */
export const CONFIRM_RETRY_DELAY_MS = 1_000;
export const CONFIRM_RETRY_COUNT = 30;

/** True when the browser exposes Web Bluetooth (Chrome on Android and desktop; Bluefy on iOS). Needs a secure context. */
export function isWebBluetoothSupported(): boolean {
  return typeof navigator !== "undefined" && navigator.bluetooth !== undefined;
}

/**
 * The dongle is not accepting this phone: no bond, no confirm offered, its "Let the next phone in" window closed, or the slots full.
 * `cooldown`: firmware with phone-initiated pairing (hello bit 7) that has paused new phones after repeated unanswered requests.
 * `oldFirmware`: no bit 7, so the firmware cannot pair from a phone at all.
 */
export class BleNeedsAllowError extends TransportError {
  readonly reason: "cooldown" | "oldFirmware" | "full";
  constructor(reason: "cooldown" | "oldFirmware" | "full") {
    super(reason === "full" ? "the dongle has no free phone slots" : "the dongle is not accepting new phones");
    this.reason = reason;
  }
}
/** The OS pairing did not complete (declined, timed out, or refused by the dongle). */
export class BleSecurityError extends TransportError {
  /** The page had waited for a confirm on the dongle (press or Allow) when pairing failed; `headless` says which kind. */
  readonly afterConfirm: { headless: boolean } | null;
  constructor(message: string, afterConfirm: { headless: boolean } | null = null) {
    super(message);
    this.afterConfirm = afterConfirm;
  }
}
/** The dongle speaks a BLE protocol version this page does not know. */
export class BleIncompatibleError extends TransportError {
  readonly proto: number;
  constructor(proto: number) {
    super(`unsupported ble_proto ${proto}`);
    this.proto = proto;
  }
}
/**
 * A request the web should never have sent over BLE reached the dongle (USB_ONLY). The firmware is the authority;
 * this is a page bug, logged as one, not a device error to show the user.
 */
export class BleUsbOnlyError extends TransportError {}
/** The dongle declined a guarded op for now (REFUSED). Not a device fault: try again later. */
export class BleRefusedError extends TransportError {}
/** A Bluetooth connect attempt (pairing included) did not finish within the page-side deadline. */
export class BleConnectTimeoutError extends TransportError {}
/** The request timed out waiting for the reply. */
export class BleTimeoutError extends TransportError {}

export interface BleTransportOptions {
  /** An already-permitted device (from `getDevices()` or the chooser). Absent: `open()` shows the chooser (needs a user gesture). */
  device?: BluetoothDevice;
  /**
   * This browser has connected to this dongle before, so it is probably bonded. Then a closed window is not a reason
   * to stop: the OS reconnects with the stored bond. Unknown or false stops early with {@link BleNeedsAllowError}.
   */
  knownBonded?: boolean;
  requestTimeoutMs?: number;
  helloRefreshMs?: number;
  sleep?: (ms: number) => Promise<void>;
  now?: () => number;
}

/**
 * Web Bluetooth transport. Tunnels the iface-6 requests over the Pico Link Control GATT service in fragments
 * (`bleFrame.ts`). One request in flight, like EP0. `kind` is "ble": update, art, backup and the ESP update stay on USB.
 */
export class BleTransport implements Transport {
  readonly kind = "ble" as const;

  private device: BluetoothDevice | null;
  private server: BluetoothRemoteGATTServer | null = null;
  private helloChar: BluetoothRemoteGATTCharacteristic | null = null;
  private rpcIn: BluetoothRemoteGATTCharacteristic | null = null;
  private rpcOut: BluetoothRemoteGATTCharacteristic | null = null;
  private hello: Hello | null = null;
  private helloAt = 0;
  private clearReads = 0;
  private readonly slowedStore = createStore(false);
  private readonly confirmingStore = createStore<{ headless: boolean } | null>(null);
  private tag = 0;
  private disconnectCbs: Array<() => void> = [];
  private readonly assembler = new ResponseAssembler();
  private pending: { tag: number; resolve: (r: Response) => void; reject: (e: unknown) => void } | null = null;
  private chain: Promise<unknown> = Promise.resolve();
  private readonly opts: Required<Omit<BleTransportOptions, "device">>;
  private readonly onGattDisconnected = () => this.handleDisconnected();
  private readonly onValue = (event: Event) => this.handleNotification(event);

  constructor(options: BleTransportOptions = {}) {
    this.device = options.device ?? null;
    this.opts = {
      knownBonded: options.knownBonded ?? false,
      requestTimeoutMs: options.requestTimeoutMs ?? REQUEST_TIMEOUT_MS,
      helloRefreshMs: options.helloRefreshMs ?? HELLO_REFRESH_MS,
      sleep: options.sleep ?? ((ms) => new Promise((r) => setTimeout(r, ms))),
      now: options.now ?? (() => performance.now()),
    };
  }

  /** The device this transport talks to (once chosen), for identity checks and remembering the bond. */
  get underlyingDevice(): BluetoothDevice | null {
    return this.device;
  }

  /** The latest `hello`, for the UI (bond state, interval). */
  get lastHello(): Hello | null {
    return this.hello;
  }

  /**
   * True from the first hello with the slowed bit until {@link SLOWED_CLEAR_READS} consecutive hellos without it.
   * Hello is re-read from the request path once it is older than `helloRefreshMs` (5 s), so with the roughly 1 s poll
   * a read lands every 5-6 s and the banner hides about 10-12 s after the link speeds up.
   */
  get slowedForAudio(): Store<boolean> {
    return this.slowedStore;
  }

  /**
   * Set while the page waits for a person at the dongle to let this phone in (the dongle offered a confirm and the OS
   * pairing is pending), null otherwise. `headless` picks the words: press the button, or choose Allow on the screen.
   */
  get confirming(): Store<{ headless: boolean } | null> {
    return this.confirmingStore;
  }

  /** About one poll a second; a long connection interval stretches it (four intervals), it never shrinks below 1 s. */
  get minPollIntervalMs(): number {
    return Math.max(MIN_POLL_MS, Math.ceil((this.hello?.intervalMs ?? 0) * POLL_INTERVALS_PER_POLL));
  }

  async open(): Promise<void> {
    if (!isWebBluetoothSupported()) throw new TransportError("Web Bluetooth is not supported in this browser");
    const device = this.device ?? (await navigator.bluetooth!.requestDevice({ filters: PL_BLE_FILTERS }));
    this.device = device;
    if (!device.gatt) throw new TransportError("this Bluetooth device has no GATT server");
    device.addEventListener("gattserverdisconnected", this.onGattDisconnected);

    try {
      this.server = await device.gatt.connect();
      const service = await this.server.getPrimaryService(PL_BLE_SERVICE);
      this.helloChar = await service.getCharacteristic(PL_BLE_HELLO);
      this.rpcIn = await service.getCharacteristic(PL_BLE_RPC_IN);
      this.rpcOut = await service.getCharacteristic(PL_BLE_RPC_OUT);

      // `hello` is the only unauthenticated attribute: it says whether pairing is possible before the OS prompt.
      const first = await this.readHello();
      if (!first.bonded && !first.windowOpen && !first.confirmOk && !this.opts.knownBonded) {
        throw new BleNeedsAllowError(first.slotsFull ? "full" : first.phoneInitiated ? "cooldown" : "oldFirmware");
      }

      // The first access to an encrypted attribute makes the OS pair; it fails while the prompt is up. A new phone on
      // firmware with a confirm waits for a person at the dongle, so it keeps trying for about 30 s.
      await this.subscribeWithRetry(!first.bonded && !first.windowOpen && first.confirmOk ? { headless: first.headless } : null);
      // The MTU, interval and bond state are only final after encryption.
      await this.readHello();
    } catch (err) {
      await this.close();
      throw err;
    }
  }

  controlIn(bRequest: number, wValue: number, length: number): Promise<DataView> {
    return this.enqueue(async () => {
      const r = await this.transact(bRequest, DIR_IN, wValue, length, new Uint8Array(0));
      return new DataView(r.payload.buffer, r.payload.byteOffset, r.payload.byteLength);
    });
  }

  controlOut(bRequest: number, wValue: number, bytes: Uint8Array): Promise<void> {
    return this.enqueue(async () => {
      await this.transact(bRequest, DIR_OUT, wValue, bytes.length, bytes);
    });
  }

  async close(): Promise<void> {
    const device = this.device;
    const rpcOut = this.rpcOut;
    this.rejectPending(new TransportError("BleTransport: closed"));
    rpcOut?.removeEventListener("characteristicvaluechanged", this.onValue);
    this.helloChar = this.rpcIn = this.rpcOut = null;
    const server = this.server;
    this.server = null;
    this.hello = null;
    this.clearReads = 0;
    if (this.slowedStore.getSnapshot()) this.slowedStore.set(false);
    if (this.confirmingStore.getSnapshot()) this.confirmingStore.set(null);
    if (device) device.removeEventListener("gattserverdisconnected", this.onGattDisconnected);
    try {
      await rpcOut?.stopNotifications();
    } catch {
      // Already gone.
    }
    try {
      server?.disconnect();
    } catch {
      // Already disconnected.
    }
  }

  onDisconnect(cb: () => void): Unsubscribe {
    this.disconnectCbs.push(cb);
    return () => {
      this.disconnectCbs = this.disconnectCbs.filter((c) => c !== cb);
    };
  }

  // ---------------------------------------------------------------- internals

  private handleDisconnected(): void {
    this.rejectPending(new TransportError("the Bluetooth link dropped"));
    this.server = null;
    this.rpcIn = null;
    for (const cb of [...this.disconnectCbs]) cb();
  }

  private rejectPending(err: unknown): void {
    const p = this.pending;
    this.pending = null;
    this.assembler.reset();
    p?.reject(err);
  }

  private async readHello(): Promise<Hello> {
    if (!this.helloChar) throw new TransportError("BleTransport: not open");
    const view = await this.helloChar.readValue();
    const hello = view.byteLength >= HELLO_LEN ? decodeHello(view) : null;
    if (!hello) throw new BleIncompatibleError(-1);
    if (hello.proto !== BLE_PROTO) throw new BleIncompatibleError(hello.proto);
    this.hello = hello;
    if (hello.slowed) {
      this.clearReads = 0;
      if (!this.slowedStore.getSnapshot()) this.slowedStore.set(true);
    } else if (this.slowedStore.getSnapshot() && ++this.clearReads >= SLOWED_CLEAR_READS) {
      this.clearReads = 0;
      this.slowedStore.set(false);
    }
    this.helloAt = this.opts.now();
    return hello;
  }

  /**
   * Starts the notifications, which is what makes the OS pair. `confirm` non-null: the dongle is holding a confirm, so retry
   * every second for about 30 s and show the "confirm on the dongle" prompt from the first failure on (a bond that works
   * at once never shows it). Null: the old window logic, one retry.
   */
  private async subscribeWithRetry(confirm: { headless: boolean } | null): Promise<void> {
    const out = this.rpcOut;
    if (!out) throw new TransportError("BleTransport: not open");
    out.addEventListener("characteristicvaluechanged", this.onValue);
    try {
      await out.startNotifications();
      return;
    } catch (err) {
      if (!confirm) {
        await this.opts.sleep(PAIRING_RETRY_DELAY_MS);
        try {
          await out.startNotifications();
          return;
        } catch (retryErr) {
          throw new BleSecurityError(`pairing did not complete: ${String(retryErr)}`);
        }
      }
      let last: unknown = err;
      this.confirmingStore.set(confirm);
      try {
        for (let i = 0; i < CONFIRM_RETRY_COUNT; i++) {
          await this.opts.sleep(CONFIRM_RETRY_DELAY_MS);
          // The dongle dropped the link (declined, or timed out): nothing left to wait for.
          if (!this.server?.connected) break;
          try {
            await out.startNotifications();
            return;
          } catch (e) {
            last = e;
          }
        }
      } finally {
        this.confirmingStore.set(null);
      }
      throw new BleSecurityError(`pairing was not confirmed on the dongle: ${String(last)}`, confirm);
    }
  }

  private enqueue<T>(run: () => Promise<T>): Promise<T> {
    const next = this.chain.then(run, run);
    this.chain = next.catch(() => undefined);
    return next;
  }

  private handleNotification(event: Event): void {
    const value = (event.target as BluetoothRemoteGATTCharacteristic | null)?.value;
    const p = this.pending;
    if (!value || !p) return;
    try {
      const done = this.assembler.push(new Uint8Array(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength)));
      if (!done) return;
      // A reply to an abandoned request: keep waiting for ours.
      if (done.tag !== p.tag) return;
      this.pending = null;
      p.resolve(done);
    } catch (err) {
      this.pending = null;
      this.assembler.reset();
      p.reject(err instanceof FrameError ? new TransportError(`bad BLE reply: ${err.message}`) : err);
    }
  }

  private async transact(bRequest: number, dir: typeof DIR_IN | typeof DIR_OUT, wValue: number, length: number, payload: Uint8Array): Promise<Response> {
    for (let attempt = 0; ; attempt++) {
      const r = await this.exchange(bRequest, dir, wValue, length, payload);
      if (r.status === BleStatus.Busy && attempt < BUSY_RETRIES) {
        await this.opts.sleep(BUSY_BACKOFF_MS * (attempt + 1));
        continue;
      }
      return this.checkStatus(r, bRequest);
    }
  }

  private checkStatus(r: Response, bRequest: number): Response {
    const req = `0x${bRequest.toString(16)}`;
    switch (r.status) {
      case BleStatus.Ok:
        return r;
      case BleStatus.Stall:
        throw new TransportError(`request ${req} stalled`);
      case BleStatus.Busy:
        throw new TransportError(`request ${req} stayed busy`);
      case BleStatus.UsbOnly:
        console.error(`BLE request ${req} was refused as USB-only; the page should not send it over Bluetooth`);
        throw new BleUsbOnlyError(`request ${req} is USB-only`);
      case BleStatus.Refused:
        throw new BleRefusedError(`request ${req} declined for now`);
      case BleStatus.BadFrame:
        throw new TransportError(`request ${req} had a bad frame`);
      default:
        throw new TransportError(`request ${req} failed with status ${r.status}`);
    }
  }

  private async exchange(bRequest: number, dir: typeof DIR_IN | typeof DIR_OUT, wValue: number, length: number, payload: Uint8Array): Promise<Response> {
    const rpcIn = this.rpcIn;
    if (!rpcIn || !this.server?.connected) throw new TransportError("BleTransport: not open");
    if (this.opts.now() - this.helloAt > this.opts.helloRefreshMs) {
      try {
        await this.readHello();
      } catch (err) {
        if (err instanceof BleIncompatibleError) throw err;
        // A failed refresh keeps the last pacing; the request below reports a dead link.
      }
    }
    const maxFrag = this.hello?.maxFrag ?? 20;
    this.tag = (this.tag + 1) & 0xff;
    const tag = this.tag;
    const frags = encodeRequest({ tag, bRequest, dir, wValue, length, payload }, maxFrag);

    this.assembler.reset();
    const reply = new Promise<Response>((resolve, reject) => {
      this.pending = { tag, resolve, reject };
    });
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new BleTimeoutError(`request 0x${bRequest.toString(16)} timed out`)), this.opts.requestTimeoutMs);
    });
    // Both are raced below; an early rejection (a drop or a timeout during the writes) must not go unhandled.
    reply.catch(() => undefined);
    timeout.catch(() => undefined);
    // Set when the request is over (timeout, drop or reply): a send still mid-fragment must not write into the next request.
    let aborted = false;
    const send = async () => {
      for (const frag of frags) {
        if (aborted) throw new BleTimeoutError(`request 0x${bRequest.toString(16)} abandoned`);
        // Never more than max_frag per write: Chrome would otherwise use ATT long writes.
        const buf = new Uint8Array(frag);
        if (rpcIn.writeValueWithResponse) await rpcIn.writeValueWithResponse(buf);
        else await rpcIn.writeValue(buf);
      }
      return reply;
    };
    try {
      return await Promise.race([send(), timeout]);
    } finally {
      aborted = true;
      clearTimeout(timer);
      if (this.pending?.tag === tag) this.pending = null;
    }
  }
}

/**
 * Rejects with {@link BleConnectTimeoutError} when `work` has not settled after `ms`. The limit is on the whole attempt, so
 * a slow but progressing connect (the pairing prompt open) is never cut earlier than `ms`. `work` keeps running; callers
 * tear the session down on rejection.
 */
export function withConnectDeadline<T>(work: Promise<T>, ms: number = CONNECT_DEADLINE_MS): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const limit = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new BleConnectTimeoutError(`Bluetooth connect did not finish in ${ms} ms`)), ms);
  });
  work.catch(() => undefined);
  return Promise.race([work, limit]).finally(() => clearTimeout(timer));
}
