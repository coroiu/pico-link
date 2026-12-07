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

/** A UF2 of `size` bytes of non-0xFF pattern at 0x10000000 (256-byte blocks), plus an absolute block. */
export function patternUf2(size: number, withAbsolute = true): Uint8Array {
  const blocks: Array<{ addr: number; payload: Uint8Array; family?: number }> = [];
  for (let off = 0; off < size; off += 256) {
    const p = new Uint8Array(256);
    for (let i = 0; i < 256; i++) p[i] = ((off + i) * 7 + 1) & 0xfe; // never 0xFF
    blocks.push({ addr: 0x10000000 + off, payload: p });
  }
  if (withAbsolute) blocks.push({ addr: 0x10ffff00, payload: new Uint8Array(256).fill(0x11), family: FAMILY_RP2350_ABSOLUTE });
  return makeUf2(blocks);
}
