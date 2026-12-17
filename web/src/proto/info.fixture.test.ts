// Asserts info-v1.bin against info-v1.json (review follow-up on
// pico-link-jyhk.11). GET_INFO has no Rust owner (see info-v1.json's own
// `_comment`), so this is the only fixture cross-check for this decoder.
import { describe, expect, it } from "vitest";
import { decodeDeviceInfo, encodeDeviceInfoForTest, INFO_WIRE_LEN, opMaskSupports, usbModeSupported } from "./info";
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

// The 62-byte info_ver 6 reply (USB audio class state appended).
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
      usb_modes_supported: number;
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
    expect(decoded!.usbModesSupported).toBe(fixture.usb_modes_supported);
    expect(usbModeSupported(decoded!, 1)).toBe(true);
    expect(usbModeSupported(decoded!, 2)).toBe(true);
    expect(usbModeSupported(decoded!, 3)).toBe(false);
    expect(opMaskSupports(decoded!.v2!.opMask, HOST_OP_SET_USB_CLASS)).toBe(true);
    expect(opMaskSupports(decoded!.v2!.opMask, 28)).toBe(false);
  });

  it("has no USB class on a v5 reply, and ignores bytes past 62 or a short v6", () => {
    expect(decodeDeviceInfo(fixtureBytes("info-v5.bin"))!.usbClass).toBeUndefined();
    const longer = new Uint8Array(70);
    longer.set(fixtureBytes("info-v6.bin"));
    longer[65] = 9;
    expect(decodeDeviceInfo(longer)!.usbClass).toEqual({ active: 2, committed: 2, trial: 0, lastResult: 0 });
    expect(decodeDeviceInfo(longer)!.usbModesSupported).toBe(6);
    const short = fixtureBytes("info-v6.bin").slice(0, 57);
    expect(decodeDeviceInfo(short)!.usbClass).toBeUndefined();
    expect(decodeDeviceInfo(short)!.usbModesSupported).toBeUndefined();
  });

  it("reads a dev-build 61-byte v6 as UAC1+UAC2 and a future Hi-res bit as supported", () => {
    const old = fixtureBytes("info-v6.bin").slice(0, 61);
    const d = decodeDeviceInfo(old)!;
    expect(d.usbClass).toBeDefined();
    expect(d.usbModesSupported).toBeUndefined();
    expect(usbModeSupported(d, 1) && usbModeSupported(d, 2) && !usbModeSupported(d, 3)).toBe(true);
    const hi = fixtureBytes("info-v6.bin").slice();
    hi[61] = 0x0e;
    expect(usbModeSupported(decodeDeviceInfo(hi)!, 3)).toBe(true);
  });
});

// The 65-byte info_ver 7 reply of a BLE-capable build (bead pico-link-l838.3): the
// BLE append has no web consumer yet (l838.5), so this pins that every older field
// still decodes from the longer reply.
describe("decodeDeviceInfo vs fixtures/telemetry/info-v7.bin", () => {
  it("keeps every v6 field and sees the BLE feature bit", () => {
    const bytes = fixtureBytes("info-v7.bin");
    const fixture = fixtureJson<{ wire_len: number; info_ver: number; op_mask: number; features: number; ble_proto: number }>("info-v7.json");
    expect(bytes.byteLength).toBe(fixture.wire_len);
    const decoded = decodeDeviceInfo(bytes);
    expect(decoded!.infoVer).toBe(7);
    expect(decoded!.v2!.opMask).toBe(fixture.op_mask);
    expect(decoded!.features).toBe(fixture.features);
    expect(decoded!.features! & 0x10).toBe(0x10);
    expect(decoded!.usbClass).toEqual({ active: 2, committed: 2, trial: 0, lastResult: 0 });
    expect(decoded!.usbModesSupported).toBe(6);
    expect(bytes[63]).toBe(fixture.ble_proto);
  });
});

