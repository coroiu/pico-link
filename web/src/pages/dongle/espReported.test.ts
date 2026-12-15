import { describe, expect, it } from "vitest";
import { INFO_FEATURE_ESP_UPDATER } from "../../proto/info";
import type { DeviceInfo } from "../../proto/info";
import { espReported, reportedEspVersion, sanitizeEspVersion } from "./espReported";

const info = (esp: DeviceInfo["esp"], features: number | null = INFO_FEATURE_ESP_UPDATER): DeviceInfo => ({
  infoVer: 8, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "v0.2.0", v2: undefined, ...(features === null ? {} : { features }), esp,
});

describe("espReported", () => {
  it("hides on no info, no esp field (v5 firmware), state 0 and a missing feature bit", () => {
    expect(espReported(null).kind).toBe("hidden");
    expect(espReported(info(undefined)).kind).toBe("hidden");
    expect(espReported(info({ state: 0, version: "" })).kind).toBe("hidden");
    expect(espReported(info({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" }, 0)).kind).toBe("hidden");
    expect(espReported(info({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" }, null)).kind).toBe("hidden");
  });
  it("state 1 is pending, then not reported once settled", () => {
    expect(espReported(info({ state: 1, version: "" })).kind).toBe("pending");
    expect(espReported(info({ state: 1, version: "" }), true).kind).toBe("unreported");
  });
  it("state 2 shows the sanitised version; an empty one is not reported", () => {
    expect(espReported(info({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" }))).toEqual({ kind: "version", version: "pl-ctrl 1.1.0 b3000000 sco1" });
    expect(espReported(info({ state: 2, version: "\0\0" })).kind).toBe("unreported");
  });
  it("state 3 and every unknown state 4..255 is one plain not-reported", () => {
    for (let s = 3; s <= 255; s++) expect(espReported(info({ state: s, version: "x" })).kind).toBe("unreported");
  });
  it("reportedEspVersion is only set for a valid reading", () => {
    expect(reportedEspVersion(info({ state: 2, version: "a b" }))).toBe("a b");
    expect(reportedEspVersion(info({ state: 3, version: "" }))).toBeUndefined();
    expect(reportedEspVersion(info(undefined))).toBeUndefined();
  });
});

describe("sanitizeEspVersion", () => {
  it("cuts at the first NUL", () => expect(sanitizeEspVersion("pl-ctrl 1.1.0\0junk")).toBe("pl-ctrl 1.1.0"));
  it("drops control and non-ASCII bytes", () => expect(sanitizeEspVersion("a\x07bé‮c\n")).toBe("abc"));
  it("caps the length", () => expect(sanitizeEspVersion("x".repeat(500))).toHaveLength(31));
  it("keeps markup characters as plain text (React escapes them)", () => expect(sanitizeEspVersion("<b>1")).toBe("<b>1"));
});
