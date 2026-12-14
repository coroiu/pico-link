// The browser side of the updater-mode wire (bead pico-link-zj1c.17). The
// firmware half is firmware/src/esp_updater.c; the request numbers, the job /
// ROM_RESP polling and the error codes are from firmware/src/esp_updater_logic.h
// and esp_rom_proxy_logic.h. Everything is a CLASS/interface control transfer on
// the updater configuration's one vendor interface; `ControlPipe` hides WebUSB so
// tests can run the whole thing against `FakeEspRom`.
import type { EspRomLink } from "./client";

export const REQ_STATUS = 0x01;
export const REQ_SET_UI = 0x02;
export const REQ_EXIT = 0x03;
export const REQ_STRAPS = 0x10;
export const REQ_ROM_CMD = 0x11;
export const REQ_ROM_RESP = 0x12;
export const REQ_PRECHECK = 0x13;

export const STATUS_LEN = 28;
export const STATUS_VER = 1;
/** STATUS.flags bit 0: this board has an ESP32 to talk to. */
export const STATUS_FLAG_HAS_ESP32 = 1 << 0;
/** STATUS.flags bit 2: entered because an earlier write left the in-progress record set (no web request). */
export const STATUS_FLAG_RECOVERY_BOOT = 1 << 2;
/** STATUS.flags bit 3: the "ESP update in progress" record is set right now. */
export const STATUS_FLAG_WRITE_RECORD = 1 << 3;
/** EXIT kind byte: 0 leaves the in-progress record alone, 1 asserts every region was verified and clears it. */
export const EXIT_NORMAL = 0;
export const EXIT_VERIFIED = 1;
/** ROM_RESP: 4-byte header (state, err, len le16) and up to 160 bytes of decoded ROM packet. */
export const ROM_RESP_MAX = 4 + 160;
export const PRECHECK_MAX = 1024;

/**
 * SET_UI phase byte (firmware/src/esp_updater_logic.h PL_ESP_UPD_PHASE_*). WRITING suspends the idle
 * timeout, but only up to a 180 s silence bound: a host that vanishes mid-write is abandoned by the board.
 */
export const UI_PHASE = { ready: 0, checking: 1, writing: 2, verifying: 3, done: 4, failed: 5 } as const;

export type StrapMode = "normal" | "download";

/** ROM_RESP state byte. */
const STATE_BUSY = 1;
const STATE_DONE = 2;
/** err 22: the ROM answered with a failure status; the packet is returned so the caller can read its code. */
const ERR_ROM_STATUS = 22;

export const PROXY_ERRORS: Record<number, string> = {
  1: "bad_length",
  2: "op_not_allowed",
  3: "bad_checksum",
  4: "bad_arg",
  5: "region",
  6: "no_precheck",
  7: "first_block_mismatch",
  8: "no_session",
  9: "bad_seq",
  10: "end_reboot_refused",
  11: "pc_length",
  12: "pc_magic",
  13: "pc_chip",
  14: "pc_appdesc",
  15: "pc_project",
  16: "pc_baud",
  20: "rom_timeout",
  21: "rom_bad_frame",
  22: "rom_status",
  23: "no_coprocessor",
  24: "busy",
  25: "bad_straps",
  26: "record",
};

/** The updater firmware (not the ESP32) refused or failed a request. */
export class UpdaterError extends Error {
  readonly code: number;
  constructor(message: string, code: number) {
    super(message);
    this.code = code;
  }
}

export interface ControlPipe {
  /** CLASS/interface IN, index 0. Rejects on a stall. */
  in(request: number, value: number, length: number): Promise<Uint8Array>;
  /** CLASS/interface OUT, index 0. Rejects on a stall. */
  out(request: number, value: number, data?: Uint8Array): Promise<void>;
}

export interface UpdaterStatus {
  ver: number;
  phase: number;
  lastError: number;
  flags: number;
  uiPct: number;
  uiText: number;
  uptimeMs: number;
  idleMs: number;
  timeoutMs: number;
  requests: number;
  chipMagic: number;
  hasEsp32: boolean;
  /** The board came up in updater mode by itself because an update was interrupted. */
  recoveryBoot: boolean;
  /** The in-progress record is set: the chip may hold a partial image. */
  writeRecord: boolean;
}

