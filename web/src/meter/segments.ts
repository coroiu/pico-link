// The web meter mirrors the device's Home meter (core/src/render/meter.rs):
// 32 segments of 1.5 dB from -48 dBFS to full scale, the top 3 red and the
// next 6 amber. The table is the device's, entry for entry.
export const METER_SEGMENT_COUNT = 32;

/** 32 entries, quietest first, each the minimum linear 0-255 level that lights that segment. */
export const METER_DBFS_THRESHOLDS: readonly number[] = [
  1, 1, 2, 2, 2, 3, 3, 4, 5, 6, 7, 8, 10, 11, 14, 16, 19, 23, 27, 32, 38, 45, 54, 64, 76, 90, 108, 128, 152, 181, 215, 255,
];

/** Maps a linear 0-255 level to a lit segment count (0..=32). */
export function levelToSegmentCount(level: number): number {
  let count = 0;
  for (const threshold of METER_DBFS_THRESHOLDS) {
    if (level >= threshold) count++;
  }
  return count;
}

export type MeterZone = "safe" | "warn" | "err";

/** Which zone segment `index` (0-based, quietest first) belongs to. Red = top 3, amber = next 6, safe = the rest. */
export function segmentZone(index: number): MeterZone {
  if (index >= METER_SEGMENT_COUNT - 3) return "err";
  if (index >= METER_SEGMENT_COUNT - 9) return "warn";
  return "safe";
}
