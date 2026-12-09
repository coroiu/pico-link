// The controller write sequence (bead pico-link-zj1c.16, design sec 3.2 step 6
// and sec 5): a region whose MD5 already matches is skipped (which is also what
// makes a resume cheap), the RP prechecks the app before ANY erase, and each
// written region is verified by MD5 and retried twice.
import { type ApprovedList, assertApproved } from "./approved";
import { type EspRomClient, flashBlock } from "./client";
import { APP_OFFSET, REGIONS, type SegmentKind } from "./image";
import { type Esp32Entry, type EspSegment, checkBaudPair } from "./manifest";

const SEGMENT_ATTEMPTS = 3;

export type EspPhase = "connecting" | "comparing" | "erasing" | "writing" | "verifying";
export interface EspProgress {
  phase: EspPhase;
  /** Bytes, over the segments that need writing (0/0 before that is known). */
  done: number;
  total: number;
  segment?: SegmentKind;
}

export class EspVerifyError extends Error {
  readonly segment: SegmentKind;
  constructor(segment: SegmentKind) {
    super(`The controller ${segment} did not verify after ${SEGMENT_ATTEMPTS} attempts.`);
    this.segment = segment;
  }
}

export interface FlashControllerOptions {
  /** The approved list; without a listed image nothing is written. Required. */
  approved: ApprovedList | undefined;
  /** HCI baud of the board firmware this controller goes with (checkBaudPair). */
  rpHciBaud: number | undefined;
  /** Write even when the MD5 already matches (first bench write, design sec 7). */
  force?: boolean;
  onProgress?: (p: EspProgress) => void;
}

export interface FlashControllerResult {
  written: SegmentKind[];
  skipped: SegmentKind[];
}

/**
 * `segments` must come from `checkRelease(entry, ...)`. Refuses, before the
 * link is touched, an unapproved image or a baud pair that does not match the
 * board firmware. Does not reset the ESP32.
 */
export async function flashController(client: EspRomClient, entry: Esp32Entry, segments: readonly EspSegment[], options: FlashControllerOptions): Promise<FlashControllerResult> {
  const progress = options.onProgress ?? (() => {});
  await assertApproved(segments, options.approved);
  checkBaudPair(options.rpHciBaud, entry);
  progress({ phase: "connecting", done: 0, total: 0 });
  await client.connect();

  const todo: { seg: EspSegment; kind: SegmentKind }[] = [];
  const skipped: SegmentKind[] = [];
  for (const { offset, kind } of REGIONS) {
    const seg = segments.find((s) => s.offset === offset);
    if (!seg) continue;
    progress({ phase: "comparing", done: 0, total: 0, segment: kind });
    if (!options.force && (await client.flashMd5(seg.offset, seg.size)) === seg.md5) skipped.push(kind);
    else todo.push({ seg, kind });
  }

  const app = todo.find((t) => t.seg.offset === APP_OFFSET);
  // A wrong app must be refused while the ESP32 is still untouched.
  if (app) await client.precheck(flashBlock(app.seg.data, 0));

  const total = todo.reduce((n, t) => n + t.seg.size, 0);
  let before = 0;
  for (const { seg, kind } of todo) {
    for (let attempt = 1; ; attempt++) {
      if (seg.offset === APP_OFFSET) await client.precheck(flashBlock(seg.data, 0));
      progress({ phase: "erasing", done: before, total, segment: kind });
      const blocks = await client.flashBegin(seg.offset, seg.size);
      // The ROM confirmed the erase: from here the chip may hold a partial image (EspController keys on this).
      progress({ phase: "writing", done: before, total, segment: kind });
      for (let seq = 0; seq < blocks; seq++) {
        const block = flashBlock(seg.data, seq);
        await client.flashData(block, seq);
        progress({ phase: "writing", done: before + Math.min(seg.size, (seq + 1) * block.length), total, segment: kind });
      }
      progress({ phase: "verifying", done: before + seg.size, total, segment: kind });
      if ((await client.flashMd5(seg.offset, seg.size)) === seg.md5) break;
      if (attempt >= SEGMENT_ATTEMPTS) throw new EspVerifyError(kind);
    }
    before += seg.size;
  }
  return { written: todo.map((t) => t.kind), skipped };
}
