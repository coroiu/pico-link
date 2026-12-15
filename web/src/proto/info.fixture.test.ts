// Asserts info-v1.bin against info-v1.json (review follow-up on
// pico-link-jyhk.11). GET_INFO has no Rust owner (see info-v1.json's own
// `_comment`), so this is the only fixture cross-check for this decoder.
import { describe, expect, it } from "vitest";
import { decodeDeviceInfo, INFO_WIRE_LEN, opMaskSupports } from "./info";
import { HOST_OP_SET_USB_CLASS } from "./ops";
import { fixtureBytes, fixtureJson } from "../test/fixtures";

interface FixtureDeviceInfo {
  wire_len: number;
  info_ver: number;
  import_proto: number;
  status_ver: number;
  telemetry_proto: number;
  telemetry_page_mask: number;
  version_len: number;
  version: string;
}

describe("decodeDeviceInfo vs fixtures/telemetry/info-v1.bin+json", () => {
  it("matches the committed golden", () => {
    const bytes = fixtureBytes("info-v1.bin");
    const fixture = fixtureJson<FixtureDeviceInfo>("info-v1.json");
    expect(fixture.wire_len).toBe(INFO_WIRE_LEN);

    const decoded = decodeDeviceInfo(bytes);
    expect(decoded).not.toBeNull();
    expect(decoded).toEqual({
      infoVer: fixture.info_ver,
      importProto: fixture.import_proto,
      statusVer: fixture.status_ver,
      telemetryProto: fixture.telemetry_proto,
      telemetryPageMask: fixture.telemetry_page_mask,
      version: fixture.version,
    });
    expect(decoded!.version.length).toBe(fixture.version_len);
  });
});

// The 57-byte info_ver 5 reply (radio_proto/radio_max_len appended): no web
// consumer of the new fields yet, so this pins that the older ones still decode.
describe("decodeDeviceInfo vs fixtures/telemetry/info-v5.bin", () => {
  it("still reads v2 fields and features from the longer reply", () => {
    const decoded = decodeDeviceInfo(fixtureBytes("info-v5.bin"));
    const fixture = fixtureJson<{ info_ver: number; op_mask: number; features: number }>("info-v5.json");
    expect(decoded!.infoVer).toBe(fixture.info_ver);
    expect(decoded!.v2!.opMask).toBe(fixture.op_mask);
    expect(decoded!.features).toBe(fixture.features);
  });
});

// The 61-byte info_ver 6 reply (USB audio class state appended).
describe("decodeDeviceInfo vs fixtures/telemetry/info-v6.bin", () => {
  it("reads the USB class fields and keeps every older field", () => {
    const decoded = decodeDeviceInfo(fixtureBytes("info-v6.bin"));
    const fixture = fixtureJson<{
      wire_len: number;
      info_ver: number;
      op_mask: number;
      features: number;
      usb_class_active: number;
      usb_class_committed: number;
      usb_class_trial: number;
      usb_class_last_result: number;
    }>("info-v6.json");
    expect(fixtureBytes("info-v6.bin").byteLength).toBe(fixture.wire_len);
    expect(decoded!.infoVer).toBe(fixture.info_ver);
    expect(decoded!.v2!.opMask).toBe(fixture.op_mask);
    expect(decoded!.features).toBe(fixture.features);
    expect(decoded!.usbClass).toEqual({
      active: fixture.usb_class_active,
      committed: fixture.usb_class_committed,
      trial: fixture.usb_class_trial,
      lastResult: fixture.usb_class_last_result,
    });
    expect(opMaskSupports(decoded!.v2!.opMask, HOST_OP_SET_USB_CLASS)).toBe(true);
    expect(opMaskSupports(decoded!.v2!.opMask, 28)).toBe(false);
  });

  it("has no USB class on a v5 reply, and ignores bytes past 61 or a short v6", () => {
    expect(decodeDeviceInfo(fixtureBytes("info-v5.bin"))!.usbClass).toBeUndefined();
    const longer = new Uint8Array(70);
    longer.set(fixtureBytes("info-v6.bin"));
    longer[65] = 9;
    expect(decodeDeviceInfo(longer)!.usbClass).toEqual({ active: 2, committed: 2, trial: 0, lastResult: 0 });
    const short = fixtureBytes("info-v6.bin").slice(0, 57);
    expect(decodeDeviceInfo(short)!.usbClass).toBeUndefined();
  });
});
