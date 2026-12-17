// BLE control framing (ble_proto 1), pure functions. The wire format is
// `.planning/design/2026-12-15-ble-control.md` section 2.2: the iface-6 request
// model (bRequest, direction, wValue, length, payload) tunnelled over two GATT
// characteristics in fragments of at most `max_frag` bytes. Little-endian.

export const BLE_PROTO = 1;

export const FLAG_FIRST = 0x01;
export const FLAG_LAST = 0x02;

export const DIR_OUT = 0;
export const DIR_IN = 1;

/** Largest fragment the firmware ever advertises: one LE Data Length PDU (251 - 4 L2CAP - 3 ATT). */
export const MAX_FRAG_CAP = 244;
/** Request header in the first fragment (flags, tag, bRequest, dir, wValue, length). */
export const REQ_FIRST_HEADER = 8;
/** Header of every later request fragment (flags, tag). */
export const REQ_LATER_HEADER = 2;
/** Response header in the first fragment (flags, tag, status, total_len). */
export const RSP_FIRST_HEADER = 5;
export const RSP_LATER_HEADER = 2;

export const BleStatus = {
  Ok: 0,
  /** What USB would stall on. */
  Stall: 1,
  /** Mailbox pending, retry. */
  Busy: 2,
  UsbOnly: 3,
  BadFrame: 4,
  /** A guarded op declined; try again later. Not an error. */
  Refused: 5,
  /** The link is bonded but the dongle has not approved this phone (approval gate firmware): only the APPROVAL frame is served. */
  NotApproved: 6,
} as const;
export type BleStatusCode = (typeof BleStatus)[keyof typeof BleStatus];

export const HELLO_LEN = 8;
export const HELLO_STATE_BONDED = 0x01;
export const HELLO_STATE_WINDOW_OPEN = 0x02;
export const HELLO_STATE_SLOTS_FULL = 0x04;
/** Firmware `PL_BLE_HELLO_SLOWED`: the link is on the slow interval used while audio streams. */
export const HELLO_STATE_SLOWED = 0x08;
/** Firmware `PL_BLE_HELLO_CONFIRM_OK`: a new phone can pair now, confirmed by a press or a choice on the dongle. */
export const HELLO_STATE_CONFIRM_OK = 0x10;
/** Firmware `PL_BLE_HELLO_CONFIRM_PENDING`: this link is waiting for that confirm. */
export const HELLO_STATE_CONFIRM_PENDING = 0x20;
/** Firmware `PL_BLE_HELLO_HEADLESS`: the confirm is a button press (else a choice on the screen). */
export const HELLO_STATE_HEADLESS = 0x40;
/** Firmware `PL_BLE_HELLO_PHONE_INITIATED`: always set by firmware with phone-initiated pairing, so a clear `confirmOk` there means cooldown. */
export const HELLO_STATE_PHONE_INITIATED = 0x80;

/** Hello byte 7 (reserved before the approval gate): bit 0, this firmware gates commands on an approval, not on the bond. */
export const HELLO_FLAG_APPROVAL_GATE = 0x01;
/** Hello byte 7 bit 1: this link is encrypted and bonded but not approved. */
export const HELLO_FLAG_BONDED_UNAPPROVED = 0x02;

export interface Hello {
  proto: number;
  /** Largest fragment to write, already capped at {@link MAX_FRAG_CAP}. */
  maxFrag: number;
  /** This link is bonded and encrypted. */
  bonded: boolean;
  /** The "Allow a phone" window is open. */
  windowOpen: boolean;
  /** All phone slots are used. */
  slotsFull: boolean;
  /** The link is slowed for audio: the page answers slowly while music plays. */
  slowed: boolean;
  /** A new phone can pair now with a confirm on the dongle (firmware with phone-initiated pairing; clear on older firmware and during the dongle's cooldown). */
  confirmOk: boolean;
  /** This link is waiting for that confirm. */
  confirmPending: boolean;
  /** The dongle has no screen: the confirm is a press of its button. */
  headless: boolean;
  /** The firmware knows phone-initiated pairing (hello bit 7). Clear: older firmware. */
  phoneInitiated: boolean;
  /** Connection interval in ms, 0 when the firmware does not know. */
  intervalMs: number;
  latency: number;
  /** Approval gate firmware (hello byte 7 bit 0): the phone must be approved on the dongle before any command. */
  gate: boolean;
  /** This link is bonded but not approved (byte 7 bit 1). */
  bondedUnapproved: boolean;
}

