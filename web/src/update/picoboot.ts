// PICOBOOT client for the RP2350 bootrom (bead pico-link-zj1c.1).
//
// Protocol ported from picotool (https://github.com/raspberrypi/picotool,
// BSD-3-Clause, (c) 2020 Raspberry Pi (Trading) Ltd.): `picoboot_connection.h`
// / `picoboot_connection_cmd.h`. Command block = 32 bytes LE:
//   u32 magic 0x431FD10B, u32 token, u8 cmdId (bit7 = data IN), u8 cmdSize,
//   u16 unused, u32 transferLength, 16 bytes args.
// Then an optional bulk data stage, then a zero-length ACK packet in the
// OPPOSITE direction to the data stage (IN data -> ACK on OUT; OUT data or no
// data -> ACK on IN).
//
// SAFETY: the raw link is private. The only erase/write paths are
// `flashErase`/`flashWrite`, and both call `FlashGuard.check` first. That is
// the single choke point; there is deliberately no `rawCommand`.
import { FLASH_PAGE } from "./guard";
import type { FlashGuard } from "./guard";

export const PICOBOOT_MAGIC = 0x431fd10b;
export const PC_EXCLUSIVE_ACCESS = 0x01;
export const PC_FLASH_ERASE = 0x03;
export const PC_WRITE = 0x05;
export const PC_EXIT_XIP = 0x06;
export const PC_REBOOT2 = 0x0a;
export const PC_READ = 0x84;
export const PC_OTP_READ = 0x8c;
/** OTP row NUM_GPIOS (pico-sdk `otp_data.h`): 30 on RP2350A, 48 on RP2350B. */
export const OTP_ROW_NUM_GPIOS = 0x18;
export const REBOOT2_NORMAL = 0x0;

/** Byte-level link to the PICOBOOT interface's two bulk endpoints. */
export interface PicobootLink {
  /** Bulk OUT. An empty array sends a zero-length packet. */
  out(data: Uint8Array): Promise<void>;
  /** Bulk IN, up to `length` bytes (0 = read a zero-length ACK). */
  in(length: number): Promise<Uint8Array>;
  /** Clear both endpoint halts, then vendor INTERFACE_RESET (0x41): clears stalls and aborted-command state. */
  resetInterface(): Promise<void>;
  close(): Promise<void>;
}

export class PicobootError extends Error {}

/** Bulk endpoint max packet size; ACKs are read into a buffer this big and discarded, as picotool does. */
const ACK_READ = 64;

/** WebUSB errors that mean "the device went away" (expected after a reboot command). */
export function isDisconnectError(e: unknown): boolean {
  return e instanceof Error && (e.name === "NetworkError" || e.name === "NotFoundError" || e.name === "InvalidStateError");
}

const READ_CHUNK = 16 * 1024;
const WRITE_CHUNK = 4096;

export class PicobootClient {
  private token = 1;
  private readonly link: PicobootLink;
  private readonly guard: FlashGuard;
  constructor(link: PicobootLink, guard: FlashGuard) {
    this.link = link;
    this.guard = guard;
  }

  private header(cmdId: number, args: number[], transferLength: number, cmdSize: number): Uint8Array {
    const buf = new Uint8Array(32);
    const v = new DataView(buf.buffer);
    v.setUint32(0, PICOBOOT_MAGIC, true);
    v.setUint32(4, this.token++, true);
    v.setUint8(8, cmdId);
    v.setUint8(9, cmdSize);
    v.setUint32(12, transferLength, true);
    for (let i = 0; i < args.length; i++) v.setUint32(16 + i * 4, args[i] >>> 0, true);
    return buf;
  }

  /** Command with no data stage. */
  private async simple(cmdId: number, args: number[], cmdSize: number): Promise<void> {
    await this.link.out(this.header(cmdId, args, 0, cmdSize));
    await this.ack();
  }

  private async ack(): Promise<void> {
    await this.link.in(ACK_READ);
  }

