// Byte-level fake of the RP2350 bootrom PICOBOOT interface, for tests. Models
// NOR flash (writes can only clear bits; an un-erased write corrupts), keeps an
// op log, and can inject faults.
import { PICOBOOT_MAGIC, PC_EXCLUSIVE_ACCESS, PC_EXIT_XIP, PC_FLASH_ERASE, PC_OTP_READ, PC_READ, PC_REBOOT2, PC_WRITE } from "./picoboot";
import type { PicobootLink } from "./picoboot";
import { FLASH_BASE, PERSIST_STORE_START } from "./guard";
import { writeBoardInfo } from "./testUf2";

export type FakeOp = { op: "exclusive" } | { op: "erase"; addr: number; len: number } | { op: "write"; addr: number; len: number } | { op: "read"; addr: number; len: number } | { op: "reboot" } | { op: "reset" };

export const FAKE_FLASH_SIZE = 16 * 1024 * 1024;

export class FakePicoboot implements PicobootLink {
  readonly flash = new Uint8Array(FAKE_FLASH_SIZE).fill(0xff);
  readonly ops: FakeOp[] = [];
  rebooted = false;
  /** OTP NUM_GPIOS: 48 = RP2350B, 30 = RP2350A, null = the bootrom refuses the OTP read. */
  numGpios: number | null = 48;
  /** Flip a bit in written data at this absolute address (verify-failure injection). */
  corruptWriteAt: number | null = null;
  /** Fail the write command covering this address (cable pulled mid-write). */
  failWriteAt: number | null = null;
  /** As the real bootrom: flash reads are zeros until EXIT_XIP (or an erase) has run. */
  private flashReadable = false;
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
      case PC_EXIT_XIP:
        this.flashReadable = true;
        this.queue.push(new Uint8Array(0));
        break;
      case PC_FLASH_ERASE:
        this.flashReadable = true;
        if (a0 % 4096 || a1 % 4096) throw new Error("fake: unaligned erase");
        this.ops.push({ op: "erase", addr: a0, len: a1 });
        this.flash.fill(0xff, a0 - FLASH_BASE, a0 - FLASH_BASE + a1);
        this.queue.push(new Uint8Array(0));
        break;
      case PC_WRITE:
        if (this.failWriteAt !== null && a0 <= this.failWriteAt && this.failWriteAt < a0 + a1) throw new Error("fake: cable pulled");
        this.ops.push({ op: "write", addr: a0, len: a1 });
        this.pendingWrite = { addr: a0, len: a1 };
        break;
      case PC_READ:
        // The real bootrom stalls a flash READ that does not start on a page.
        if (a0 % 256) throw new Error("fake: stall, unaligned read (BAD_ALIGNMENT)");
        this.ops.push({ op: "read", addr: a0, len: a1 });
        this.queue.push(this.flashReadable ? this.flash.slice(a0 - FLASH_BASE, a0 - FLASH_BASE + a1) : new Uint8Array(a1));
        break;
      case PC_OTP_READ:
        if (this.numGpios === null) throw new Error("fake: stall, OTP read not permitted");
        this.queue.push(Uint8Array.of(this.numGpios, 0));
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
    writeBoardInfo(this.flash, board);
  }
}
