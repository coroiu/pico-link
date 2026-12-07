// The flash sequence (bead pico-link-zj1c.1, design sec 5): erase sector 0
// FIRST (so a half-written image has no valid IMAGE_DEF and the bootrom
// re-enters BOOTSEL by itself), erase the rest, write sectors 1..n, verify
// them, write sector 0 LAST, verify it, then reboot. Verification failure
// aborts BEFORE sector 0 is written whenever the mismatch is in the body, and
// never reboots on any mismatch.
import { FLASH_BASE, FLASH_SECTOR } from "./guard";
import { boardFromName, readBoardName } from "./binaryInfo";
import type { BoardId } from "./binaryInfo";
import type { PicobootClient } from "./picoboot";
import type { Uf2Image } from "./uf2";

export const MAX_IMAGE_BYTES = 0x400000;

export type UpdatePhase = "preparing" | "erasing" | "writing" | "verifying" | "finalizing" | "rebooting";
export interface UpdateProgress {
  phase: UpdatePhase;
  done: number;
  total: number;
}

export class UpdateError extends Error {
  readonly kind: "image" | "board" | "verify";
  /** True once sector 0 has been written: the board holds a complete image. */
  readonly sector0Written: boolean;
  constructor(message: string, kind: "image" | "board" | "verify", sector0Written: boolean) {
    super(message);
    this.kind = kind;
    this.sector0Written = sector0Written;
  }
}

/** Pads to whole sectors with erased-flash bytes; validates base and size. */
export function prepareImage(image: Uf2Image): Uint8Array {
  if (image.base !== FLASH_BASE) {
    throw new UpdateError(`Image starts at 0x${image.base.toString(16)}, not 0x${FLASH_BASE.toString(16)}.`, "image", false);
  }
  if (image.data.length > MAX_IMAGE_BYTES) throw new UpdateError("Image is larger than the 4 MB app region.", "image", false);
  const padded = new Uint8Array(Math.ceil(image.data.length / FLASH_SECTOR) * FLASH_SECTOR).fill(0xff);
  padded.set(image.data);
  return padded;
}

/** Board name from the image currently on the board, or null (blank / legacy / unparsable). */
export async function identifyInstalledBoard(client: PicobootClient): Promise<{ name: string | null; board: BoardId | null }> {
  const name = await readBoardName((a, l) => client.read(a, l));
  return { name, board: boardFromName(name) };
}

function equal(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

const PROGRESS_STEP = 64 * 1024;

export async function applyImage(client: PicobootClient, image: Uf2Image, expectedBoard: BoardId, onProgress: (p: UpdateProgress) => void = () => {}): Promise<void> {
  const data = prepareImage(image);
  const total = data.length;
  onProgress({ phase: "preparing", done: 0, total });
  await client.begin();
  await client.exclusiveAccess();

  const installed = await identifyInstalledBoard(client);
  if (installed.board !== null && installed.board !== expectedBoard) {
    throw new UpdateError(`This image is for a different board than the one connected (${installed.name ?? "unknown"}).`, "board", false);
  }

  // Erase: sector 0 first, then the remainder.
  onProgress({ phase: "erasing", done: 0, total });
  await client.flashErase(FLASH_BASE, FLASH_SECTOR);
  if (total > FLASH_SECTOR) await client.flashErase(FLASH_BASE + FLASH_SECTOR, total - FLASH_SECTOR);
  onProgress({ phase: "erasing", done: total, total });

  // Write body (sectors 1..n).
  for (let off = FLASH_SECTOR; off < total; off += PROGRESS_STEP) {
    const n = Math.min(PROGRESS_STEP, total - off);
    await client.flashWrite(FLASH_BASE + off, data.subarray(off, off + n));
    onProgress({ phase: "writing", done: off + n, total });
  }

  // Verify body before committing sector 0.
  if (total > FLASH_SECTOR) {
    for (let off = FLASH_SECTOR; off < total; off += PROGRESS_STEP) {
      const n = Math.min(PROGRESS_STEP, total - off);
      const back = await client.read(FLASH_BASE + off, n);
      if (!equal(back, data.subarray(off, off + n))) {
        throw new UpdateError(`Verification failed near 0x${(FLASH_BASE + off).toString(16)}. The new image was not activated.`, "verify", false);
      }
      onProgress({ phase: "verifying", done: off + n, total });
    }
  }

  // Commit: sector 0 last, then verify it.
  onProgress({ phase: "finalizing", done: 0, total: 1 });
  await client.flashWrite(FLASH_BASE, data.subarray(0, FLASH_SECTOR));
  const head = await client.read(FLASH_BASE, FLASH_SECTOR);
  if (!equal(head, data.subarray(0, FLASH_SECTOR))) {
    throw new UpdateError("Verification of the first sector failed. The board was not restarted.", "verify", true);
  }
  onProgress({ phase: "finalizing", done: 1, total: 1 });

  onProgress({ phase: "rebooting", done: 0, total: 1 });
  await client.rebootToFlash();
  onProgress({ phase: "rebooting", done: 1, total: 1 });
}
