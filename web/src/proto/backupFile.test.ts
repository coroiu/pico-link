import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { MAX_IMAGE_B64_LEN, backupFileName, base64ToBytes, buildBackupFile, bytesToBase64, parseBackupFile, serializeBackupFile, sha256Hex } from "./backupFile";
import { FIXTURES_ROOT } from "../test/fixtures";

const golden = new Uint8Array(readFileSync(path.join(FIXTURES_ROOT, "backup", "backup-golden.bin")));
const NOW = new Date("2026-12-06T10:20:30.000Z");

describe("backup file envelope", () => {
  it("base64 round trips", () => {
    expect(base64ToBytes(bytesToBase64(golden))).toEqual(golden);
  });

  it("sha256 matches a known vector", async () => {
    expect(await sha256Hex(new TextEncoder().encode("abc"))).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  });

  it("build -> serialize -> parse round trips and names the file", async () => {
    const file = await buildBackupFile(golden, { firmware: "1.2.3", now: NOW });
    expect(file.contents.board).toBe("pimoroni_pico_plus2_w");
    expect(file.contents.effects).toEqual(["Warm", "Bright"]);
    expect(file.contents.devices.map((d) => d.name)).toEqual(["XM5", "Pixel Buds"]);
    expect(backupFileName(file)).toBe("pico-link-backup-pimoroni_pico_plus2_w-20261206.json");
    const text = serializeBackupFile(file);
    expect(text).toContain('"format": "pico-link-backup"');
    const loaded = await parseBackupFile(text);
    expect(loaded.ok).toBe(true);
    if (loaded.ok) {
      expect(loaded.imageBytes).toEqual(golden);
      expect(loaded.file.firmware).toBe("1.2.3");
      expect(loaded.summary.devices).toHaveLength(2);
    }
  });

  it("ignores a lying contents block and unknown envelope fields", async () => {
    const obj = JSON.parse(serializeBackupFile(await buildBackupFile(golden, { firmware: "x", now: NOW })));
    obj.contents = { board: "lies", devices: [], effects: ["nope"], settings: {} };
    obj.futureField = 1;
    const loaded = await parseBackupFile(JSON.stringify(obj));
    expect(loaded.ok && loaded.file.contents.effects).toEqual(["Warm", "Bright"]);
  });

  it("rejects: not json, wrong format, newer version, missing image, bad base64", async () => {
    const good = JSON.parse(serializeBackupFile(await buildBackupFile(golden, { firmware: "x", now: NOW })));
    const err = async (o: unknown) => {
      const r = await parseBackupFile(typeof o === "string" ? o : JSON.stringify(o));
      return r.ok ? null : r.error.kind;
    };
    expect(await err("nope{")).toBe("notBackup");
    expect(await err("[]")).toBe("notBackup");
    expect(await err({ ...good, format: "other" })).toBe("notBackup");
    expect(await err({ ...good, version: 2 })).toBe("unsupportedVersion");
    expect(await err({ ...good, image: undefined })).toBe("corrupt");
    expect(await err({ ...good, image: "!!!not base64" })).toBe("corrupt");
  });

  it("requires an integer version >= 1, and caps the image length before decoding", async () => {
    const good = JSON.parse(serializeBackupFile(await buildBackupFile(golden, { firmware: "x", now: NOW })));
    const err = async (o: unknown) => {
      const r = await parseBackupFile(JSON.stringify(o));
      return r.ok ? null : r.error.kind;
    };
    for (const v of [0, -1, 1.5, "1", null]) expect(await err({ ...good, version: v })).toBe("notBackup");
    expect(await err({ ...good, image: "A".repeat(MAX_IMAGE_B64_LEN + 1) })).toBe("corrupt");
    // At the cap it is still examined (and fails the sha, not the length cap).
    expect(await err({ ...good, image: "A".repeat(MAX_IMAGE_B64_LEN) })).toBe("shaMismatch");
  });

  it("rejects an edited image (sha) and a sha-consistent but undecodable image (crc)", async () => {
    const good = JSON.parse(serializeBackupFile(await buildBackupFile(golden, { firmware: "x", now: NOW })));
    const edited = golden.slice();
    edited[100] ^= 1;
    const shaBad = await parseBackupFile(JSON.stringify({ ...good, image: bytesToBase64(edited) }));
    expect(shaBad).toEqual({ ok: false, error: { kind: "shaMismatch" } });
    const crcBad = await parseBackupFile(JSON.stringify({ ...good, image: bytesToBase64(edited), sha256: await sha256Hex(edited) }));
    expect(crcBad).toEqual({ ok: false, error: { kind: "badImage", code: "badCrc" } });
    const truncated = await parseBackupFile(JSON.stringify({ ...good, image: bytesToBase64(golden.slice(0, 50)) }));
    expect(truncated).toEqual({ ok: false, error: { kind: "shaMismatch" } });
  });
});
