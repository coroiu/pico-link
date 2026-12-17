// Unit tests for `ops.ts` behaviour that isn't a wire-layout fact covered
// by `ops.fixture.test.ts` (fixture-driven, cross-checked against
// `fixtures/host_op/*` from core's write side, bead pico-link-jyhk.19):
// input-validation errors, and round-tripping the `*ForTest` encoders
// `FakeTransport`/tests use to synthesize device replies.
import { describe, expect, it } from "vitest";
import { decodeOpStatus, decodeParseApoResult, encodeOpStatusForTest, encodeParseApoResultForTest, encodePreviewRequest, encodeSaveEffectRequest, encodeSetUsbClassRequest, encodeSetPhoneControlRequest, encodeSetUsbHiresRequest, HOST_OP_SET_USB_HIRES, encodeSetUsbHideRequest, HOST_OP_PARSE_APO, HOST_OP_SET_USB_CLASS, HOST_OP_SET_PHONE_CONTROL, HOST_OP_PHONE_ALLOW, HOST_OP_PHONE_FORGET, PHONE_FORGET_ALL, encodePhoneAllowRequest, encodePhoneForgetRequest, HOST_OP_SET_USB_HIDE, OP_PROTO, OpError, USB_CLASS_OPTIONS } from "./ops";
import { encodePresetBlob } from "./library";

const blob = encodePresetBlob({ name: "Warm", crossfeed: "off", bands: [], preamp: { kind: "auto" }, eqLocked: false });

describe("ops.ts request encoders: input validation", () => {
  it("encodeSaveEffectRequest rejects a wrong-length blob", () => {
    expect(() => encodeSaveEffectRequest(1, 1, 0, new Uint8Array(79))).toThrow(RangeError);
  });

  it("encodePreviewRequest rejects a wrong-length blob", () => {
    expect(() => encodePreviewRequest(1, 0, new Uint8Array(79), false)).toThrow(RangeError);
  });
});

describe("encodeSetUsbClassRequest (op 27)", () => {
  it("is header + one class byte, on op 27, which stays below the BLE ops", () => {
    expect(HOST_OP_SET_USB_CLASS).toBe(27);
    expect(Array.from(encodeSetUsbClassRequest(9, 1))).toEqual([OP_PROTO, 27, 9, 0, 1]);
    expect(Array.from(encodeSetUsbClassRequest(9, 2))).toEqual([OP_PROTO, 27, 9, 0, 2]);
    expect(USB_CLASS_OPTIONS.map((o) => o.id)).toEqual([1, 2]);
  });
});

describe("decodeOpStatus: state 'none' (no op has run since boot / a stale seq)", () => {
  it("decodes state byte 0 as 'none'", () => {
    const bytes = encodeOpStatusForTest({ seq: 0, op: 0, state: "none", error: OpError.None, effectId: 0, libraryRev: 0, persistedSeq: 0, line: 0, band: 0, value: 0, payload: new Uint8Array(0) });
    const status = decodeOpStatus(bytes)!;
    expect(status.state).toBe("none");
    expect(status.opProto).toBe(OP_PROTO);
  });
});

describe("encodeOpStatusForTest / encodeParseApoResultForTest: the FakeTransport-facing inverses of the decoders", () => {
  it("encodeOpStatusForTest round-trips through decodeOpStatus", () => {
    const bytes = encodeOpStatusForTest({ seq: 3, op: HOST_OP_PARSE_APO, state: "rejected", error: OpError.ParseError, effectId: 0, libraryRev: 10, persistedSeq: 0, line: 4, band: 0, value: 0, payload: new Uint8Array(0) });
    const status = decodeOpStatus(bytes)!;
    expect(status).toEqual({ opProto: OP_PROTO, seq: 3, op: HOST_OP_PARSE_APO, state: "rejected", error: OpError.ParseError, effectId: 0, libraryRev: 10, persistedSeq: 0, line: 4, band: 0, value: 0, payload: new Uint8Array(0) });
  });

  it("encodeParseApoResultForTest round-trips through decodeParseApoResult", () => {
    const result = encodeParseApoResultForTest({ blob, collidesWith: 3, copyName: "Warm 2" });
    const decoded = decodeParseApoResult(result)!;
    expect(decoded.collidesWith).toBe(3);
    expect(decoded.copyName).toBe("Warm 2");
    expect(decoded.blob).toEqual(blob);
  });
});

describe("encodeSetUsbHideRequest (op 30)", () => {
  it("is op 30 with a one-byte on/off body", () => {
    expect(HOST_OP_SET_USB_HIDE).toBe(30);
    expect(Array.from(encodeSetUsbHideRequest(4, true))).toEqual([OP_PROTO, 30, 4, 0, 1]);
    expect(Array.from(encodeSetUsbHideRequest(4, false))).toEqual([OP_PROTO, 30, 4, 0, 0]);
  });
});

describe("encodeSetPhoneControlRequest (op 31)", () => {
  it("writes the op byte and one 0/1 body byte", () => {
    expect(HOST_OP_SET_PHONE_CONTROL).toBe(31);
    expect(Array.from(encodeSetPhoneControlRequest(4, true))).toEqual([OP_PROTO, 31, 4, 0, 1]);
    expect(Array.from(encodeSetPhoneControlRequest(4, false))).toEqual([OP_PROTO, 31, 4, 0, 0]);
  });
});

describe("phone ops 28 and 29", () => {
  it("PHONE_ALLOW has no body", () => {
    expect(HOST_OP_PHONE_ALLOW).toBe(28);
    expect(Array.from(encodePhoneAllowRequest(5))).toEqual([OP_PROTO, 28, 5, 0]);
  });
  it("PHONE_FORGET takes the slot, 0xFF for every phone", () => {
    expect(HOST_OP_PHONE_FORGET).toBe(29);
    expect(Array.from(encodePhoneForgetRequest(6, 2))).toEqual([OP_PROTO, 29, 6, 0, 2]);
    expect(Array.from(encodePhoneForgetRequest(6, PHONE_FORGET_ALL))).toEqual([OP_PROTO, 29, 6, 0, 0xff]);
  });
});

describe("encodeSetUsbHiresRequest (op 32)", () => {
  it("sets a state, never toggles", () => {
    expect(HOST_OP_SET_USB_HIRES).toBe(32);
    expect(Array.from(encodeSetUsbHiresRequest(4, true))).toEqual([OP_PROTO, 32, 4, 0, 1]);
    expect(Array.from(encodeSetUsbHiresRequest(5, false))).toEqual([OP_PROTO, 32, 5, 0, 0]);
  });
});
