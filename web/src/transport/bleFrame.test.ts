import { describe, expect, it } from "vitest";
import { BleStatus, decodeHello, DIR_IN, DIR_OUT, encodeRequest, FrameError, ResponseAssembler } from "./bleFrame";

function dv(bytes: number[]): DataView {
  return new DataView(new Uint8Array(bytes).buffer);
}

describe("decodeHello", () => {
  it("reads proto, capped max_frag, state bits, interval and latency", () => {
    const h = decodeHello(dv([1, 0xf4, 0x01, 0b111, 240, 0, 4, 0]));
    expect(h).toEqual({ proto: 1, maxFrag: 244, bonded: true, windowOpen: true, slotsFull: true, slowed: false, confirmOk: false, confirmPending: false, headless: false, phoneInitiated: false, intervalMs: 300, latency: 4, gate: false, bondedUnapproved: false });
  });
  it("reads bit 7 as phone-initiated pairing firmware", () => {
    expect(decodeHello(dv([1, 20, 0, 0x80, 0, 0, 0, 0]))).toMatchObject({ phoneInitiated: true, confirmOk: false });
    expect(decodeHello(dv([1, 20, 0, 0x7f, 0, 0, 0, 0]))!.phoneInitiated).toBe(false);
  });
  it("reads the phone-initiated pairing bits 4, 5 and 6", () => {
    expect(decodeHello(dv([1, 20, 0, 0b0001_0000, 0, 0, 0, 0]))).toMatchObject({ confirmOk: true, confirmPending: false, headless: false, bonded: false });
    expect(decodeHello(dv([1, 20, 0, 0b0111_0000, 0, 0, 0, 0]))).toMatchObject({ confirmOk: true, confirmPending: true, headless: true });
    expect(decodeHello(dv([1, 20, 0, 0b0100_0001, 0, 0, 0, 0]))).toMatchObject({ confirmOk: false, headless: true, bonded: true });
  });
  it("is null when short", () => {
    expect(decodeHello(dv([1, 2, 3]))).toBeNull();
  });
});

describe("encodeRequest", () => {
  it("puts an IN request in one FIRST|LAST fragment with the 8-byte header", () => {
    const frags = encodeRequest({ tag: 7, bRequest: 0x03, dir: DIR_IN, wValue: 0x0102, length: 256, payload: new Uint8Array(0) }, 20);
    expect(frags).toHaveLength(1);
    expect([...frags[0]]).toEqual([0x03, 7, 0x03, 1, 0x02, 0x01, 0x00, 0x01]);
  });

  it("splits a 1024 byte OUT payload at max_frag 244 into 5 fragments that reassemble byte for byte", () => {
    const payload = Uint8Array.from({ length: 1024 }, (_, i) => i & 0xff);
    const frags = encodeRequest({ tag: 9, bRequest: 0x06, dir: DIR_OUT, wValue: 0, length: 1024, payload }, 244);
    expect(frags).toHaveLength(5);
    expect(frags.every((f) => f.length <= 244)).toBe(true);
    expect(frags.map((f) => f[0])).toEqual([0x01, 0x00, 0x00, 0x00, 0x02]);
    expect(frags.every((f) => f[1] === 9)).toBe(true);
    const joined = [...frags[0].subarray(8), ...frags.slice(1).flatMap((f) => [...f.subarray(2)])];
    expect(joined).toEqual([...payload]);
  });

  it("works at the minimum MTU (max_frag 20): 1 KB is 57 writes, none over 20 bytes", () => {
    const frags = encodeRequest({ tag: 1, bRequest: 0x01, dir: DIR_OUT, wValue: 0, length: 1024, payload: new Uint8Array(1024) }, 20);
    expect(frags.length).toBe(1 + Math.ceil((1024 - 12) / 18));
    expect(frags.every((f) => f.length <= 20)).toBe(true);
  });

  it("rejects a max_frag that cannot hold a header", () => {
    expect(() => encodeRequest({ tag: 1, bRequest: 1, dir: DIR_IN, wValue: 0, length: 0, payload: new Uint8Array(0) }, 8)).toThrow(RangeError);
  });
});

describe("ResponseAssembler", () => {
  it("assembles a single-fragment reply", () => {
    const a = new ResponseAssembler();
    const r = a.push(Uint8Array.of(0x03, 5, BleStatus.Ok, 2, 0, 0xaa, 0xbb));
    expect(r).toEqual({ tag: 5, status: 0, payload: Uint8Array.of(0xaa, 0xbb) });
  });

  it("assembles a multi-fragment reply and checks total_len", () => {
    const a = new ResponseAssembler();
    expect(a.push(Uint8Array.of(0x01, 5, 0, 4, 0, 1, 2))).toBeNull();
    expect(a.push(Uint8Array.of(0x00, 5, 3))).toBeNull();
    expect(a.push(Uint8Array.of(0x02, 5, 4))?.payload).toEqual(Uint8Array.of(1, 2, 3, 4));
  });

  it("carries a non-OK status with an empty payload (OUT ack)", () => {
    const a = new ResponseAssembler();
    expect(a.push(Uint8Array.of(0x03, 1, BleStatus.Refused, 0, 0))).toEqual({ tag: 1, status: BleStatus.Refused, payload: new Uint8Array(0) });
  });

  it("drops the stale tail of an abandoned reply", () => {
    expect(new ResponseAssembler().push(Uint8Array.of(0x02, 5, 9))).toBeNull();
  });

  it("throws on a short reply and on an overrun", () => {
    expect(() => new ResponseAssembler().push(Uint8Array.of(0x03, 1, 0, 4, 0, 1))).toThrow(FrameError);
    expect(() => new ResponseAssembler().push(Uint8Array.of(0x03, 1, 0, 1, 0, 1, 2))).toThrow(FrameError);
  });

  it("throws when the tag changes mid-reply", () => {
    const a = new ResponseAssembler();
    a.push(Uint8Array.of(0x01, 5, 0, 2, 0, 1));
    expect(() => a.push(Uint8Array.of(0x02, 6, 2))).toThrow(FrameError);
  });
});
