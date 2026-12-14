// The approved-controller gate (bead pico-link-zj1c.18). An ESP32 image may be
// written only if every segment's (sha256, file) pair is listed in
// firmware/esp32-controller/approved.sha256, i.e. it passed a hardware check.
// The list is deployed beside the manifest by tools/fetch-firmware-release.py
// (together with the segment files, and only for an approved release); this is
// the second, independent check on the page.
import { sha256Hex } from "../sources";
import { EspImageError } from "./image";
import type { EspSegment } from "./manifest";

export const APPROVED_NAME = "esp32-approved.sha256";

/** The deployed list does not exist (HTTP 404): the release simply does not offer a controller. Anything else is transient. */
export class ApprovedMissingError extends Error {}

/** Set of `${sha256} ${file}`. */
export type ApprovedList = ReadonlySet<string>;

/** `sha256sum` format; `#` comments and blank lines are skipped, a `*` binary marker is tolerated. */
export function parseApproved(text: string): ApprovedList {
  const out = new Set<string>();
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) continue;
    const m = /^([0-9a-fA-F]{64})\s+\*?(\S+)$/.exec(line);
    if (m) out.add(`${m[1].toLowerCase()} ${m[2]}`);
  }
  return out;
}

/**
 * Throws unless EVERY segment is listed. The hash is taken over the bytes about
 * to be written, not over the manifest's claim.
 */
export async function assertApproved(segments: readonly EspSegment[], approved: ApprovedList | undefined): Promise<void> {
  if (!approved || approved.size === 0) throw new EspImageError("No approved controller list is available, so the controller will not be written.");
  if (segments.length === 0) throw new EspImageError("There is nothing to write.");
  for (const s of segments) {
    if (!approved.has(`${await sha256Hex(s.data)} ${s.file}`)) {
      throw new EspImageError(`${s.file} has not passed a hardware check, so the controller will not be written.`);
    }
  }
}
