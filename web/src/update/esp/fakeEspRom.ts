// Byte-level fake of the ESP32 ROM loader behind the RP's guarded proxy, for
// tests. ROM: SYNC before anything, SPI_ATTACH before flash, erase by sector,
// NOR writes only clear bits, ASCII MD5, 4 status bytes. Proxy: the allow-list,
// FLASH_BEGIN regions and PRECHECK gate of design sec 3.2 (C in ESP-3).
import type { EspRomLink } from "./client";
import { APP_OFFSET, REGIONS, checkAppIdentity } from "./image";
import { md5Hex } from "./md5";
import * as P from "./protocol";

export const FAKE_ESP_FLASH_SIZE = 2 * 1024 * 1024;

export type FakeEspOp =
  | { op: "precheck" }
  | { op: "begin"; offset: number; size: number }
  | { op: "data"; seq: number }
  | { op: "md5"; offset: number; size: number }
  | { op: "read_slow" };

/** The proxy would not forward the request. */
export class FakeProxyRefusal extends Error {}

const ALLOWED = new Set([
  P.OP_SYNC,
  P.OP_READ_REG,
  P.OP_SPI_SET_PARAMS,
  P.OP_SPI_ATTACH,
  P.OP_FLASH_BEGIN,
  P.OP_FLASH_DATA,
  P.OP_FLASH_END,
  P.OP_SPI_FLASH_MD5,
  P.OP_READ_FLASH_SLOW,
]);

export class FakeEspRom implements EspRomLink {
  readonly flash = new Uint8Array(FAKE_ESP_FLASH_SIZE).fill(0xff);
  /** Flash-related log. */
  readonly ops: FakeEspOp[] = [];
  chipMagic = P.ESP32_CHIP_MAGIC;
  /** HCI baud of the running RP build. */
  rpBaud = 3_000_000;
  /** Number of SYNCs to leave unanswered. */
  deafSyncs = 0;
  /** Flip a bit at this address for the next `corruptWrites` writes covering it. */
  corruptAt = 0;
  corruptWrites = 0;
  /** Reject this many FLASH_DATA commands with a checksum error. */
  rejectData = 0;
  /** The ROM rejects every FLASH_BEGIN (nothing erased). */
  failBegin = false;
  /** Cable pulled: fail at the FLASH_DATA covering this address. */
  pullAt: number | null = null;

  private synced = false;
  private attached = false;
  private prechecked: Uint8Array | null = null;
  private write: { offset: number; blocks: number; next: number } | null = null;

  async precheck(firstBlock: Uint8Array): Promise<void> {
    this.ops.push({ op: "precheck" });
    this.prechecked = null;
    let baud: number;
    try {
      baud = checkAppIdentity(firstBlock).hciBaud;
    } catch (e) {
      throw new FakeProxyRefusal(String(e));
    }
    if (firstBlock[0] !== 0xe9 || baud !== this.rpBaud) throw new FakeProxyRefusal("precheck failed");
    this.prechecked = firstBlock.slice();
  }

