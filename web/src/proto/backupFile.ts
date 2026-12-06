// The user-visible backup file: a readable JSON envelope around the
// core-owned binary image (design 4.4). Only `image` is ever uploaded;
// `contents` is informational and re-derived from the image on load, never
// trusted. `sha256` (WebCrypto) catches a hand-edited or truncated file
// before upload; core's crc32 catches transport corruption.
import { BackupDecodeError, decodeBackupImage, summariseBackup } from "./backup";
import type { BackupImage, BackupSummary } from "./backup";

export const BACKUP_FILE_FORMAT = "pico-link-backup";
export const BACKUP_FILE_VERSION = 1;
/** Longest base64 `image` accepted: 4 * ceil(4096 / 3) + 4 (the 4096 B restore cap, plus slack). */
export const MAX_IMAGE_B64_LEN = 4 * Math.ceil(4096 / 3) + 4;

export interface BackupFileContents {
  board: string;
  devices: { name: string; addr: string; effect: string | null }[];
  effects: string[];
  settings: BackupSummary["settings"];
}

export interface BackupFile {
  format: typeof BACKUP_FILE_FORMAT;
  version: number;
  /** ISO 8601. */
  created: string;
  /** GET_INFO version string of the exporting firmware. */
  firmware: string;
  contents: BackupFileContents;
  /** Base64 of the binary image. */
  image: string;
  /** Lower-case hex SHA-256 of the image bytes. */
  sha256: string;
}

export function bytesToBase64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

export function base64ToBytes(b64: string): Uint8Array {
  const s = atob(b64);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

export function contentsOf(summary: BackupSummary): BackupFileContents {
  return {
    board: summary.board,
    devices: summary.devices.map((d) => ({ name: d.name, addr: d.addr, effect: d.effect })),
    effects: summary.effects.map((e) => e.name),
    settings: summary.settings,
  };
}

/** Wraps a (device-produced) image. Throws `BackupDecodeError` if the image does not decode. */
export async function buildBackupFile(image: Uint8Array, meta: { firmware: string; now?: Date }): Promise<BackupFile> {
  const decoded = decodeBackupImage(image);
  return {
    format: BACKUP_FILE_FORMAT,
    version: BACKUP_FILE_VERSION,
    created: (meta.now ?? new Date()).toISOString(),
    firmware: meta.firmware,
    contents: contentsOf(summariseBackup(decoded)),
    image: bytesToBase64(image),
    sha256: await sha256Hex(image),
  };
}

export function serializeBackupFile(file: BackupFile): string {
  return `${JSON.stringify(file, null, 2)}\n`;
}

/** `pico-link-backup-<board>-<YYYYMMDD>.json` */
export function backupFileName(file: BackupFile): string {
  const date = file.created.slice(0, 10).replace(/-/g, "");
  return `pico-link-backup-${file.contents.board}-${date}.json`;
}

export type BackupFileError =
  /** Not JSON, or not a pico-link-backup envelope. */
  | { kind: "notBackup" }
  /** A newer envelope version than this page understands. */
  | { kind: "unsupportedVersion"; version: number }
  /** `image` missing / not base64. */
  | { kind: "corrupt" }
  /** sha256 does not match the image: edited or truncated. */
  | { kind: "shaMismatch" }
  /** The image itself does not decode (crc / framing / newer backup_proto). */
  | { kind: "badImage"; code: BackupDecodeError["code"] };

export type LoadedBackup = { ok: true; file: BackupFile; imageBytes: Uint8Array; image: BackupImage; summary: BackupSummary } | { ok: false; error: BackupFileError };

/** Parses + verifies a backup file's text. Unknown extra envelope fields are ignored. */
export async function parseBackupFile(text: string): Promise<LoadedBackup> {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return { ok: false, error: { kind: "notBackup" } };
  }
  if (typeof raw !== "object" || raw === null) return { ok: false, error: { kind: "notBackup" } };
  const o = raw as Record<string, unknown>;
  if (o.format !== BACKUP_FILE_FORMAT || typeof o.version !== "number" || !Number.isInteger(o.version) || o.version < 1) return { ok: false, error: { kind: "notBackup" } };
  if (o.version > BACKUP_FILE_VERSION) return { ok: false, error: { kind: "unsupportedVersion", version: o.version } };
  if (typeof o.image !== "string" || typeof o.sha256 !== "string") return { ok: false, error: { kind: "corrupt" } };
  // Cap before atob/sha256: a real image is at most BACKUP_MAX_LEN bytes (the
  // restore mailbox cap is the hard limit), so anything longer is not ours.
  if (o.image.length > MAX_IMAGE_B64_LEN) return { ok: false, error: { kind: "corrupt" } };

  let imageBytes: Uint8Array;
  try {
    imageBytes = base64ToBytes(o.image);
  } catch {
    return { ok: false, error: { kind: "corrupt" } };
  }
  if ((await sha256Hex(imageBytes)) !== o.sha256.toLowerCase()) return { ok: false, error: { kind: "shaMismatch" } };

  let image: BackupImage;
  try {
    image = decodeBackupImage(imageBytes);
  } catch (e) {
    if (e instanceof BackupDecodeError) return { ok: false, error: { kind: "badImage", code: e.code } };
    throw e;
  }
  const summary = summariseBackup(image);
  const file: BackupFile = {
    format: BACKUP_FILE_FORMAT,
    version: o.version,
    created: typeof o.created === "string" ? o.created : "",
    firmware: typeof o.firmware === "string" ? o.firmware : "",
    // Re-derived from the image: the file's own `contents` is never trusted.
    contents: contentsOf(summary),
    image: o.image,
    sha256: o.sha256,
  };
  return { ok: true, file, imageBytes, image, summary };
}
