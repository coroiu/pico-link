// Reads the board name from an installed image's pico binary-info (bead
// pico-link-zj1c.1). Layout (pico-sdk `pico/binary_info/structure.h`):
//   header: [0x7188ebf2][entries_start][entries_end][mapping_table][0xe71aa390]
//   entries: array of pointers to structs; ID_AND_STRING (type 6) =
//   {u16 type, u16 tag, u32 id, u32 value_ptr}; PICO_BOARD id 0xb63cffbb.
// Constants match pico-sdk 2.1.1 and real image bytes (realImage.test.ts); any
// parse failure returns null and the UI asks the user instead.
import { FLASH_BASE } from "./guard";

export const BI_MARKER_START = 0x7188ebf2;
export const BI_MARKER_END = 0xe71aa390;
export const BI_TYPE_ID_AND_STRING = 6;
export const BI_ID_PICO_BOARD = 0xb63cffbb;
const SCAN_BYTES = 4096;
const FLASH_LIMIT = FLASH_BASE + 0x400000;

export type ReadMem = (addr: number, len: number) => Promise<Uint8Array>;

const inFlash = (a: number, len: number): boolean => a >= FLASH_BASE && a + len <= FLASH_LIMIT;

export async function readBoardName(read: ReadMem): Promise<string | null> {
  try {
    const head = await read(FLASH_BASE, SCAN_BYTES);
    const v = new DataView(head.buffer, head.byteOffset, head.byteLength);
    for (let off = 0; off + 20 <= head.length; off += 4) {
      if (v.getUint32(off, true) !== BI_MARKER_START || v.getUint32(off + 16, true) !== BI_MARKER_END) continue;
      const start = v.getUint32(off + 4, true);
      const end = v.getUint32(off + 8, true);
      if (end <= start || !inFlash(start, end - start) || end - start > 4096) return null;
      const ptrs = await read(start, end - start);
      const pv = new DataView(ptrs.buffer, ptrs.byteOffset, ptrs.byteLength);
      for (let i = 0; i + 4 <= ptrs.length; i += 4) {
        const p = pv.getUint32(i, true);
        if (!inFlash(p, 12)) continue;
        const e = await read(p, 12);
        const ev = new DataView(e.buffer, e.byteOffset, e.byteLength);
        if (ev.getUint16(0, true) !== BI_TYPE_ID_AND_STRING || ev.getUint32(4, true) !== BI_ID_PICO_BOARD) continue;
        const sp = ev.getUint32(8, true);
        if (!inFlash(sp, 1)) return null;
        const s = await read(sp, Math.min(64, FLASH_LIMIT - sp));
        const z = s.indexOf(0);
        return new TextDecoder().decode(s.subarray(0, z < 0 ? s.length : z));
      }
      return null;
    }
  } catch {
    return null;
  }
  return null;
}

export type BoardId = "pimoroni_plus2w" | "pico_link_hw" | "pico2_w";

export function boardFromName(name: string | null): BoardId | null {
  if (!name) return null;
  if (name.startsWith("pimoroni_pico_plus2")) return "pimoroni_plus2w";
  if (name === "pico_link_hw") return "pico_link_hw";
  if (name === "pico2_w") return "pico2_w";
  return null;
}
