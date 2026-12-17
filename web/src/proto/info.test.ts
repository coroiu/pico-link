import { describe, expect, it } from "vitest";
import { decodeDeviceInfo, encodeDeviceInfoForTest, INFO_WIRE_LEN, INFO_WIRE_LEN_V8, opMaskSupports } from "./info";

describe("decodeDeviceInfo / encodeDeviceInfoForTest round-trip", () => {
  it("round-trips a populated GET_INFO reply", () => {
    const input = { infoVer: 1, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 0b101, version: "1.2.3-dev" };
    const encoded = encodeDeviceInfoForTest(input);
    expect(encoded.byteLength).toBe(INFO_WIRE_LEN);
    expect(decodeDeviceInfo(encoded)).toEqual(input);
  });

  it("round-trips a v8 reply with ble and esp fields", () => {
    const input = {
      infoVer: 8, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "dev",
      v2: { libProto: 2, opProto: 1, mailboxLen: 1024, opMask: 5, libraryMaxLen: 1022 },
      features: 3,
      usbClass: { active: 2, committed: 2, trial: 0, lastResult: 0 },
      usbModesSupported: 6,
      ble: { transport: 0, bleProto: 0, phoneMax: 0 },
      esp: { state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" },
    };
    const encoded = encodeDeviceInfoForTest(input);
    expect(encoded.byteLength).toBe(INFO_WIRE_LEN_V8);
    expect(decodeDeviceInfo(encoded)).toEqual(input);
  });

  it("returns null when the buffer is shorter than INFO_WIRE_LEN", () => {
    expect(decodeDeviceInfo(new Uint8Array(INFO_WIRE_LEN - 1))).toBeNull();
  });

  it("truncates a version string longer than 32 bytes", () => {
    const encoded = encodeDeviceInfoForTest({ infoVer: 1, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 0, version: "v".repeat(40) });
    expect(decodeDeviceInfo(encoded)!.version.length).toBe(32);
  });
});

describe("boardKindFromFeatures", () => {
  it("classifies by the features word", async () => {
    const m = await import("./info");
    expect(m.boardKindFromFeatures(undefined)).toBe("unknown");
    expect(m.boardKindFromFeatures(0)).toBe("other");
    // VOICE alone: the custom board before the ESP updater (v0.8/v0.9), a CYW43 board since v0.16.0.
    expect(m.boardKindFromFeatures(m.INFO_FEATURE_VOICE, "v0.9.1")).toBe("custom");
    expect(m.boardKindFromFeatures(m.INFO_FEATURE_VOICE, "v0.16.0")).toBe("other");
    expect(m.boardKindFromFeatures(m.INFO_FEATURE_VOICE, "dev")).toBe("other");
    expect(m.boardKindFromFeatures(m.INFO_FEATURE_HEADLESS | m.INFO_FEATURE_VOICE, "v0.18.0")).toBe("pico2w");
    expect(m.boardKindFromFeatures(m.INFO_FEATURE_ESP_UPDATER | m.INFO_FEATURE_VOICE)).toBe("custom");
  });
});

describe("op_mask bit 31 (SET_PHONE_CONTROL) reads as a set bit despite the JS sign", () => {
  it("round-trips a mask with bits 28..31 and answers opMaskSupports for each", () => {
    const opMask = ((1 << 28) | (1 << 29) | (1 << 31) | 0x7e) >>> 0;
    const input = {
      infoVer: 11, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "dev",
      v2: { libProto: 2, opProto: 1, mailboxLen: 1024, opMask, libraryMaxLen: 1061 },
      features: 0,
      usbClass: { active: 2, committed: 2, trial: 0, lastResult: 0 },
      usbModesSupported: 6,
      usbHide: { enabled: false, hidden: false },
      ble: { transport: 0, bleProto: 1, phoneMax: 4 },
      phoneControl: { enabled: true, confirmPending: false },
    };
    const decoded = decodeDeviceInfo(encodeDeviceInfoForTest(input))!;
    expect(decoded.v2!.opMask >>> 0).toBe(opMask);
    for (const op of [28, 29, 31]) expect(opMaskSupports(decoded.v2!.opMask, op)).toBe(true);
    expect(opMaskSupports(decoded.v2!.opMask, 30)).toBe(false);
    expect(decoded.phoneControl).toEqual({ enabled: true, confirmPending: false });
  });
});
