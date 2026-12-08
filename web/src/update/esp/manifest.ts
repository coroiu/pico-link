// The `esp32` entry of firmware-manifest.json (bead pico-link-zj1c.16, design
// sec 6; written by tools/make-firmware-manifest.py from ESP-1) and the checks
// that tie the downloaded files to it.
import { fetchHostedImage, sha256Hex } from "../sources";
import { APP_OFFSET, BOOTLOADER_OFFSET, EspImageError, PARTITION_TABLE_OFFSET, REGIONS, checkAppIdentity, checkImage, checkPartitionTable } from "./image";
import { md5Hex } from "./md5";

export interface EspSegmentEntry {
  offset: number;
  /** Bare file name, beside the manifest. */
  file: string;
  size: number;
  sha256: string;
  md5: string;
}

export interface Esp32Entry {
  version: string;
  hciBaud: number;
  /** Max synchronous connections; 0 = no SCO. */
  sco: number;
  idf: string;
  /** All three, in write order. */
  segments: EspSegmentEntry[];
}

export interface EspSegment extends EspSegmentEntry {
  data: Uint8Array;
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;
const isCount = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0;

function parseSegment(v: unknown): EspSegmentEntry | null {
  if (!isRecord(v)) return null;
  const { offset, file, size, sha256, md5 } = v;
  const region = REGIONS.find((r) => r.offset === offset);
  if (!region) return null;
  if (typeof file !== "string" || !/^[A-Za-z0-9_-][A-Za-z0-9._-]*\.bin$/.test(file)) return null;
  if (!isCount(size) || size === 0 || size > region.maxSize) return null;
  if (typeof sha256 !== "string" || !/^[0-9a-f]{64}$/i.test(sha256)) return null;
  if (typeof md5 !== "string" || !/^[0-9a-f]{32}$/i.test(md5)) return null;
  return { offset: region.offset, file, size, sha256: sha256.toLowerCase(), md5: md5.toLowerCase() };
}

/** Null unless complete: exactly one valid segment per region. */
export function parseEsp32Entry(v: unknown): Esp32Entry | null {
  if (!isRecord(v) || !Array.isArray(v.segments)) return null;
  const { version, hci_baud, idf } = v;
  const sco = typeof v.sco === "boolean" ? Number(v.sco) : v.sco;
  if (typeof version !== "string" || version === "" || typeof idf !== "string") return null;
  if (!isCount(hci_baud) || hci_baud === 0 || !isCount(sco)) return null;
  if (v.segments.length !== REGIONS.length) return null;
  const parsed = v.segments.map(parseSegment);
  const segments: EspSegmentEntry[] = [];
  for (const r of REGIONS) {
    const s = parsed.find((p) => p?.offset === r.offset);
    if (!s) return null;
    segments.push(s);
  }
  return { version, hciBaud: hci_baud, sco, idf, segments };
}

/** The RP and ESP32 images of a release must agree on the HCI baud rate. */
export function checkBaudPair(rpHciBaud: number | undefined, esp: Esp32Entry): void {
  if (rpHciBaud === undefined) throw new EspImageError("The release does not say which baud rate the board firmware uses.");
  if (rpHciBaud !== esp.hciBaud) {
    throw new EspImageError(`Board firmware (${rpHciBaud} baud) and controller (${esp.hciBaud} baud) do not match.`);
  }
}

/**
 * Everything that can be checked without the board: size, sha256, md5, image
 * structure, that the app is our controller and matches the manifest, and that
 * the partition table holds it. Throws `EspImageError`.
 */
export async function checkRelease(entry: Esp32Entry, files: readonly Uint8Array[]): Promise<EspSegment[]> {
  if (files.length !== entry.segments.length) throw new EspImageError("The controller update is incomplete.");
  const segments: EspSegment[] = [];
  for (const [i, s] of entry.segments.entries()) {
    const data = files[i];
    if (data.length !== s.size || (await sha256Hex(data)) !== s.sha256 || md5Hex(data) !== s.md5) {
      throw new EspImageError(`${s.file} does not match the release manifest.`);
    }
    segments.push({ ...s, data });
  }
  const at = (offset: number): Uint8Array => {
    const s = segments.find((x) => x.offset === offset);
    if (!s) throw new EspImageError("The controller update is incomplete.");
    return s.data;
  };
  const app = at(APP_OFFSET);
  await checkImage(at(BOOTLOADER_OFFSET), "bootloader");
  await checkImage(app, "app");
  const id = checkAppIdentity(app);
  if (id.hciBaud !== entry.hciBaud || id.sco !== entry.sco || (entry.version !== id.version && entry.version !== id.semver)) {
    throw new EspImageError(`The app image (${id.version}) is not the version the manifest names.`);
  }
  checkPartitionTable(at(PARTITION_TABLE_OFFSET), app.length);
  return segments;
}

/** Downloads (same size and sha256 rule as the UF2s) and checks the three files. */
export async function fetchRelease(entry: Esp32Entry, fetchFn: typeof fetch = fetch): Promise<EspSegment[]> {
  const files = await Promise.all(entry.segments.map((s) => fetchHostedImage({ ...s, version: entry.version }, fetchFn)));
  return checkRelease(entry, files);
}