  async begin(): Promise<void> {
    await this.link.resetInterface();
  }

  /** EXCLUSIVE_ACCESS = 1: the bootrom stops exposing the drive to the host. */
  async exclusiveAccess(): Promise<void> {
    const buf = this.header(PC_EXCLUSIVE_ACCESS, [], 0, 1);
    buf[16] = 1;
    await this.link.out(buf);
    await this.ack();
  }

  /**
   * Puts the flash into the state READ needs. Without it a fresh bootrom returns all zeros for flash reads
   * (measured on a Pico 2 W), so the installed board cannot be identified. As picotool; changes nothing in flash.
   */
  async exitXip(): Promise<void> {
    await this.simple(PC_EXIT_XIP, [], 0);
  }

  /**
   * READ is unguarded: it cannot change flash. The RP2350 bootrom stalls a
   * flash READ whose address is not 256-byte aligned (status BAD_ALIGNMENT,
   * measured on hardware; any length is fine), so start on the page boundary
   * and drop the leading bytes.
   */
  async read(addr: number, len: number): Promise<Uint8Array> {
    const skip = addr % FLASH_PAGE;
    const base = addr - skip;
    const out = new Uint8Array(skip + len);
    for (let off = 0; off < out.length; off += READ_CHUNK) {
      const n = Math.min(READ_CHUNK, out.length - off);
      await this.link.out(this.header(PC_READ, [base + off, n], n, 8));
      const data = await this.link.in(n);
      if (data.length !== n) throw new PicobootError(`short read at 0x${(base + off).toString(16)}: ${data.length}/${n}`);
      out.set(data, off);
      await this.link.out(new Uint8Array(0));
    }
    return out.subarray(skip);
  }

  /**
   * One ECC OTP row (16 bits). Unguarded: it cannot change anything, and there is no OTP write. Args are
   * `picoboot_otp_cmd` (u16 row, u16 row count, u8 ecc). On failure the bootrom stalls: call `begin()` again.
   * GET_INFO's `package_sel` is deliberately not used: it reads 0 ("QFN80") on an A2 RP2350A (measured; picotool
   * says the same and reads this row).
   */
  async readOtpRow(row: number): Promise<number> {
    await this.link.out(this.header(PC_OTP_READ, [row | (1 << 16), 1], 2, 5));
    const data = await this.link.in(2);
    if (data.length !== 2) throw new PicobootError(`short OTP read: ${data.length}/2`);
    await this.link.out(new Uint8Array(0));
    return data[0] | (data[1] << 8);
  }

  async flashErase(addr: number, len: number): Promise<void> {
    this.guard.check("erase", addr, len);
    await this.simple(PC_FLASH_ERASE, [addr, len], 8);
  }

  async flashWrite(addr: number, data: Uint8Array): Promise<void> {
    this.guard.check("write", addr, data.length);
    for (let off = 0; off < data.length; off += WRITE_CHUNK) {
      const chunk = data.subarray(off, Math.min(off + WRITE_CHUNK, data.length));
      this.guard.check("write", addr + off, chunk.length);
      await this.link.out(this.header(PC_WRITE, [addr + off, chunk.length], chunk.length, 8));
      await this.link.out(chunk);
      await this.ack();
    }
  }

  /** Normal reboot into the flash image after `delayMs`. The device drops off the bus. */
  async rebootToFlash(delayMs = 200): Promise<void> {
    // The command itself must be accepted: a stall or non-OK status surfaces.
    // Only a device-went-away error is tolerated, and only for the command
    // OUT or the ACK IN, because the reset can race either.
    try {
      await this.link.out(this.header(PC_REBOOT2, [REBOOT2_NORMAL, delayMs, 0, 0], 0, 16));
    } catch (e) {
      if (!isDisconnectError(e)) throw e;
      return;
    }
    try {
      await this.ack();
    } catch (e) {
      if (!isDisconnectError(e)) throw e;
    }
  }

  async close(): Promise<void> {
    await this.link.close();
  }
}
