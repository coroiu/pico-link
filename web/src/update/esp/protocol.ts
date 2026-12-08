// ESP32 ROM loader command packets (bead pico-link-zj1c.16, design
// .planning/design/2026-12-08-esp32-update.md sec 3.2). The RP proxy does the
// SLIP framing, so these are the unframed packets.
//
// Opcodes, packet layout, checksum, SYNC payload, status handling and timeouts
// are ported from esptool-js (https://github.com/espressif/esptool-js, commit
// c3610b39, src/esploader.ts), Copyright Espressif Systems, Apache License 2.0
// (see ./LICENSE.esptool-js), and checked against Espressif's serial protocol
// page (docs.espressif.com/projects/esptool/en/latest/esp32/advanced-topics/
// serial-protocol.html). Modified for Pico Link. Nothing here comes from
// esptool.py.
//
// Where esptool-js (which normally runs the stub) differs from what the ESP32
// ROM takes, this follows the docs and espflash (MIT OR Apache-2.0):
//   FLASH_BEGIN  4 words; the ESP32 ROM has no 5th "encrypted" word
//   SPI_ATTACH   8 bytes for the ROM loader (esptool-js sends 4)
//
// Every op below is served by the mask ROM; none needs the stub loader. Stub
// only (never used here): ERASE_FLASH 0xd0, ERASE_REGION 0xd1, READ_FLASH 0xd2,
// RUN_USER_CODE 0xd3. READ_FLASH_SLOW is the reverse: ROM only. It is not in
// the docs or esptool-js; its layout is from espflash and is NOT yet proven on
// an ESP32 (design sec 4 [verify]).

export const OP_FLASH_BEGIN = 0x02;
export const OP_FLASH_DATA = 0x03;
export const OP_FLASH_END = 0x04;
export const OP_SYNC = 0x08;
export const OP_READ_REG = 0x0a;
export const OP_SPI_SET_PARAMS = 0x0b;
export const OP_SPI_ATTACH = 0x0d;
export const OP_READ_FLASH_SLOW = 0x0e;
export const OP_SPI_FLASH_MD5 = 0x13;

export const CHECKSUM_SEED = 0xef;
/** FLASH_DATA payload size for the ESP32 ROM. */
export const FLASH_BLOCK = 0x400;
export const FLASH_SECTOR = 0x1000;
export const READ_SLOW_MAX = 64;

export const CHIP_MAGIC_REG = 0x40001000;
export const ESP32_CHIP_MAGIC = 0x00f01d83;

/** ROM error code for a command it does not know. */
export const ROM_INVALID_MESSAGE = 0x05;

export const DEFAULT_TIMEOUT_MS = 3000;
export const SYNC_TIMEOUT_MS = 100;
export const ERASE_MS_PER_MB = 30_000;
export const WRITE_MS_PER_MB = 40_000;
export const MD5_MS_PER_MB = 8_000;

export const timeoutForSize = (msPerMb: number, bytes: number): number => Math.max(DEFAULT_TIMEOUT_MS, Math.ceil((msPerMb * bytes) / 1_000_000));

export class EspRomError extends Error {
  readonly op: number;
  /** ROM error code, or null when the reply itself was unusable. */
  readonly code: number | null;
  constructor(message: string, op: number, code: number | null) {
    super(message);
    this.op = op;
    this.code = code;
  }
}

/** XOR of the data bytes (not the FLASH_DATA header). */
export function checksum(data: Uint8Array, state = CHECKSUM_SEED): number {
  for (const b of data) state ^= b;
  return state;
}

export function words(...values: number[]): Uint8Array {
  const out = new Uint8Array(values.length * 4);
  const v = new DataView(out.buffer);
  values.forEach((n, i) => v.setUint32(i * 4, n >>> 0, true));
  return out;
}

/** direction 0, op, u16 length, u32 checksum, data. */
export function encodeCommand(op: number, data: Uint8Array, chk = 0): Uint8Array {
  const out = new Uint8Array(8 + data.length);
  const v = new DataView(out.buffer);
  v.setUint8(1, op);
  v.setUint16(2, data.length, true);
  v.setUint32(4, chk >>> 0, true);
  out.set(data, 8);
  return out;
}

export interface RomReply {
  /** The header's value field (READ_REG result). */
  value: number;
  /** Response data without the status bytes. */
  data: Uint8Array;
}

/**
 * Checks a reply to `op` carrying `dataLength` bytes before its status. The
 * ESP32 ROM ends the payload with 4 status bytes, of which the first is the
 * failure flag and the second the error code; a failure may carry no data.
 */
export function parseReply(op: number, packet: Uint8Array, dataLength = 0): RomReply {
  const name = `0x${op.toString(16).padStart(2, "0")}`;
  if (packet.length < 8 || packet[0] !== 1) throw new EspRomError(`Malformed reply to command ${name}.`, op, null);
  const v = new DataView(packet.buffer, packet.byteOffset, packet.byteLength);
  if (packet[1] !== op) throw new EspRomError(`Reply to command 0x${packet[1].toString(16)} while waiting for ${name}.`, op, null);
  const payload = packet.subarray(8, 8 + v.getUint16(2, true));
  const at = payload.length < dataLength + 2 ? 0 : dataLength;
  if (payload.length < 2) throw new EspRomError(`Reply to command ${name} has no status.`, op, null);
  if (payload[at] !== 0) throw new EspRomError(`Command ${name} failed with ROM error 0x${payload[at + 1].toString(16)}.`, op, payload[at + 1]);
  if (payload.length < dataLength + 2) throw new EspRomError(`Reply to command ${name} is too short.`, op, null);
  return { value: v.getUint32(4, true), data: payload.slice(0, dataLength) };
}

export function syncPayload(): Uint8Array {
  const out = new Uint8Array(36).fill(0x55);
  out.set([0x07, 0x07, 0x12, 0x20]);
  return out;
}
