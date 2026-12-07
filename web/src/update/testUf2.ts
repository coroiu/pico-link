// Test helper: builds UF2 files.
import { FAMILY_RP2350_ABSOLUTE, FAMILY_RP2350_ARM_S, UF2_FLAG_FAMILY_ID, UF2_MAGIC0, UF2_MAGIC1, UF2_MAGIC_END } from "./uf2";

export function makeUf2(blocks: Array<{ addr: number; payload: Uint8Array; family?: number }>): Uint8Array {
  const out = new Uint8Array(blocks.length * 512);
  const v = new DataView(out.buffer);
  blocks.forEach((b, i) => {
    const o = i * 512;
    v.setUint32(o, UF2_MAGIC0, true);
    v.setUint32(o + 4, UF2_MAGIC1, true);
    v.setUint32(o + 8, UF2_FLAG_FAMILY_ID, true);
    v.setUint32(o + 12, b.addr, true);
    v.setUint32(o + 16, b.payload.length, true);
    v.setUint32(o + 20, i, true);
    v.setUint32(o + 24, blocks.length, true);
    v.setUint32(o + 28, b.family ?? FAMILY_RP2350_ARM_S, true);
    out.set(b.payload, o + 32);
    v.setUint32(o + 508, UF2_MAGIC_END, true);
  });
  return out;
}

/** Writes a minimal binary-info block naming `board` into `buf`, which maps flash starting at 0x10000000. */
export function writeBoardInfo(buf: Uint8Array, board: string): void {
  const dv = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  const base = 0x10000000;
  const hdr = base + 0x100;
  const ptrs = base + 0x200;
  const entry = base + 0x210;
  const str = base + 0x230;
  dv.setUint32(hdr - base, 0x7188ebf2, true);
  dv.setUint32(hdr - base + 4, ptrs, true);
  dv.setUint32(hdr - base + 8, ptrs + 4, true);
  dv.setUint32(hdr - base + 12, 0, true);
  dv.setUint32(hdr - base + 16, 0xe71aa390, true);
  dv.setUint32(ptrs - base, entry, true);
  dv.setUint16(entry - base, 6, true);
  dv.setUint16(entry - base + 2, 0x5250, true);
  dv.setUint32(entry - base + 4, 0xb63cffbb, true);
  dv.setUint32(entry - base + 8, str, true);
  buf.set(new TextEncoder().encode(board + "\0"), str - base);
}

/** A UF2 of `size` bytes of non-0xFF pattern at 0x10000000 (256-byte blocks), plus an absolute block. */
export function patternUf2(size: number, withAbsolute = true, board?: string): Uint8Array {
  const blocks: Array<{ addr: number; payload: Uint8Array; family?: number }> = [];
  const img = new Uint8Array(Math.ceil(size / 256) * 256);
  for (let i = 0; i < img.length; i++) img[i] = (i * 7 + 1) & 0xfe; // never 0xFF
  if (board) writeBoardInfo(img, board);
  for (let off = 0; off < img.length; off += 256) {
    blocks.push({ addr: 0x10000000 + off, payload: img.slice(off, off + 256) });
  }
  if (withAbsolute) blocks.push({ addr: 0x10ffff00, payload: new Uint8Array(256).fill(0x11), family: FAMILY_RP2350_ABSOLUTE });
  return makeUf2(blocks);
}