/** Decodes the 8-byte `hello` characteristic. Returns null when it is too short. */
export function decodeHello(view: DataView): Hello | null {
  if (view.byteLength < HELLO_LEN) return null;
  const state = view.getUint8(3);
  return {
    proto: view.getUint8(0),
    maxFrag: Math.min(view.getUint16(1, true), MAX_FRAG_CAP),
    bonded: (state & HELLO_STATE_BONDED) !== 0,
    windowOpen: (state & HELLO_STATE_WINDOW_OPEN) !== 0,
    slotsFull: (state & HELLO_STATE_SLOTS_FULL) !== 0,
    slowed: (state & HELLO_STATE_SLOWED) !== 0,
    confirmOk: (state & HELLO_STATE_CONFIRM_OK) !== 0,
    confirmPending: (state & HELLO_STATE_CONFIRM_PENDING) !== 0,
    headless: (state & HELLO_STATE_HEADLESS) !== 0,
    phoneInitiated: (state & HELLO_STATE_PHONE_INITIATED) !== 0,
    intervalMs: view.getUint16(4, true) * 1.25,
    latency: view.getUint8(6),
    gate: (view.getUint8(7) & HELLO_FLAG_APPROVAL_GATE) !== 0,
    bondedUnapproved: (view.getUint8(7) & HELLO_FLAG_BONDED_UNAPPROVED) !== 0,
  };
}

export interface RequestFields {
  tag: number;
  bRequest: number;
  dir: typeof DIR_OUT | typeof DIR_IN;
  wValue: number;
  /** OUT: total payload bytes. IN: the most reply bytes the host accepts. */
  length: number;
  payload: Uint8Array;
}

/** Splits one request into fragments no larger than `maxFrag`. Throws when `maxFrag` cannot hold a header. */
export function encodeRequest(req: RequestFields, maxFrag: number): Uint8Array[] {
  if (maxFrag <= REQ_FIRST_HEADER) throw new RangeError(`max_frag ${maxFrag} cannot hold a request header`);
  if (req.length > 0xffff || req.wValue > 0xffff) throw new RangeError("wValue/length exceed 16 bits");
  const frags: Uint8Array[] = [];
  let offset = 0;
  let first = true;
  do {
    const header = first ? REQ_FIRST_HEADER : REQ_LATER_HEADER;
    const take = Math.min(maxFrag - header, req.payload.length - offset);
    const last = offset + take >= req.payload.length;
    const out = new Uint8Array(header + take);
    out[0] = (first ? FLAG_FIRST : 0) | (last ? FLAG_LAST : 0);
    out[1] = req.tag & 0xff;
    if (first) {
      out[2] = req.bRequest & 0xff;
      out[3] = req.dir;
      out[4] = req.wValue & 0xff;
      out[5] = (req.wValue >> 8) & 0xff;
      out[6] = req.length & 0xff;
      out[7] = (req.length >> 8) & 0xff;
    }
    out.set(req.payload.subarray(offset, offset + take), header);
    frags.push(out);
    offset += take;
    first = false;
  } while (offset < req.payload.length);
  return frags;
}

export interface Response {
  tag: number;
  status: number;
  payload: Uint8Array;
}

export class FrameError extends Error {}

/**
 * Reassembles one response from notified fragments. `push` returns the finished
 * response on the LAST fragment, null while more are due, and throws
 * {@link FrameError} when the stream is malformed (a gap, an overrun, a length
 * that disagrees with `total_len`). A non-FIRST fragment before any FIRST is a
 * stale tail of an abandoned response and is dropped (null).
 */
export class ResponseAssembler {
  private tag = -1;
  private status = 0;
  private total = 0;
  private chunks: Uint8Array[] = [];
  private got = 0;
  private active = false;

  push(frag: Uint8Array): Response | null {
    if (frag.length < RSP_LATER_HEADER) throw new FrameError("response fragment too short");
    const flags = frag[0];
    const isFirst = (flags & FLAG_FIRST) !== 0;
    const isLast = (flags & FLAG_LAST) !== 0;
    if (isFirst) {
      if (frag.length < RSP_FIRST_HEADER) throw new FrameError("first response fragment too short");
      this.tag = frag[1];
      this.status = frag[2];
      this.total = frag[3] | (frag[4] << 8);
      this.chunks = [frag.subarray(RSP_FIRST_HEADER)];
      this.got = frag.length - RSP_FIRST_HEADER;
      this.active = true;
    } else {
      if (!this.active) return null;
      if (frag[1] !== this.tag) throw new FrameError("response fragment tag changed mid-reply");
      this.chunks.push(frag.subarray(RSP_LATER_HEADER));
      this.got += frag.length - RSP_LATER_HEADER;
    }
    if (this.got > this.total) throw new FrameError(`response overran total_len (${this.got} > ${this.total})`);
    if (!isLast) return null;
    this.active = false;
    if (this.got !== this.total) throw new FrameError(`response ended short (${this.got} of ${this.total})`);
    const payload = new Uint8Array(this.total);
    let at = 0;
    for (const c of this.chunks) {
      payload.set(c, at);
      at += c.length;
    }
    this.chunks = [];
    return { tag: this.tag, status: this.status, payload };
  }

  /** Drops any partial reply. */
  reset(): void {
    this.active = false;
    this.chunks = [];
    this.got = 0;
  }
}