export function decodeUpdaterStatus(b: Uint8Array): UpdaterStatus | null {
  if (b.length < STATUS_LEN) return null;
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
  return {
    ver: b[0],
    phase: b[1],
    lastError: b[2],
    flags: b[3],
    uiPct: b[4],
    uiText: b[5],
    uptimeMs: v.getUint32(8, true),
    idleMs: v.getUint32(12, true),
    timeoutMs: v.getUint32(16, true),
    requests: v.getUint32(20, true),
    chipMagic: v.getUint32(24, true),
    hasEsp32: (b[3] & STATUS_FLAG_HAS_ESP32) !== 0,
    recoveryBoot: (b[3] & STATUS_FLAG_RECOVERY_BOOT) !== 0,
    writeRecord: (b[3] & STATUS_FLAG_WRITE_RECORD) !== 0,
  };
}

const proxyName = (code: number): string => PROXY_ERRORS[code] ?? `code ${code}`;

export interface UpdaterLinkOptions {
  pollMs?: number;
  sleep?: (ms: number) => Promise<void>;
  /** Margin over the ROM timeout the proxy already enforces, before the browser gives up polling. */
  graceMs?: number;
}

/** `EspRomLink` over the updater wire, plus the requests that are not ROM commands. */
export class UpdaterLink implements EspRomLink {
  private readonly pipe: ControlPipe;
  private readonly pollMs: number;
  private readonly grace: number;
  private readonly sleep: (ms: number) => Promise<void>;

  constructor(pipe: ControlPipe, opts: UpdaterLinkOptions = {}) {
    this.pipe = pipe;
    this.pollMs = opts.pollMs ?? 10;
    this.grace = opts.graceMs ?? 3000;
    this.sleep = opts.sleep ?? ((ms) => new Promise((r) => setTimeout(r, ms)));
  }

  async status(): Promise<UpdaterStatus> {
    const s = decodeUpdaterStatus(await this.pipe.in(REQ_STATUS, 0, STATUS_LEN));
    if (!s || s.ver !== STATUS_VER) throw new UpdaterError("The board is not running a compatible updater (status format).", -1);
    return s;
  }

  /** Waits for the job the last OUT started; returns the decoded ROM packet. */
  private async result(timeoutMs: number, what: string): Promise<Uint8Array> {
    const deadline = Date.now() + timeoutMs + this.grace;
    for (;;) {
      const raw = await this.pipe.in(REQ_ROM_RESP, 0, ROM_RESP_MAX);
      if (raw.length < 4) throw new UpdaterError(`The board's reply to ${what} was cut short.`, -1);
      const [state, err] = raw;
      const len = raw[2] | (raw[3] << 8);
      if (state === STATE_BUSY) {
        if (Date.now() > deadline) throw new UpdaterError(`The board did not finish ${what} in time.`, 24);
        await this.sleep(this.pollMs);
        continue;
      }
      const body = raw.slice(4, 4 + len);
      if (state === STATE_DONE) return body;
      if (err === ERR_ROM_STATUS && body.length > 0) return body; // parseReply turns it into the ROM's own error
      throw new UpdaterError(`The board refused ${what}: ${proxyName(err)}.`, err);
    }
  }

  /**
   * Drives the device's screen. Never throws (the screen is cosmetic) but reports whether the board took
   * it: false means the transfer failed. Callers that need the board to know the phase (the final
   * done/failed) check it; the progress ticks ignore it because the next ROM transfer fails just as loudly.
   */
  async setUi(phase: number, pct: number, text = 0): Promise<boolean> {
    try {
      await this.pipe.out(REQ_SET_UI, 0, new Uint8Array([phase, Math.max(0, Math.min(100, Math.round(pct))), text]));
      return true;
    } catch {
      return false;
    }
  }

  async straps(mode: StrapMode): Promise<void> {
    await this.pipe.out(REQ_STRAPS, mode === "download" ? 1 : 0);
    await this.result(5000, `the ${mode} reset`);
  }

  async transfer(request: Uint8Array, timeoutMs: number): Promise<Uint8Array> {
    await this.pipe.out(REQ_ROM_CMD, 0, request);
    return this.result(timeoutMs, `command 0x${request[1].toString(16)}`);
  }

  async precheck(firstBlock: Uint8Array): Promise<void> {
    if (firstBlock.length > PRECHECK_MAX) throw new UpdaterError("The first block is too long.", 11);
    await this.pipe.out(REQ_PRECHECK, 0, firstBlock);
    await this.result(3000, "the image check");
  }

  /**
   * Back to normal firmware. The board drops off the bus, so a transfer error is expected and ignored.
   * `verified` = every region matched its MD5 after the write: the board then clears its in-progress
   * record. Without it the record stays and the next boot comes back into updater mode.
   */
  async exit(verified = false): Promise<void> {
    try {
      await this.pipe.out(REQ_EXIT, 0, new Uint8Array([verified ? EXIT_VERIFIED : EXIT_NORMAL]));
    } catch {
      // The board resets while this transfer is in flight.
    }
  }
}
