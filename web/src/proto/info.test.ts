import { describe, expect, it } from "vitest";
import { decodeDeviceInfo, encodeDeviceInfoForTest, INFO_WIRE_LEN } from "./info";

describe("decodeDeviceInfo / encodeDeviceInfoForTest round-trip", () => {
  it("round-trips a populated GET_INFO reply", () => {
    const input = { infoVer: 1, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 0b101, version: "1.2.3-dev" };
    const encoded = encodeDeviceInfoForTest(input);
    expect(encoded.byteLength).toBe(INFO_WIRE_LEN);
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