// info_ver 8 (bead pico-link-l9py.3): the single linear 99-byte reply every build emits.
describe("decodeDeviceInfo vs fixtures/telemetry/info-v8*.bin", () => {
  type V8 = { wire_len: number; info_ver: number; features: number; transport: number; ble_proto: number; phone_max: number; esp_state: number; esp_version_len: number; esp_version: string };
  it.each(["info-v8", "info-v8-ble"])("%s decodes against its json", (name) => {
    const bytes = fixtureBytes(`${name}.bin`);
    const fixture = fixtureJson<V8>(`${name}.json`);
    expect(bytes.byteLength).toBe(fixture.wire_len);
    const decoded = decodeDeviceInfo(bytes)!;
    expect(decoded.infoVer).toBe(8);
    expect(decoded.features).toBe(fixture.features);
    expect(decoded.usbClass).toEqual({ active: 2, committed: 2, trial: 0, lastResult: 0 });
    expect(decoded.usbModesSupported).toBe(6);
    expect(decoded.ble).toEqual({ transport: fixture.transport, bleProto: fixture.ble_proto, phoneMax: fixture.phone_max });
    expect(decoded.esp).toEqual({ state: fixture.esp_state, version: fixture.esp_version });
    expect(fixture.esp_version_len).toBe(fixture.esp_version.length);
  });

  it("custom-board fixture carries the banner string; the Pimoroni one has no ESP32", () => {
    expect(decodeDeviceInfo(fixtureBytes("info-v8.bin"))!.esp).toEqual({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" });
    expect(decodeDeviceInfo(fixtureBytes("info-v8-ble.bin"))!.esp).toEqual({ state: 0, version: "" });
  });

  it("v5, v6 and v7 fixtures have no esp or ble", () => {
    for (const n of ["info-v5.bin", "info-v6.bin", "info-v7.bin"]) {
      const d = decodeDeviceInfo(fixtureBytes(n))!;
      expect(d.esp).toBeUndefined();
      expect(d.ble).toBeUndefined();
    }
  });

  it("a 98-byte truncation of v8 has no esp but keeps every older field", () => {
    const d = decodeDeviceInfo(fixtureBytes("info-v8.bin").slice(0, 98))!;
    expect(d.esp).toBeUndefined();
    expect(d.ble).toBeUndefined();
    expect(d.usbModesSupported).toBe(6);
  });

  it("an unknown or reserved esp_state reads as not reported, with no version", () => {
    for (const st of [4, 5, 9, 255]) {
      const b = fixtureBytes("info-v8.bin").slice();
      b[65] = st;
      expect(decodeDeviceInfo(b)!.esp).toEqual({ state: 3, version: "" });
    }
  });

  it("a v7-labelled reply padded to 99 bytes does not grow esp", () => {
    const b = fixtureBytes("info-v8.bin").slice();
    b[0] = 7;
    expect(decodeDeviceInfo(b)!.esp).toBeUndefined();
  });
});

// info_ver 9 (bead pico-link-dag6.6): v8 plus one `usb_hide` byte (100 bytes).
describe("decodeDeviceInfo vs fixtures/telemetry/info-v9*.bin", () => {
  it.each([
    ["info-v9", { enabled: true, hidden: true }],
    ["info-v9-off", { enabled: false, hidden: false }],
  ] as const)("%s decodes the hide byte and keeps every v8 field", (name, hide) => {
    const bytes = fixtureBytes(`${name}.bin`);
    const fixture = fixtureJson<{ wire_len: number; info_ver: number }>(`${name}.json`);
    expect(bytes.byteLength).toBe(fixture.wire_len);
    const d = decodeDeviceInfo(bytes)!;
    expect(d.infoVer).toBe(9);
    expect(d.usbHide).toEqual(hide);
    expect(d.esp).toEqual({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" });
    expect(d.usbModesSupported).toBe(6);
  });

  it("a v8 reply, or a v9 reply cut one byte short, has no hide state", () => {
    expect(decodeDeviceInfo(fixtureBytes("info-v8.bin"))!.usbHide).toBeUndefined();
    expect(decodeDeviceInfo(fixtureBytes("info-v9.bin").slice(0, 99))!.usbHide).toBeUndefined();
  });
});

// info_ver 10 (bead pico-link-f1rf.6): v9 plus `usb_class_last_trial` (101 bytes).
describe("decodeDeviceInfo vs fixtures/telemetry/info-v10.bin", () => {
  it("decodes last_trial and keeps every v9 field", () => {
    const bytes = fixtureBytes("info-v10.bin");
    const fixture = fixtureJson<{ wire_len: number; usb_class_last_trial: number; usb_class_last_result: number }>("info-v10.json");
    expect(bytes.byteLength).toBe(fixture.wire_len);
    const d = decodeDeviceInfo(bytes)!;
    expect(d.infoVer).toBe(10);
    expect(d.usbClass).toEqual({ active: 2, committed: 2, trial: 0, lastResult: fixture.usb_class_last_result, lastTrial: fixture.usb_class_last_trial });
    expect(d.usbClass!.lastTrial).toBe(3);
    expect(d.usbHide).toEqual({ enabled: true, hidden: true });
    expect(d.esp).toEqual({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" });
  });

  it("a v9 reply, or a v10 reply cut one byte short, has no last_trial (old firmware)", () => {
    expect(decodeDeviceInfo(fixtureBytes("info-v9.bin"))!.usbClass!.lastTrial).toBeUndefined();
    expect(decodeDeviceInfo(fixtureBytes("info-v10.bin").slice(0, 100))!.usbClass!.lastTrial).toBeUndefined();
  });

  it("the test encoder writes last_trial as byte 100 of a 101-byte reply", () => {
    const d = decodeDeviceInfo(fixtureBytes("info-v10.bin"))!;
    const out = encodeDeviceInfoForTest(d as never);
    expect(out.byteLength).toBe(101);
    expect(out[100]).toBe(3);
    expect(decodeDeviceInfo(out)!.usbClass!.lastTrial).toBe(3);
  });
});

// info_ver 11 (bead pico-link-l838.22.4): v10 plus `phone_control` (102 bytes).
describe("decodeDeviceInfo vs fixtures/telemetry/info-v11.bin", () => {
  it("decodes the phone control byte and keeps every v10 field", () => {
    const bytes = fixtureBytes("info-v11.bin");
    const fixture = fixtureJson<{ wire_len: number; phone_control: number; op_mask: number }>("info-v11.json");
    expect(bytes.byteLength).toBe(fixture.wire_len);
    expect(bytes.byteLength).toBe(102);
    const d = decodeDeviceInfo(bytes)!;
    expect(d.infoVer).toBe(11);
    expect(d.phoneControl).toEqual({ enabled: true, confirmPending: true });
    expect(d.v2!.opMask).toBe(fixture.op_mask);
    expect((d.v2!.opMask >>> 31) & 1).toBe(1);
    expect(d.usbClass!.lastTrial).toBe(3);
    expect(d.usbHide).toEqual({ enabled: true, hidden: true });
  });

  it("each bit reads on its own; a v10 reply, or a v11 reply cut one byte short, has no phone control state", () => {
    const b = fixtureBytes("info-v11.bin").slice();
    b[101] = 1;
    expect(decodeDeviceInfo(b)!.phoneControl).toEqual({ enabled: true, confirmPending: false });
    b[101] = 2;
    expect(decodeDeviceInfo(b)!.phoneControl).toEqual({ enabled: false, confirmPending: true });
    b[101] = 0;
    expect(decodeDeviceInfo(b)!.phoneControl).toEqual({ enabled: false, confirmPending: false });
    expect(decodeDeviceInfo(fixtureBytes("info-v10.bin"))!.phoneControl).toBeUndefined();
    expect(decodeDeviceInfo(fixtureBytes("info-v11.bin").slice(0, 101))!.phoneControl).toBeUndefined();
  });
});

describe("decodeDeviceInfo vs fixtures/telemetry/info-v12.bin", () => {
  it("decodes the usb_hires byte and keeps every v11 field", () => {
    const bytes = fixtureBytes("info-v12.bin");
    const fixture = fixtureJson<{ wire_len: number; usb_hires: number; backup_max_len: number }>("info-v12.json");
    expect(bytes.byteLength).toBe(fixture.wire_len);
    expect(bytes.byteLength).toBe(103);
    expect(fixture.backup_max_len).toBe(1119);
    const d = decodeDeviceInfo(bytes)!;
    expect(d.infoVer).toBe(12);
    expect(bytes[102]).toBe(fixture.usb_hires);
    expect(d.usbHires).toEqual({ supported: true, on: true, offered: false, pending: false, lastRevert: true });
    expect(d.phoneControl).toEqual({ enabled: true, confirmPending: true });
    expect(d.usbClass!.lastTrial).toBe(2);
    expect(d.usbHide).toEqual({ enabled: true, hidden: true });
    expect(d.usbModesSupported).toBe(6);
  });

  it("each bit reads on its own; a v11 reply, or a v12 reply cut one byte short, has no usb_hires", () => {
    const b = fixtureBytes("info-v12.bin").slice();
    const bits = ["supported", "on", "offered", "pending", "lastRevert"] as const;
    bits.forEach((name, i) => {
      b[102] = 1 << i;
      const h = decodeDeviceInfo(b)!.usbHires!;
      for (const other of bits) expect(h[other]).toBe(other === name);
    });
    b[102] = 0;
    expect(decodeDeviceInfo(b)!.usbHires).toEqual({ supported: false, on: false, offered: false, pending: false, lastRevert: false });
    expect(decodeDeviceInfo(fixtureBytes("info-v11.bin"))!.usbHires).toBeUndefined();
    expect(decodeDeviceInfo(fixtureBytes("info-v12.bin").slice(0, 102))!.usbHires).toBeUndefined();
  });
});
