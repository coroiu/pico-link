// The flash sequence (bead pico-link-zj1c.1, design sec 5): erase sector 0
// FIRST (so a half-written image has no valid IMAGE_DEF and the bootrom
// re-enters BOOTSEL by itself), erase the rest, write sectors 1..n, verify
// them, write sector 0 LAST, verify it, then reboot. Verification failure
// aborts BEFORE sector 0 is written whenever the mismatch is in the body, and
// never reboots on any mismatch.
import { FLASH_BASE, FLASH_SECTOR } from "./guard";
import { boardFromName, readBoardName } from "./binaryInfo";
import { chipFromNumGpios, fitsChip } from "./chip";
import type { ChipPackage } from "./chip";
import type { BoardId } from "./binaryInfo";
import { OTP_ROW_NUM_GPIOS } from "./picoboot";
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
  readonly kind: "image" | "board" | "verify" | "confirm" | "chip";
  /** True once sector 0 has been written: the board holds a complete image. */
  readonly sector0Written: boolean;
  constructor(message: string, kind: UpdateError["kind"], sector0Written: boolean) {
    super(message);
    this.kind = kind;
    this.sector0Written = sector0Written;
  }
}

/** The image and the chip do not go together: nothing was written, and the user decides (see `ApplyOptions.chipChoice`). */
export class ChipMismatchError extends UpdateError {
  readonly chip: ChipPackage;
  /** What was about to be written. */
  readonly board: BoardId;
  readonly installed: BoardId | null;
  constructor(chip: ChipPackage, board: BoardId, installed: BoardId | null) {
    super("The firmware does not match the chip on this board.", "chip", false);
    this.chip = chip;
    this.board = board;
    this.installed = installed;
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

/** Board named by the image's own binary-info, or null. Reads the parsed UF2 bytes, not the board. */
export async function identifyImageBoard(image: Uf2Image): Promise<{ name: string | null; board: BoardId | null }> {
  const name = await readBoardName(async (a, l) => {
    const off = a - image.base;
    if (off < 0 || off + l > image.data.length) {
      // Reads past the image end are erased flash on a real board; mirror that for
      // short reads of a string near the end, but fail for anything wholly outside.
      if (off < 0 || off >= image.data.length) throw new Error("outside image");
      const out = new Uint8Array(l).fill(0xff);
      out.set(image.data.subarray(off));
      return out;
    }
    return image.data.subarray(off, off + l);
  });
  return { name, board: boardFromName(name) };
}

/** Image-vs-selection check; run before the board is ever rebooted into BOOTSEL. */
export async function assertImageMatchesSelection(image: Uf2Image, selected: BoardId): Promise<void> {
  const img = await identifyImageBoard(image);
  if (img.board !== null && img.board !== selected) {
    throw new UpdateError(`This file is built for a different board (${img.name ?? "unknown"}) than the one selected.`, "board", false);
  }
}

/** Board name from the image currently on the board, or null (blank / legacy / unparsable). */
export async function identifyInstalledBoard(client: PicobootClient): Promise<{ name: string | null; board: BoardId | null }> {
  const name = await readBoardName((a, l) => client.read(a, l));
  return { name, board: boardFromName(name) };
}

/**
 * The chip package, or null when it cannot be read (the flash then goes on exactly as without this check).
 * A refused command leaves the endpoints halted, so the interface is reset again before returning.
 */
export async function readChipPackage(client: PicobootClient): Promise<ChipPackage | null> {
  try {
    return chipFromNumGpios((await client.readOtpRow(OTP_ROW_NUM_GPIOS)) & 0xff);
  } catch {
    await client.begin();
    return null;
  }
}

function equal(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

const PROGRESS_STEP = 64 * 1024;

export interface ApplyOptions {
  /** The user confirmed installing onto a board whose current firmware could not be identified. */
  confirmUnknownInstalled?: boolean;
  /**
   * The board the user picked after being told it does not match the chip (to keep it anyway, or to switch to the
   * one that does). It never lifts any other check.
   */
  chipChoice?: BoardId;
}

/** Writes a known image for a known board. */
export async function applyImage(
  client: PicobootClient,
  image: Uf2Image,
  expectedBoard: BoardId,
  onProgress: (p: UpdateProgress) => void = () => {},
  options: ApplyOptions = {},
): Promise<void> {
  prepareImage(image);
  await assertImageMatchesSelection(image, expectedBoard);
  await applyPicked(client, () => ({ image, board: expectedBoard }), onProgress, options);
}

/** Chooses what to write once the installed board (null = unidentified) and the chip are known. May throw `UpdateError`. */
export type ImagePicker = (installed: BoardId | null, chip: ChipPackage | null) => { image: Uf2Image; board: BoardId };

/** Reads the chip and the installed board, asks `pick`, checks the answer, and only then erases. */
export async function applyPicked(
  client: PicobootClient,
  pick: ImagePicker,
  onProgress: (p: UpdateProgress) => void = () => {},
  options: ApplyOptions = {},
): Promise<void> {
  onProgress({ phase: "preparing", done: 0, total: 1 });
  await client.begin();
  const chip = await readChipPackage(client);
  await client.exclusiveAccess();
  await client.exitXip();

  const installed = await identifyInstalledBoard(client);
  const { image, board } = pick(installed.board, chip);
  const data = prepareImage(image);
  await assertImageMatchesSelection(image, board);
  const total = data.length;
  const targetFits = chip === null || fitsChip(board, chip);
  // The one way past "different board": the installed firmware is the one that is wrong for this chip, the new
  // one fits it, and the user chose it.
  const correcting = chip !== null && installed.board !== null && !fitsChip(installed.board, chip) && targetFits;
  const switching = installed.board !== null && installed.board !== board;
  if (switching && !correcting) {
    throw new UpdateError(`This image is for a different board than the one connected (${installed.name ?? "unknown"}).`, "board", false);
  }
  if (installed.board === null && !options.confirmUnknownInstalled) {
    throw new UpdateError("The board's current firmware could not be identified (blank or older firmware), so the board type cannot be checked.", "confirm", false);
  }

  if (chip !== null && (switching || !targetFits) && options.chipChoice !== board) {
    throw new ChipMismatchError(chip, board, installed.board);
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
