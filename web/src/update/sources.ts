// Hosted firmware images (bead pico-link-zj1c.7, design sec 7). The Pages
// deploy copies the newest `v*` release's firmware-manifest.json and UF2s into
// `firmware/` beside the page (GitHub release assets send no CORS headers, so
// the browser cannot fetch them directly). tools/make-firmware-manifest.py
// writes the manifest.
import type { BoardId } from "./binaryInfo";
import { parseEsp32Entry, type Esp32Entry } from "./esp/manifest";

export const BOARD_LABELS: Record<BoardId, string> = {
  pimoroni_plus2w: "Pimoroni Pico Plus 2 W",
  pico_link_hw: "Pico Link board",
  pico2_w: "Raspberry Pi Pico 2 W",
};

export interface HostedImage {
  /** Bare file name, beside the manifest. */
  file: string;
  /** Lower-case hex sha256 of the .uf2. */
  sha256: string;
  size: number;
  version: string;
  /** HCI baud this RP image is built for (boards with an ESP32 only). */
  hciBaud?: number;
  /** ESP32 controller images of the same release. */
  esp32?: Esp32Entry;
}

/** One heading ("Added", "Fixed") of a release's notes. */
export interface ChangelogSection {
  title: string;
  items: string[];
}

/** User-facing notes for one release, from CHANGELOG.md (bead pico-link-isl3). */
export interface ChangelogEntry {
  /** Without a leading "v". */
  version: string;
  date?: string;
  sections: ChangelogSection[];
}

export interface FirmwareManifest {
  release: string;
  boards: Partial<Record<BoardId, HostedImage>>;
  /** Licence bundle beside the manifest; absent in older releases. */
  licenses?: string;
  /** Release notes, newest first; absent in manifests made before the changelog existed. */
  changelog?: ChangelogEntry[];
}

/** Relative to the site base path, so it works from any subpath. */
export const FIRMWARE_DIR = `${import.meta.env.BASE_URL}firmware/`;
export const MANIFEST_NAME = "firmware-manifest.json";
const DOWNLOAD_TIMEOUT_MS = 120_000;

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;

function parseImage(v: unknown): HostedImage | null {
  if (!isRecord(v)) return null;
  const { file, sha256, size, version } = v;
  if (typeof file !== "string" || !/^[A-Za-z0-9_-][A-Za-z0-9._-]*\.uf2$/.test(file)) return null;
  if (typeof sha256 !== "string" || !/^[0-9a-f]{64}$/i.test(sha256)) return null;
  if (typeof size !== "number" || !Number.isInteger(size) || size <= 0) return null;
  if (typeof version !== "string" || version === "") return null;
  const hciBaud = typeof v.hci_baud === "number" ? v.hci_baud : undefined;
  const esp32 = parseEsp32Entry(v.esp32);
  return { file, sha256: sha256.toLowerCase(), size, version, ...(hciBaud ? { hciBaud } : {}), ...(esp32 ? { esp32 } : {}) };
}

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && x.trim() !== "") : []);

/** Tolerant: anything malformed is dropped, never thrown on. */
export function parseChangelog(v: unknown): ChangelogEntry[] {
  if (!Array.isArray(v)) return [];
  const out: ChangelogEntry[] = [];
  for (const e of v) {
    if (!isRecord(e) || typeof e.version !== "string" || parseVersion(e.version) === null || !Array.isArray(e.sections)) continue;
    const sections: ChangelogSection[] = [];
    for (const s of e.sections) {
      if (!isRecord(s) || typeof s.title !== "string") continue;
      const items = strings(s.items);
      if (items.length > 0) sections.push({ title: s.title, items });
    }
    if (sections.length === 0) continue;
    out.push({ version: e.version.replace(/^v/, ""), ...(typeof e.date === "string" ? { date: e.date } : {}), sections });
  }
  return out;
}

function parseVersion(v: string): [number, number, number] | null {
  const m = /^v?(\d+)\.(\d+)\.(\d+)/.exec(v.trim());
  return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : null;
}

function compareVersions(a: [number, number, number], b: [number, number, number]): number {
  return a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
}

/**
 * The notes for every release after `installed` up to and including `target`, newest first.
 * An installed version that is not a release number ("dev", unknown) gets only the target's notes.
 */
export function changelogBetween(changelog: ChangelogEntry[] | undefined, installed: string | null, target: string): ChangelogEntry[] {
  const to = parseVersion(target);
  if (!changelog || !to) return [];
  const from = installed === null ? null : parseVersion(installed);
  return changelog
    .filter((e) => {
      const v = parseVersion(e.version);
      if (!v || compareVersions(v, to) > 0) return false;
      return from === null ? compareVersions(v, to) === 0 : compareVersions(v, from) > 0;
    })
    .sort((a, b) => compareVersions(parseVersion(b.version)!, parseVersion(a.version)!));
}

/** Null if it is not a manifest; a malformed board entry is dropped. */
export function parseManifest(json: unknown): FirmwareManifest | null {
  if (!isRecord(json) || typeof json.release !== "string" || !isRecord(json.boards)) return null;
  const boards: FirmwareManifest["boards"] = {};
  for (const id of Object.keys(BOARD_LABELS) as BoardId[]) {
    const img = parseImage(json.boards[id]);
    if (img) boards[id] = img;
  }
  const { licenses } = json;
  const named = typeof licenses === "string" && /^[A-Za-z0-9_-][A-Za-z0-9._-]*\.txt$/.test(licenses);
  const changelog = parseChangelog(json.changelog);
  return { release: json.release, boards, ...(named ? { licenses } : {}), ...(changelog.length > 0 ? { changelog } : {}) };
}

// "no-cache" = revalidate: file names repeat across releases.
const request = (): RequestInit => ({ cache: "no-cache", signal: AbortSignal.timeout(DOWNLOAD_TIMEOUT_MS) });

/** Never throws: no manifest just means "choose a file". */
export async function fetchManifest(fetchFn: typeof fetch = fetch): Promise<FirmwareManifest | null> {
  try {
    const res = await fetchFn(FIRMWARE_DIR + MANIFEST_NAME, request());
    return res.ok ? parseManifest(await res.json()) : null;
  } catch {
    return null;
  }
}

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const copy = new Uint8Array(bytes.length);
  copy.set(bytes);
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", copy));
  return Array.from(d, (b) => b.toString(16).padStart(2, "0")).join("");
}

export class ImageFetchError extends Error {}

/** Fetches a hosted image and refuses it unless its size and sha256 match. */
export async function fetchHostedImage(img: HostedImage, fetchFn: typeof fetch = fetch): Promise<Uint8Array> {
  let bytes: Uint8Array;
  try {
    const res = await fetchFn(FIRMWARE_DIR + img.file, request());
    if (!res.ok) throw new ImageFetchError(`Download failed (${res.status}).`);
    bytes = new Uint8Array(await res.arrayBuffer());
  } catch (e) {
    throw e instanceof ImageFetchError ? e : new ImageFetchError(`Download failed: ${String(e)}`);
  }
  if (bytes.length !== img.size || (await sha256Hex(bytes)) !== img.sha256) {
    throw new ImageFetchError("Downloaded image failed its checksum and was discarded. Reload the page and try again.");
  }
  return bytes;
}
