// A scripted Pico Link Control GATT peripheral for tests and the dev page: the firmware side of the BLE tunnel
// (`bleFrame.ts` section 2.2), good enough to drive `BleTransport` without a phone. Not the real router: replies come
// from a handler the test supplies.
import { BleStatus, FLAG_FIRST, FLAG_LAST, REQ_FIRST_HEADER, REQ_LATER_HEADER } from "./bleFrame";
import { PL_BLE_HELLO, PL_BLE_RPC_IN, PL_BLE_RPC_OUT, PL_BLE_SERVICE } from "./ble";

export interface FakeRequest {
  bRequest: number;
  dir: number;
  wValue: number;
  length: number;
  payload: Uint8Array;
}
export interface FakeReply {
  status?: number;
  payload?: Uint8Array;
}

export interface FakeGattOptions {
  /** Bytes of `hello`. Default: proto 1, max_frag 20, bonded, window closed, interval 0. */
  hello?: Uint8Array;
  reply: (req: FakeRequest) => FakeReply | Promise<FakeReply>;
  /** The first N `startNotifications` calls fail, like the OS pairing prompt being up. */
  startNotificationsFailures?: number;
  /** Notify fragments with this payload size at most (default: the `hello` max_frag). */
  replyFrag?: number;
  /** The dongle drops the link on the Nth failed `startNotifications` (it declined, or its confirm timed out). */
  dropOnFailure?: number;
  /** `startNotifications` never settles: the OS pairing prompt stays open. */
  hangStartNotifications?: boolean;
}

export function helloBytes(o: { proto?: number; maxFrag?: number; state?: number; intervalUnits?: number; latency?: number; flags7?: number } = {}): Uint8Array {
  const b = new Uint8Array(8);
  b[0] = o.proto ?? 1;
  b[1] = (o.maxFrag ?? 20) & 0xff;
  b[2] = ((o.maxFrag ?? 20) >> 8) & 0xff;
  b[3] = o.state ?? 0x01;
  b[4] = (o.intervalUnits ?? 0) & 0xff;
  b[5] = ((o.intervalUnits ?? 0) >> 8) & 0xff;
  b[6] = o.latency ?? 0;
  b[7] = o.flags7 ?? 0;
  return b;
}

class Emitter {
  private listeners = new Map<string, Set<(e: Event) => void>>();
  addEventListener(type: string, cb: (e: Event) => void): void {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type)!.add(cb);
  }
  removeEventListener(type: string, cb: (e: Event) => void): void {
    this.listeners.get(type)?.delete(cb);
  }
  dispatchEvent(event: Event): boolean {
    for (const cb of this.listeners.get(event.type) ?? []) cb(event);
    return true;
  }
}

const dv = (b: Uint8Array) => new DataView(b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength));

export class FakeGatt extends Emitter {
  hello: Uint8Array;
  /** Every `rpc_in` write, in order (to assert fragment sizes). */
  readonly writes: Uint8Array[] = [];
  /** Every request the fake router saw whole. */
  readonly requests: FakeRequest[] = [];
  helloReads = 0;
  connected = false;
  private startFailures: number;
  private cur: { tag: number; head: Omit<FakeRequest, "payload">; chunks: Uint8Array[] } | null = null;
  readonly opts: FakeGattOptions;
  private readonly out: FakeChar;

  constructor(opts: FakeGattOptions) {
    super();
    this.opts = opts;
    this.hello = opts.hello ?? helloBytes();
    this.startFailures = opts.startNotificationsFailures ?? 0;
    this.out = new FakeChar(this, "out");
  }

  /** A `BluetoothDevice` view of this peripheral. */
  get device(): BluetoothDevice {
    const self = this;
    const chars: Record<string, BluetoothRemoteGATTCharacteristic> = {
      [PL_BLE_HELLO]: new FakeChar(this, "hello") as unknown as BluetoothRemoteGATTCharacteristic,
      [PL_BLE_RPC_IN]: new FakeChar(this, "in") as unknown as BluetoothRemoteGATTCharacteristic,
      [PL_BLE_RPC_OUT]: this.out as unknown as BluetoothRemoteGATTCharacteristic,
    };
    const server: BluetoothRemoteGATTServer = {
      get connected() {
        return self.connected;
      },
      async connect() {
        self.connected = true;
        return server;
      },
      disconnect() {
        self.connected = false;
      },
      async getPrimaryService(uuid: string) {
        if (uuid !== PL_BLE_SERVICE) throw new Error("no such service");
        return { getCharacteristic: async (u: string) => chars[u] };
      },
    };
    return Object.assign(this, { id: "fake-dongle", name: "Pico Link", gatt: server }) as unknown as BluetoothDevice;
  }

