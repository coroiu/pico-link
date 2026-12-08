// ESP32 ROM client over the RP's guarded proxy (bead pico-link-zj1c.16).
// Command sequences ported from esptool-js (commit c3610b39, src/esploader.ts),
// Copyright Espressif Systems, Apache License 2.0 (see ./LICENSE.esptool-js),
// modified for Pico Link; see ./protocol.ts for the differences.
//
// FLASH_END is deliberately absent: only the RP's EXIT resets the ESP32.
import * as P from "./protocol";

/**
 * The seam to the updater-mode firmware (ESP-3 implements it over WebUSB).
 * Straps, UI and exit are not ROM commands and are not part of it.
 */
export interface EspRomLink {
  /**
   * ROM_CMD + ROM_RESP: sends one unframed command packet, resolves with one
   * unframed reply packet. The proxy must drop stale replies (the ROM answers
   * SYNC eight times). Rejects on timeout or a refused command.
   */
  transfer(request: Uint8Array, timeoutMs: number): Promise<Uint8Array>;
  /** PRECHECK: the RP's check of the first app block, required before the app erase. */
  precheck(firstBlock: Uint8Array): Promise<void>;
}

const SYNC_ATTEMPTS = 7;
const WRITE_ATTEMPTS = 3;
/** `flash_args` of the controller build: 2 MB. Covers everything we write. */
const FLASH_SIZE = 2 * 1024 * 1024;

/** Block `seq` of `data`, the last one padded with erased-flash bytes. */
export function flashBlock(data: Uint8Array, seq: number): Uint8Array {
  const block = new Uint8Array(P.FLASH_BLOCK).fill(0xff);
  block.set(data.subarray(seq * P.FLASH_BLOCK, (seq + 1) * P.FLASH_BLOCK));
  return block;
}

export class EspRomClient {
  private readonly link: EspRomLink;
  constructor(link: EspRomLink) {
    this.link = link;
  }

  private async command(op: number, data: Uint8Array, opts: { chk?: number; dataLength?: number; timeoutMs?: number } = {}): Promise<P.RomReply> {
    const reply = await this.link.transfer(P.encodeCommand(op, data, opts.chk), opts.timeoutMs ?? P.DEFAULT_TIMEOUT_MS);
    return P.parseReply(op, reply, opts.dataLength);
  }

  async sync(): Promise<void> {
    for (let attempt = 1; ; attempt++) {
      try {
        await this.command(P.OP_SYNC, P.syncPayload(), { timeoutMs: P.SYNC_TIMEOUT_MS });
        return;
      } catch (e) {
        if (attempt >= SYNC_ATTEMPTS) throw e;
      }
    }
  }

  async readReg(addr: number): Promise<number> {
    return (await this.command(P.OP_READ_REG, P.words(addr))).value;
  }

  /** SYNC, require an original ESP32, attach the SPI flash. */
  async connect(): Promise<void> {
    await this.sync();
    const magic = await this.readReg(P.CHIP_MAGIC_REG);
    if (magic !== P.ESP32_CHIP_MAGIC) {
      throw new P.EspRomError(`The controller is not an ESP32 (chip magic 0x${magic.toString(16).padStart(8, "0")}).`, P.OP_READ_REG, null);
    }
    await this.command(P.OP_SPI_ATTACH, P.words(0, 0));
    // id, total size, block, sector, page, status mask
    await this.command(P.OP_SPI_SET_PARAMS, P.words(0, FLASH_SIZE, 0x10000, P.FLASH_SECTOR, 0x100, 0xffff));
  }

  /** MD5 of a flash region as lower-case hex. The ROM replies in ASCII (the stub, unused, in binary). */
  async flashMd5(addr: number, size: number): Promise<string> {
    const { data } = await this.command(P.OP_SPI_FLASH_MD5, P.words(addr, size, 0, 0), {
      dataLength: 32,
      timeoutMs: P.timeoutForSize(P.MD5_MS_PER_MB, size),
    });
    return String.fromCharCode(...data).toLowerCase();
  }

  /** Erases the region and returns the number of blocks to send. */
  async flashBegin(offset: number, size: number): Promise<number> {
    const blocks = Math.ceil(size / P.FLASH_BLOCK);
    await this.command(P.OP_FLASH_BEGIN, P.words(size, blocks, P.FLASH_BLOCK, offset), {
      timeoutMs: P.timeoutForSize(P.ERASE_MS_PER_MB, size),
    });
    return blocks;
  }

  async flashData(block: Uint8Array, seq: number): Promise<void> {
    const payload = new Uint8Array(16 + block.length);
    payload.set(P.words(block.length, seq, 0, 0));
    payload.set(block, 16);
    for (let attempt = 1; ; attempt++) {
      try {
        await this.command(P.OP_FLASH_DATA, payload, { chk: P.checksum(block), timeoutMs: P.timeoutForSize(P.WRITE_MS_PER_MB, block.length) });
        return;
      } catch (e) {
        if (attempt >= WRITE_ATTEMPTS) throw e;
      }
    }
  }

  /** READ_FLASH_SLOW, 64 bytes per command. The ROM always returns 64. */
  async readFlash(addr: number, size: number): Promise<Uint8Array> {
    const out = new Uint8Array(size);
    for (let off = 0; off < size; off += P.READ_SLOW_MAX) {
      const n = Math.min(P.READ_SLOW_MAX, size - off);
      // offset, length, block size, max in flight (espflash's values)
      const { data } = await this.command(P.OP_READ_FLASH_SLOW, P.words(addr + off, n, P.FLASH_SECTOR, 64), { dataLength: P.READ_SLOW_MAX });
      out.set(data.subarray(0, n), off);
    }
    return out;
  }

  precheck(firstBlock: Uint8Array): Promise<void> {
    return this.link.precheck(firstBlock);
  }
}
