// THE write guard (bead pico-link-zj1c.1, design sec 3). An allow-list, not a
// deny-list: an erase or write is refused unless it lies entirely inside an
// allowed range, and is refused outright if it touches the persist store
// (link keys, devices, presets, settings) even if some future range edit
// were to cover it. Enforced in exactly one place: `PicobootClient` takes a
// `FlashGuard` and routes every erase/write through it; it exposes no raw
// command path.

export const FLASH_BASE = 0x10000000;
export const FLASH_SECTOR = 4096;
export const FLASH_PAGE = 256;

/** `PL_FLASH_BANK_STORAGE_OFFSET` = 16 MB - 12 KB .. +8 KB: the persist TLV store. */
export const PERSIST_STORE_START = 0x10ffd000;
export const PERSIST_STORE_END = 0x10fff000;

/** The same store on the 4 MB Pico 2 W (flash size - 12 KB), with the sector below it. Inside the app range. */
export const PERSIST_STORE_4MB_START = 0x103fc000;
export const PERSIST_STORE_4MB_END = 0x103ff000;

export interface AddrRange {
  start: number;
  /** Exclusive. */
  end: number;
  name: string;
}

/** RP app image: cap 4 MB (design sec 3). ESP32 staging rows join in FWU-7. */
export const ALLOWED_RANGES: readonly AddrRange[] = [{ start: FLASH_BASE, end: FLASH_BASE + 0x400000, name: "app image" }];

export class GuardError extends Error {
  readonly kind: "store" | "outside" | "unaligned" | "empty";
  constructor(message: string, kind: "store" | "outside" | "unaligned" | "empty") {
    super(message);
    this.kind = kind;
  }
}

export type GuardedOp = "erase" | "write";

export class FlashGuard {
  private readonly allowed: readonly AddrRange[];
  private readonly forbidden: readonly AddrRange[];
  constructor(
    allowed: readonly AddrRange[] = ALLOWED_RANGES,
    forbidden: readonly AddrRange[] = [
      { start: PERSIST_STORE_START, end: PERSIST_STORE_END, name: "persist store" },
      { start: PERSIST_STORE_4MB_START, end: PERSIST_STORE_4MB_END, name: "persist store (4 MB board)" },
    ],
  ) {
    this.allowed = allowed;
    this.forbidden = forbidden;
  }

  /** Throws `GuardError` unless `[addr, addr+len)` may be erased/written. */
  check(op: GuardedOp, addr: number, len: number): void {
    if (!Number.isInteger(addr) || !Number.isInteger(len) || len <= 0 || addr < 0) {
      throw new GuardError(`${op} refused: invalid range.`, "empty");
    }
    const end = addr + len;
    const align = op === "erase" ? FLASH_SECTOR : FLASH_PAGE;
    if (addr % align !== 0 || len % align !== 0) {
      throw new GuardError(`${op} refused: 0x${addr.toString(16)}+0x${len.toString(16)} is not ${align}-byte aligned.`, "unaligned");
    }
    // Sector-round the span: a flash erase always wipes whole sectors, so a
    // write that merely shares a sector with the store is also refused.
    const sLo = Math.floor(addr / FLASH_SECTOR) * FLASH_SECTOR;
    const sHi = Math.ceil(end / FLASH_SECTOR) * FLASH_SECTOR;
    for (const f of this.forbidden) {
      if (sLo < f.end && sHi > f.start) {
        throw new GuardError(`${op} refused: 0x${addr.toString(16)}..0x${end.toString(16)} touches the ${f.name}.`, "store");
      }
    }
    if (!this.allowed.some((r) => addr >= r.start && end <= r.end)) {
      throw new GuardError(`${op} refused: 0x${addr.toString(16)}..0x${end.toString(16)} is outside the image range.`, "outside");
    }
  }
}
