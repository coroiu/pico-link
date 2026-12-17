// Every `fixtures/backup/*.bin` must decode to exactly its `.json` golden
// (emitted by core's `image_json`, `core/src/app/backup_fixtures.rs`).
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { BackupDecodeError, boardFromWire, crc32, decodeBackupImage, summariseBackup } from "./backup";
import type { BackupImage } from "./backup";
import { FIXTURES_ROOT } from "../test/fixtures";

const DIR = path.join(FIXTURES_ROOT, "backup");
const names = readdirSync(DIR)
  .filter((f) => f.endsWith(".bin"))
  .map((f) => f.slice(0, -4));

interface Golden {
  wire_len: number;
  crc32: number;
  source_board: number;
  source_local_addr: string;
  fw_build: number;
  display_mode: number | null;
  display_connected_mode: number | null;
  display_timeout_s: number | null;
  cushion: number | null;
  abr_floor: number | null;
  np_settings: number | null;
  brightness: number | null;
  skipped_unknown: number;
  effects: { source_id: number; blob_hex: string }[];
  devices: { addr: string; name: string; mru_seq: number; ldac_quality: number; preset_source_id: number; bonded_on_source: boolean; codec_id: number }[];
}

const hex = (b: Uint8Array): string => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

/** The same projection core's `image_json` emits. */
function toGolden(img: BackupImage): Golden {
  return {
    wire_len: img.wireLen,
    crc32: img.headerCrc32,
    source_board: img.sourceBoardWire,
    source_local_addr: img.sourceLocalAddr,
    fw_build: img.fwBuild,
    display_mode: img.display?.mode ?? null,
    display_connected_mode: img.display?.connectedMode ?? null,
    display_timeout_s: img.display?.timeoutS ?? null,
    cushion: img.cushion,
    abr_floor: img.abrFloor,
    np_settings: img.npSettings,
    brightness: img.brightness,
    skipped_unknown: img.skippedUnknown,
    effects: img.effects.map((e) => ({ source_id: e.sourceId, blob_hex: hex(e.blob) })),
    devices: img.devices.map((d) => ({ addr: d.addr, name: d.name, mru_seq: d.mruSeq, ldac_quality: d.ldacQuality, preset_source_id: d.presetSourceId, bonded_on_source: d.bondedOnSource, codec_id: d.codecId })),
  };
}

describe("fixtures/backup vs proto/backup.ts", () => {
  it("found all fourteen fixtures", () => {
    expect(names).toHaveLength(14);
  });

  for (const name of names) {
    it(`${name}: decodes to the golden`, () => {
      const bytes = new Uint8Array(readFileSync(path.join(DIR, `${name}.bin`)));
      const golden = JSON.parse(readFileSync(path.join(DIR, `${name}.json`), "utf-8")) as Golden;
      expect(toGolden(decodeBackupImage(bytes))).toEqual(golden);
      // summary never throws and covers every device/effect
      const sum = summariseBackup(decodeBackupImage(bytes));
      expect(sum.devices).toHaveLength(golden.devices.length);
      expect(sum.effects).toHaveLength(golden.effects.length);
    });
  }

  it("old scope images migrate to one type per link state", () => {
    const load = (n: string) => decodeBackupImage(new Uint8Array(readFileSync(path.join(DIR, `${n}.bin`)))).display;
    // 6-byte key 6, Aurora + Connected-only scope: Dim while disconnected, Aurora connected.
    expect(load("backup-scope-connected-v6")).toEqual({ mode: 2, connectedMode: 3, timeoutS: 1800 });
    // 5-byte key 6, Aurora + Disconnected-only scope: Aurora, then Dim (not Black) connected.
    expect(load("backup-scope-disconnected-v5")).toEqual({ mode: 3, connectedMode: 2, timeoutS: 1800 });
    // The current image carries both types exactly.
    expect(load("backup-aurora")).toEqual({ mode: 3, connectedMode: 2, timeoutS: 1800 });
  });

  it("golden summary resolves names", () => {
    const bytes = new Uint8Array(readFileSync(path.join(DIR, "backup-golden.bin")));
    const sum = summariseBackup(decodeBackupImage(bytes));
    expect(sum.board).toBe("pimoroni_pico_plus2_w");
    expect(sum.effects.map((e) => e.name)).toEqual(["Warm", "Bright"]);
    expect(sum.devices.map((d) => [d.name, d.effect])).toEqual([
      ["XM5", null],
      ["Pixel Buds", "Warm"],
    ]);
  });

  it("rejects corruption", () => {
    const good = new Uint8Array(readFileSync(path.join(DIR, "backup-golden.bin")));
    const flip = good.slice();
    flip[40] ^= 1;
    expect(() => decodeBackupImage(flip)).toThrow(BackupDecodeError);
    expect(() => decodeBackupImage(good.slice(0, 100))).toThrow(/total_len|shorter/);
    const magic = good.slice();
    magic[0] = 0;
    expect(() => decodeBackupImage(magic)).toThrow(/not a backup/);
    expect(() => decodeBackupImage(new Uint8Array(5))).toThrow(BackupDecodeError);
  });

  it("crc32 is IEEE", () => {
    expect(crc32(new TextEncoder().encode("123456789"))).toBe(0xcbf43926);
    expect(boardFromWire(2)).toBe("pico_link_hw");
    expect(boardFromWire(9)).toBe("unknown");
  });
});

describe("backup key 9 (USB audio class)", () => {
  it("is read, summarised and not counted as unknown; older images have none", () => {
    const withClass = decodeBackupImage(new Uint8Array(readFileSync(path.join(DIR, "backup-usb-class.bin"))));
    expect(withClass.usbClass).toBe(1);
    expect(withClass.skippedUnknown).toBe(0);
    expect(summariseBackup(withClass).settings.usbClass).toBe(1);
    const older = decodeBackupImage(new Uint8Array(readFileSync(path.join(DIR, "backup-golden.bin"))));
    expect(older.usbClass).toBeNull();
    expect(summariseBackup(older).settings.usbClass).toBeUndefined();
  });

  it("skips a class value this build does not know (newer firmware) instead of failing", () => {
    const img = new Uint8Array(readFileSync(path.join(DIR, "backup-usb-class.bin")));
    for (const v of [0, 3, 5]) {
      const bad = img.slice();
      let at = -1;
      for (let i = 0; i + 2 < bad.length; i++) if (bad[i] === 9 && bad[i + 1] === 1 && bad[i + 2] === 1) at = i;
      expect(at).toBeGreaterThan(0);
      bad[at + 2] = v;
      bad.fill(0, 8, 12);
      new DataView(bad.buffer).setUint32(8, crc32(bad), true);
      const decoded = decodeBackupImage(bad);
      expect(decoded.usbClass).toBeNull();
      expect(decoded.skippedUnknown).toBe(1);
      expect(summariseBackup(decoded).settings.usbClass).toBeUndefined();
    }
  });
});
