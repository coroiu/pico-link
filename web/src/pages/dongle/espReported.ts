// What the board itself reports about its Bluetooth controller (GET_INFO v8 esp_state / esp_version; bead pico-link-l9py.4).
import { INFO_FEATURE_ESP_UPDATER } from "../../proto/info";
import type { DeviceInfo } from "../../proto/info";

/** Longest version text shown; the wire carries at most 31 bytes. */
const MAX_SHOWN = 31;

/** Cuts at the first NUL, keeps printable ASCII only, trims. Never returns control characters or markup-like bytes outside ASCII. */
export function sanitizeEspVersion(raw: string): string {
  const nul = raw.indexOf("\0");
  const head = nul === -1 ? raw : raw.slice(0, nul);
  // eslint-disable-next-line no-control-regex
  return head.replace(/[^\x20-\x7e]/g, "").trim().slice(0, MAX_SHOWN);
}

export type EspReported =
  /** Nothing to show: old firmware, no ESP32 on this board, or no updater feature. */
  | { kind: "hidden" }
  /** The firmware is still reading the chip's boot log. */
  | { kind: "pending" }
  | { kind: "version"; version: string }
  /** The board did not report a usable version. */
  | { kind: "unreported" };

/**
 * `settledPending`: GET_INFO was re-read once after state 1 and still said 1, so the pending line gives way to
 * the plain "not reported" line.
 */
export function espReported(info: DeviceInfo | null | undefined, settledPending = false): EspReported {
  if (!info || !info.esp) return { kind: "hidden" };
  if (((info.features ?? 0) & INFO_FEATURE_ESP_UPDATER) === 0) return { kind: "hidden" };
  const { state, version } = info.esp;
  if (state === 0) return { kind: "hidden" };
  if (state === 1) return settledPending ? { kind: "unreported" } : { kind: "pending" };
  if (state === 2) {
    const v = sanitizeEspVersion(version);
    return v === "" ? { kind: "unreported" } : { kind: "version", version: v };
  }
  return { kind: "unreported" };
}

/** The version to compare with the manifest's `esp32.version`, or undefined unless the board reported a valid one. */
export function reportedEspVersion(info: DeviceInfo | null | undefined): string | undefined {
  const r = espReported(info);
  return r.kind === "version" ? r.version : undefined;
}
