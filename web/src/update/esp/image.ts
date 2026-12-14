// Offline checks of the three ESP32 images, run before anything is erased
// (bead pico-link-zj1c.16, design sec 3.2 step 5, 4 and 5). Layouts are those
// of ESP-IDF v5.4 (Apache-2.0): esp_app_format.h, esp_app_desc.h and
// esp_flash_partitions.h.
import { sha256Hex } from "../sources";
import { checksum } from "./protocol";

export const BOOTLOADER_OFFSET = 0x1000;
export const PARTITION_TABLE_OFFSET = 0x8000;
export const APP_OFFSET = 0x10000;

export type SegmentKind = "bootloader" | "partition table" | "app";

/** The only places a segment may go, in the order they are written. Mirrors the RP's FLASH_BEGIN check. */
export const REGIONS: readonly { offset: number; maxSize: number; kind: SegmentKind }[] = [
  { offset: BOOTLOADER_OFFSET, maxSize: PARTITION_TABLE_OFFSET - BOOTLOADER_OFFSET, kind: "bootloader" },
  { offset: PARTITION_TABLE_OFFSET, maxSize: 0xc00, kind: "partition table" },
  { offset: APP_OFFSET, maxSize: 0x100000, kind: "app" },
];

const IMAGE_MAGIC = 0xe9;
const CHIP_ID_ESP32 = 0;
const HEADER_LEN = 24;
const MAX_SEGMENTS = 16;
/** Image header (24) plus the first segment header (8). */
export const APP_DESC_OFFSET = 32;
export const APP_DESC_LEN = 256;
const APP_DESC_MAGIC = 0xabcd5432;
export const PROJECT_NAME = "controller_hci_uart";

export class EspImageError extends Error {}

const view = (b: Uint8Array): DataView => new DataView(b.buffer, b.byteOffset, b.byteLength);

function cString(bytes: Uint8Array): string {
  const nul = bytes.indexOf(0);
  return new TextDecoder().decode(nul < 0 ? bytes : bytes.subarray(0, nul));
}

/** Magic, chip, segment table, XOR checksum and the appended SHA-256. */
export async function checkImage(data: Uint8Array, what: string): Promise<void> {
  const fail = (why: string): never => {
    throw new EspImageError(`The ${what} image ${why}.`);
  };
  if (data.length < HEADER_LEN || data[0] !== IMAGE_MAGIC) fail("is not an ESP image");
  const v = view(data);
  if (v.getUint16(12, true) !== CHIP_ID_ESP32) fail("is built for a different chip");
  const count = data[1];
  if (count < 1 || count > MAX_SEGMENTS) fail("has a bad segment count");
  let at = HEADER_LEN;
  let sum: number | undefined;
  for (let i = 0; i < count; i++) {
    if (at + 8 > data.length) fail("is truncated");
    const len = v.getUint32(at + 4, true);
    at += 8;
    if (len > data.length - at) fail("is truncated");
    sum = checksum(data.subarray(at, at + len), sum);
    at += len;
  }
  // The checksum is the last byte of the next 16-byte boundary.
  const end = at + 16 - (at % 16);
  if (end > data.length) fail("is truncated");
  if (data[end - 1] !== sum) fail("fails its checksum");
  if (data[23] !== 1) fail("carries no SHA-256");
  if (data.length !== end + 32) fail("has the wrong length");
  const stored = Array.from(data.subarray(end), (b) => b.toString(16).padStart(2, "0")).join("");
  if ((await sha256Hex(data.subarray(0, end))) !== stored) fail("fails its SHA-256");
}

export interface AppDesc {
  version: string;
  projectName: string;
  idfVersion: string;
}

/** Parses `esp_app_desc_t` (256 bytes, at image offset 32), or null. */
export function parseAppDesc(desc: Uint8Array): AppDesc | null {
  if (desc.length < APP_DESC_LEN || view(desc).getUint32(0, true) !== APP_DESC_MAGIC) return null;
  return {
    version: cString(desc.subarray(16, 48)),
    projectName: cString(desc.subarray(48, 80)),
    idfVersion: cString(desc.subarray(112, 144)),
  };
}

export interface ControllerVersion {
  semver: string;
  hciBaud: number;
  /** Max synchronous connections with the HCI data path; 0 = no SCO. */
  sco: number;
}

/** `pl-ctrl 1.1.0 b3000000 sco1` (design sec 4), or null. */
export function parseControllerVersion(version: string): ControllerVersion | null {
  const m = /^pl-ctrl (\d+\.\d+\.\d+) b(\d+) sco(\d+)$/.exec(version);
  return m ? { semver: m[1], hciBaud: Number(m[2]), sco: Number(m[3]) } : null;
}

/** The app must be our controller; returns its version token. */
export function checkAppIdentity(app: Uint8Array): ControllerVersion & { version: string } {
  const desc = parseAppDesc(app.subarray(APP_DESC_OFFSET, APP_DESC_OFFSET + APP_DESC_LEN));
  if (!desc) throw new EspImageError("The app image has no application description.");
  if (desc.projectName !== PROJECT_NAME) throw new EspImageError(`The app image is a different project (${desc.projectName}).`);
  const version = parseControllerVersion(desc.version);
  if (!version) throw new EspImageError(`The app image has no Pico Link version (${desc.version}).`);
  return { ...version, version: desc.version };
}

/** The table must put an app partition at 0x10000 that holds `appSize` bytes. */
export function checkPartitionTable(table: Uint8Array, appSize: number): void {
  const v = view(table);
  for (let at = 0; at + 32 <= table.length; at += 32) {
    if (v.getUint16(at, true) !== 0x50aa) break; // MD5 row (0xebeb) or erased space ends the entries
    const type = table[at + 2];
    if (type === 0 && v.getUint32(at + 4, true) === APP_OFFSET) {
      if (v.getUint32(at + 8, true) < appSize) throw new EspImageError("The app does not fit its partition.");
      return;
    }
  }
  throw new EspImageError("The partition table has no app partition at 0x10000.");
}
