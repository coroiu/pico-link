// The updater-mode wire, in front of `FakeEspRom`, for tests: the control
// requests of firmware/src/esp_updater.c (STATUS, STRAPS, ROM_CMD / ROM_RESP
// polling, PRECHECK, EXIT) with the proxy rule that ROM_CMD needs the download
// straps. Errors the real proxy reports come back as FAIL states, not throws.
import type { FakeEspRom } from "./fakeEspRom";
import { FakeProxyRefusal } from "./fakeEspRom";
import { REQ_EXIT, REQ_PRECHECK, REQ_SET_UI, REQ_ROM_CMD, REQ_ROM_RESP, REQ_STATUS, REQ_STRAPS, STATUS_LEN } from "./updaterLink";
import type { ControlPipe } from "./updaterLink";

const ERR_OP_NOT_ALLOWED = 2;
const ERR_ROM_TIMEOUT = 20;
const ERR_BAD_STRAPS = 25;
const ERR_PRECHECK = 14;

export class FakeUpdaterPipe implements ControlPipe {
  /** Every request seen, in order. */
  readonly log: { request: number; value: number; length: number }[] = [];
  straps: "normal" | "download" = "normal";
  exited = false;
  /** SET_UI calls: phase, pct, text. */
  readonly ui: { phase: number; pct: number; text: number }[] = [];
  /** The pipe dies (USB error on every request) after this many OUT requests; null = never. */
  dieAfterOuts: number | null = null;
  private outs = 0;
  private dead = false;
  hasEsp32 = true;
  /** The firmware's in-progress record: set by the first FLASH_BEGIN, cleared by EXIT kind 1. */
  recordSet = false;
  recoveryBoot = false;
  /** The kind byte of the last EXIT, or null. */
  exitKind: number | null = null;
  /** ROM_RESP answers BUSY this many times per job. */
  busyPolls = 1;
  /** A STATUS version other than 1 makes the link refuse the board. */
  statusVer = 1;

  private pending: { state: number; err: number; body: Uint8Array } | null = null;
  private busyLeft = 0;
  private readonly rom: FakeEspRom;

  constructor(rom: FakeEspRom) {
    this.rom = rom;
  }

  private start(state: number, err: number, body: Uint8Array = new Uint8Array(0)): void {
    this.pending = { state, err, body };
    this.busyLeft = this.busyPolls;
  }

  async in(request: number, value: number, length: number): Promise<Uint8Array> {
    this.log.push({ request, value, length });
    if (this.dead) throw new Error("fake updater: device gone");
    if (request === REQ_STATUS) {
      const out = new Uint8Array(STATUS_LEN);
      out[0] = this.statusVer;
      out[3] = (this.hasEsp32 ? 1 : 0) | (this.recoveryBoot ? 4 : 0) | (this.recordSet ? 8 : 0);
      return out;
    }
    if (request === REQ_ROM_RESP) {
      if (!this.pending) return new Uint8Array([0, 0, 0, 0]);
      if (this.busyLeft > 0) {
        this.busyLeft--;
        return new Uint8Array([1, 0, 0, 0]);
      }
      const { state, err, body } = this.pending;
      const out = new Uint8Array(4 + body.length);
      out.set([state, err, body.length & 0xff, body.length >> 8]);
      out.set(body, 4);
      return out;
    }
    throw new Error(`fake updater: IN 0x${request.toString(16)} stalls`);
  }

  async out(request: number, value: number, data = new Uint8Array(0)): Promise<void> {
    this.log.push({ request, value, length: data.length });
    if (this.dieAfterOuts !== null && this.outs++ >= this.dieAfterOuts) this.dead = true;
    if (this.dead) throw new Error("fake updater: device gone");
    switch (request) {
      case REQ_STRAPS:
        this.straps = value === 1 ? "download" : "normal";
        this.start(2, 0);
        return;
      case REQ_ROM_CMD: {
        if (this.straps !== "download") return this.start(3, ERR_BAD_STRAPS);
        if (data[1] === 0x02) this.recordSet = true; // the proxy writes the record before the first FLASH_BEGIN reaches the ROM
        try {
          const reply = await this.rom.transfer(data);
          // A failed ROM status is returned with the packet (err 22), as the proxy does.
          const failed = romFailed(reply);
          return this.start(failed ? 3 : 2, failed ? 22 : 0, reply);
        } catch (e) {
          if (e instanceof FakeProxyRefusal) return this.start(3, ERR_OP_NOT_ALLOWED);
          return this.start(3, ERR_ROM_TIMEOUT);
        }
      }
      case REQ_PRECHECK:
        try {
          await this.rom.precheck(data);
          return this.start(2, 0);
        } catch {
          return this.start(3, ERR_PRECHECK);
        }
      case REQ_SET_UI:
        this.ui.push({ phase: data[0], pct: data[1], text: data[2] });
        return;
      case REQ_EXIT:
        this.exited = true;
        this.exitKind = data[0];
        if (data[0] === 1) this.recordSet = false;
        return;
      default:
        throw new Error(`fake updater: OUT 0x${request.toString(16)} stalls`);
    }
  }
}

/** The ROM's status bytes are the last four of the payload; the first is the failure flag. */
function romFailed(packet: Uint8Array): boolean {
  const size = packet[2] | (packet[3] << 8);
  return size >= 4 && packet[8 + size - 4] !== 0;
}