  async transfer(request: Uint8Array): Promise<Uint8Array> {
    const v = new DataView(request.buffer, request.byteOffset, request.byteLength);
    const op = request[1];
    if (request[0] !== 0 || v.getUint16(2, true) !== request.length - 8) throw new Error("fake: bad command packet");
    if (!ALLOWED.has(op)) throw new FakeProxyRefusal(`op 0x${op.toString(16)} is not allowed`);
    const body = request.subarray(8);
    // The proxy (esp_rom_proxy_logic.h) takes READ_FLASH_SLOW as exactly 8 bytes of data, else bad_length.
    if (op === P.OP_READ_FLASH_SLOW && body.length !== 8) throw new FakeProxyRefusal("bad_length");
    const word = (i: number) => v.getUint32(8 + i * 4, true);
    const need = (n: number) => body.length === n;

    if (op === P.OP_SYNC) {
      if (this.deafSyncs > 0) {
        this.deafSyncs--;
        throw new Error("fake: timeout");
      }
      this.synced = true;
      return reply(op, new Uint8Array(0), 0x20120707);
    }
    if (!this.synced) throw new Error("fake: timeout");
    switch (op) {
      case P.OP_READ_REG:
        return reply(op, new Uint8Array(0), word(0) === P.CHIP_MAGIC_REG ? this.chipMagic : 0);
      case P.OP_SPI_ATTACH:
        if (!need(8)) return fail(op, P.ROM_INVALID_MESSAGE);
        this.attached = true;
        return reply(op);
      case P.OP_SPI_SET_PARAMS:
        return need(24) ? reply(op) : fail(op, P.ROM_INVALID_MESSAGE);
      case P.OP_FLASH_END:
        if (word(0) === 0) throw new FakeProxyRefusal("FLASH_END reboot is not allowed");
        return reply(op);
    }
    if (!this.attached) return fail(op, 0x06);
    switch (op) {
      case P.OP_SPI_FLASH_MD5: {
        this.ops.push({ op: "md5", offset: word(0), size: word(1) });
        const hex = md5Hex(this.flash.subarray(word(0), word(0) + word(1)));
        return reply(op, new TextEncoder().encode(hex));
      }
      case P.OP_READ_FLASH_SLOW: // the real ESP32 ROM has no such command
        this.ops.push({ op: "read_slow" });
        return fail(op, P.ROM_INVALID_MESSAGE);
      case P.OP_FLASH_BEGIN: {
        if (!need(16)) return fail(op, P.ROM_INVALID_MESSAGE);
        if (this.failBegin) return fail(op, 0x05);
        const [size, blocks, blockSize, offset] = [word(0), word(1), word(2), word(3)];
        const region = REGIONS.find((r) => r.offset === offset);
        if (!region || size > region.maxSize) throw new FakeProxyRefusal("FLASH_BEGIN outside the allowed regions");
        if (offset === APP_OFFSET && !this.prechecked) throw new FakeProxyRefusal("app erase without precheck");
        if (blockSize !== P.FLASH_BLOCK || blocks !== Math.ceil(size / blockSize)) return fail(op, 0x01);
        this.ops.push({ op: "begin", offset, size });
        this.flash.fill(0xff, offset, offset + Math.ceil(size / P.FLASH_SECTOR) * P.FLASH_SECTOR);
        this.write = { offset, blocks, next: 0 };
        return reply(op);
      }
      case P.OP_FLASH_DATA: {
        const w = this.write;
        const data = body.subarray(16);
        const seq = word(1);
        if (!w || word(0) !== data.length || data.length !== P.FLASH_BLOCK || seq !== w.next || seq >= w.blocks) return fail(op, 0x01);
        if (w.offset === APP_OFFSET && seq === 0 && !data.every((b, i) => b === this.prechecked?.[i])) {
          throw new FakeProxyRefusal("first block differs from the prechecked one");
        }
        const addr = w.offset + seq * P.FLASH_BLOCK;
        const covers = (a: number) => a >= addr && a < addr + data.length;
        if (this.pullAt !== null && covers(this.pullAt)) throw new Error("fake: cable pulled");
        if (this.rejectData > 0 || v.getUint32(4, true) !== P.checksum(data)) {
          this.rejectData--;
          return fail(op, 0x07);
        }
        this.ops.push({ op: "data", seq });
        data.forEach((b, i) => (this.flash[addr + i] &= b));
        if (this.corruptWrites > 0 && covers(this.corruptAt)) {
          this.corruptWrites--;
          this.flash[this.corruptAt] ^= 1;
        }
        w.next++;
        return reply(op);
      }
      default:
        return fail(op, P.ROM_INVALID_MESSAGE);
    }
  }
}

function packet(op: number, payload: Uint8Array, value: number): Uint8Array {
  const out = P.encodeCommand(op, payload, value);
  out[0] = 1;
  return out;
}

function reply(op: number, data = new Uint8Array(0), value = 0): Uint8Array {
  const payload = new Uint8Array(data.length + 4);
  payload.set(data);
  // The real ESP32 ROM only initialises [fail, err]; the last two status bytes are stale (after an MD5 they
  // hold digest ASCII). Mimic that so a client or proxy reading the wrong offset fails here.
  payload[data.length + 2] = 0x38;
  payload[data.length + 3] = 0x61;
  return packet(op, payload, value);
}

const fail = (op: number, code: number): Uint8Array => packet(op, new Uint8Array([1, code, 0, 0]), 0);
