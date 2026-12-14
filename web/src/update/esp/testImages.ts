// Synthetic controller images and manifest entry for tests.
import { sha256Hex } from "../sources";
import { APP_DESC_OFFSET, APP_OFFSET, BOOTLOADER_OFFSET, PARTITION_TABLE_OFFSET, PROJECT_NAME } from "./image";
import { md5Hex } from "./md5";
import { checksum } from "./protocol";

/** One-segment ESP image with a valid checksum and appended SHA-256. */
export async function makeImage(body: Uint8Array, chipId = 0): Promise<Uint8Array> {
  const end = 32 + body.length;
  const hashed = end + 16 - (end % 16);
  const out = new Uint8Array(hashed + 32);
  const v = new DataView(out.buffer);
  out[0] = 0xe9;
  out[1] = 1;
  v.setUint16(12, chipId, true);
  out[23] = 1;
  v.setUint32(28, body.length, true);
  out.set(body, 32);
  out[hashed - 1] = checksum(body);
  const digest = await sha256Hex(out.subarray(0, hashed));
  out.set(
    digest.match(/../g)!.map((h) => parseInt(h, 16)),
    hashed,
  );
  return out;
}

export async function makeApp(version = "pl-ctrl 1.1.0 b3000000 sco1", project = PROJECT_NAME, size = 5000, chipId = 0): Promise<Uint8Array> {
  const body = Uint8Array.from({ length: size }, (_, i) => i & 0xff);
  const desc = body.subarray(APP_DESC_OFFSET - 32, APP_DESC_OFFSET - 32 + 256);
  desc.fill(0);
  new DataView(body.buffer).setUint32(0, 0xabcd5432, true);
  desc.set(new TextEncoder().encode(version), 16);
  desc.set(new TextEncoder().encode(project), 48);
  desc.set(new TextEncoder().encode("v5.4"), 112);
  return makeImage(body, chipId);
}

export function makeTable(appPartitionSize = 0x100000): Uint8Array {
  const out = new Uint8Array(0xc00).fill(0xff);
  const v = new DataView(out.buffer);
  out.fill(0, 0, 32);
  v.setUint16(0, 0x50aa, true);
  out[2] = 0; // app
  v.setUint32(4, APP_OFFSET, true);
  v.setUint32(8, appPartitionSize, true);
  return out;
}

export async function makeRelease(app?: Uint8Array) {
  const files = [await makeImage(new Uint8Array(3000).fill(0x42)), makeTable(), app ?? (await makeApp())];
  const offsets = [BOOTLOADER_OFFSET, PARTITION_TABLE_OFFSET, APP_OFFSET];
  const segments = await Promise.all(
    files.map(async (data, i) => ({ offset: offsets[i], file: `s${i}.bin`, size: data.length, sha256: await sha256Hex(data), md5: md5Hex(data) })),
  );
  const json = { version: "pl-ctrl 1.1.0 b3000000 sco1", hci_baud: 3_000_000, sco: 1, idf: "v5.4", segments };
  return { files, json };
}

/** An approved list (sha256sum format) naming these segments, as the deployed esp32-approved.sha256 would. */
export async function approvedText(segments: readonly { data: Uint8Array; file: string }[]): Promise<string> {
  return (await Promise.all(segments.map(async (s) => `${await sha256Hex(s.data)}  ${s.file}`))).join("\n") + "\n";
}