  /** The peripheral drops the link. */
  drop(): void {
    this.connected = false;
    this.dispatchEvent(new Event("gattserverdisconnected"));
  }

  private failed = 0;
  failStart(): boolean {
    if (this.startFailures > 0) {
      this.startFailures -= 1;
      this.failed += 1;
      if (this.failed === this.opts.dropOnFailure) queueMicrotask(() => this.drop());
      return true;
    }
    return false;
  }

  async receive(frag: Uint8Array): Promise<void> {
    this.writes.push(frag);
    const flags = frag[0];
    if (flags & FLAG_FIRST) {
      const head = { bRequest: frag[2], dir: frag[3], wValue: frag[4] | (frag[5] << 8), length: frag[6] | (frag[7] << 8) };
      this.cur = { tag: frag[1], head, chunks: [frag.subarray(REQ_FIRST_HEADER)] };
    } else if (this.cur) {
      this.cur.chunks.push(frag.subarray(REQ_LATER_HEADER));
    }
    if (!(flags & FLAG_LAST) || !this.cur) return;
    const { tag, head, chunks } = this.cur;
    this.cur = null;
    const total = chunks.reduce((n, c) => n + c.length, 0);
    const payload = new Uint8Array(total);
    let at = 0;
    for (const c of chunks) {
      payload.set(c, at);
      at += c.length;
    }
    const req: FakeRequest = { ...head, payload };
    this.requests.push(req);
    // The write is acknowledged now; the reply comes later, as a notification.
    void Promise.resolve(this.opts.reply(req)).then((reply) => this.notify(tag, reply.status ?? BleStatus.Ok, reply.payload ?? new Uint8Array(0)));
  }

  private notify(tag: number, status: number, payload: Uint8Array): void {
    const max = this.opts.replyFrag ?? (this.hello[1] | (this.hello[2] << 8));
    let off = 0;
    let first = true;
    do {
      const header = first ? 5 : 2;
      const take = Math.min(max - header, payload.length - off);
      const last = off + take >= payload.length;
      const f = new Uint8Array(header + take);
      f[0] = (first ? FLAG_FIRST : 0) | (last ? FLAG_LAST : 0);
      f[1] = tag;
      if (first) {
        f[2] = status;
        f[3] = payload.length & 0xff;
        f[4] = payload.length >> 8;
      }
      f.set(payload.subarray(off, off + take), header);
      this.out.emitValue(f);
      off += take;
      first = false;
    } while (off < payload.length);
  }
}

class FakeChar extends Emitter {
  value: DataView | null = null;
  private readonly gatt: FakeGatt;
  private readonly which: "hello" | "in" | "out";
  constructor(gatt: FakeGatt, which: "hello" | "in" | "out") {
    super();
    this.gatt = gatt;
    this.which = which;
  }
  async readValue(): Promise<DataView> {
    if (this.which === "hello") this.gatt.helloReads += 1;
    return dv(this.gatt.hello);
  }
  async writeValueWithResponse(v: BufferSource): Promise<void> {
    const view = v as ArrayBufferView;
    await this.gatt.receive(new Uint8Array(view.buffer.slice(view.byteOffset, view.byteOffset + view.byteLength)));
  }
  async writeValue(v: BufferSource): Promise<void> {
    return this.writeValueWithResponse(v);
  }
  async startNotifications(): Promise<this> {
    if (this.gatt.opts.hangStartNotifications) return new Promise<this>(() => undefined);
    if (this.gatt.failStart()) throw new Error("GATT operation not permitted");
    return this;
  }
  async stopNotifications(): Promise<this> {
    return this;
  }
  emitValue(bytes: Uint8Array): void {
    const ev = new Event("characteristicvaluechanged");
    Object.defineProperty(ev, "target", { value: this });
    // Microtask hop: a real notification never arrives inside the write call.
    queueMicrotask(() => {
      // The value is set at dispatch, as the spec does: a later fragment must not overwrite an earlier event's value.
      this.value = dv(bytes);
      this.dispatchEvent(ev);
    });
  }
}
