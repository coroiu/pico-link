// UF2 parser for RP2350 images (bead pico-link-zj1c.1).
// Format: https://github.com/microsoft/uf2 -- 512-byte blocks, little endian.
// RP2350 family ids per pico-sdk `uf2.h`. Absolute-family blocks (the
// "absolute" UF2 at 0x10FFFF00 that makes the bootrom erase a flash window
// for drag-and-drop) are a drag-and-drop artefact and are SKIPPED here: the
// web updater never writes the sector that holds them (design sec 3).

export const UF2_MAGIC0 = 0x0a324655;
export const UF2_MAGIC1 = 0x9e5d5157;
export const UF2_MAGIC_END = 0x0ab16f30;
export const UF2_FLAG_NOT_MAIN_FLASH = 0x00000001;
export const UF2_FLAG_FAMILY_ID = 0x00002000;
export const UF2_BLOCK_SIZE = 512;

export const FAMILY_RP2350_ARM_S = 0xe48bff59;
export const FAMILY_RP2350_ARM_NS = 0xe48bff5b;
export const FAMILY_RP2350_ABSOLUTE = 0xe48bff57;
const ACCEPTED_FAMILIES = new Set([FAMILY_RP2350_ARM_S, FAMILY_RP2350_ARM_NS]);

export class Uf2Error extends Error {}

export interface Uf2Image {
  /** Lowest target address. */
  base: number;
  /** Contiguous bytes from `base`; gaps between blocks are 0xFF (erased flash). */
  data: Uint8Array;
  /** Number of absolute-family blocks that were skipped. */
  skippedAbsolute: number;
  blockCount: number;
}

export function parseUf2(bytes: Uint8Array): Uf2Image {
  if (bytes.length === 0 || bytes.length % UF2_BLOCK_SIZE !== 0) {
    throw new Uf2Error("Not a UF2 file (size is not a multiple of 512 bytes).");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const blocks: Array<{ addr: number; payload: Uint8Array }> = [];
  let skippedAbsolute = 0;
  for (let off = 0; off < bytes.length; off += UF2_BLOCK_SIZE) {
    if (view.getUint32(off, true) !== UF2_MAGIC0 || view.getUint32(off + 4, true) !== UF2_MAGIC1 || view.getUint32(off + 508, true) !== UF2_MAGIC_END) {
      throw new Uf2Error(`Block ${off / UF2_BLOCK_SIZE} has bad UF2 magic.`);
    }
    const flags = view.getUint32(off + 8, true);
    const addr = view.getUint32(off + 12, true);
    const size = view.getUint32(off + 16, true);
    const family = view.getUint32(off + 28, true);
    if (flags & UF2_FLAG_NOT_MAIN_FLASH) throw new Uf2Error("UF2 contains not-main-flash blocks.");
    if (size === 0 || size > 476) throw new Uf2Error(`Block ${off / UF2_BLOCK_SIZE} has an invalid payload size ${size}.`);
    if (!(flags & UF2_FLAG_FAMILY_ID)) {
      throw new Uf2Error(`Block ${off / UF2_BLOCK_SIZE} has no family id, so it cannot be checked as an RP2350 image.`);
    }
    if (family === FAMILY_RP2350_ABSOLUTE) {
      skippedAbsolute++;
      continue;
    }
    if (!ACCEPTED_FAMILIES.has(family)) {
      throw new Uf2Error(`UF2 family 0x${family.toString(16)} is not an RP2350 Arm image.`);
    }
    blocks.push({ addr, payload: bytes.subarray(off + 32, off + 32 + size) });
  }
  if (blocks.length === 0) throw new Uf2Error("UF2 contains no image data.");
  let lo = Infinity;
  let hi = 0;
  for (const b of blocks) {
    lo = Math.min(lo, b.addr);
    hi = Math.max(hi, b.addr + b.payload.length);
  }
  if (hi - lo > 16 * 1024 * 1024) throw new Uf2Error("UF2 spans more than 16 MB.");
  const data = new Uint8Array(hi - lo).fill(0xff);
  for (const b of blocks) data.set(b.payload, b.addr - lo);
  return { base: lo, data, skippedAbsolute, blockCount: blocks.length };
}
