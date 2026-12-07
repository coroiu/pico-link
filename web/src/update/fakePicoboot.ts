// Byte-level fake of the RP2350 bootrom PICOBOOT interface, for tests. Models
// NOR flash (writes can only clear bits; an un-erased write corrupts), keeps an
// op log, and can inject faults.
import { PICOBOOT_MAGIC, PC_EXCLUSIVE_ACCESS, PC_FLASH_ERASE, PC_READ, PC_REBOOT2, PC_WRITE } from "./picoboot";
import type { PicobootLink } from "./picoboot";
import { FLASH_BASE, PERSIST_STORE_START } from "./guard";

export type FakeOp = { op: "exclusive" } | { op: "erase"; addr: number; len: number } | { op: "write"; addr: number; len: number } | { op: "read"; addr: number; len: number } | { op: "reboot" } | { op: "reset" };

export const FAKE_FLASH_SIZE = 16 * 1024 * 1024;

export class FakePicoboot implements PicobootLink {
  readonly flash = new Uint8Array(FAKE_FLASH_SIZE).fill(0xff);
  readonly ops: FakeOp[] = [];
  rebooted = false;
  /** Flip a bit in written data at this absolute address (verify-failure injection). */
  corruptWriteAt: number | null = null;
  private queue: Uint8Array[] = [];
  private pendingWrite: { addr: number; len: number } | null = null;

  constructor() {
    // Sentinel in the persist store so tests can prove it was never touched.
    this.flash.fill(0xa5, PERSIST_STORE_START - FLASH_BASE, PERSIST_STORE_START - FLASH_BASE + 0x2000);
  }

  async out(data: Uint8Array): Promise<void> {
    if (this.pendingWrite) {
      const { addr, len } = this.pendingWrite;
      if (data.length !== len) throw new Error("fake: write data length mismatch");
      for (let i = 0; i < len; i++) {
        let b = data[i];
        if (this.corruptWriteAt === addr + i) b ^= 0x01;
        this.flash[addr + i - FLASH_BASE] &= b;
      }
      this.pendingWrite = null;
      this.queue.push(new Uint8Array(0));
      return;
    }
    if (data.length === 0) return; // ACK of an IN data stage
    if (data.length !== 32) throw new Error("fake: unexpected OUT packet");
    const v = new DataView(data.buffer, data.byteOffset, data.byteLength);
    if (v.getUint32(0, true) !== PICOBOOT_MAGIC) throw new Error("fake: bad magic");
    const id = v.getUint8(8);
    const a0 = v.getUint32(16, true);
    const a1 = v.getUint32(20, true);
    switch (id) {
      case PC_EXCLUSIVE_ACCESS:
        this.ops.push({ op: "exclusive" });
        this.queue.push(new Uint8Array(0));
        break;
      case PC_FLASH_ERASE:
        if (a0 % 4096 || a1 % 4096) throw new Error("fake: unaligned erase");
        this.ops.push({ op: "erase", addr: a0, len: a1 });
        this.flash.fill(0xff, a0 - FLASH_BASE, a0 - FLASH_BASE + a1);
        this.queue.push(new Uint8Array(0));
        break;
      case PC_WRITE:
        this.ops.push({ op: "write", addr: a0, len: a1 });
        this.pendingWrite = { addr: a0, len: a1 };
        break;
      case PC_READ:
        this.ops.push({ op: "read", addr: a0, len: a1 });
        this.queue.push(this.flash.slice(a0 - FLASH_BASE, a0 - FLASH_BASE + a1));
        break;
      case PC_REBOOT2:
        this.ops.push({ op: "reboot" });
        this.rebooted = true;
        this.queue.push(new Uint8Array(0));
        break;
      default:
        throw new Error(`fake: unsupported command 0x${id.toString(16)}`);
    }
  }

  async in(length: number): Promise<Uint8Array> {
    const next = this.queue.shift();
    if (!next) throw new Error("fake: IN with nothing queued");
    if (next.length > length) throw new Error("fake: IN buffer too small");
    return next;
  }

  async resetInterface(): Promise<void> {
    this.ops.push({ op: "reset" });
    this.queue = [];
    this.pendingWrite = null;
  }

  async close(): Promise<void> {}

  /** Installs a minimal binary-info block naming `board` into the flash image. */
  installBoardName(board: string): void {
    const base = FLASH_BASE;
    const put32 = (addr: number, val: number) => new DataView(this.flash.buffer).setUint32(addr - base, val >>> 0, true);
    const put16 = (addr: number, val: number) => new DataView(this.flash.buffer).setUint16(addr - base, val, true);
    const hdr = base + 0x100;
    const ptrs = base + 0x200;
    const entry = base + 0x210;
    const str = base + 0x230;
    put32(hdr, 0x7188ebf2);
    put32(hdr + 4, ptrs);
    put32(hdr + 8, ptrs + 4);
    put32(hdr + 12, 0);
    put32(hdr + 16, 0xe71aa390);
    put32(ptrs, entry);
    put16(entry, 6);
    put16(entry + 2, 0x5250);
    put32(entry + 4, 0xb63cffbb);
    put32(entry + 8, str);
    this.flash.set(new TextEncoder().encode(board + "\0"), str - base);
  }
}
