// A scripted device for the backup/restore ops (14-20 + GET_BACKUP), for
// tests and the S7 dev page. Extends `FakeTransport` (GET_INFO/telemetry/
// library ops unchanged) and models only what the wire contract pins down:
// prepare/serve by offset, BEGIN/CHUNK staging with crc + range checks,
// PLAN refusals, APPLY token check, RESTORE_STATUS progress. What PLAN
// *computes* (decisions, counts) and how apply progresses are scripted by
// the caller -- tests feed bytes captured from core's real fixtures -- the
// fake does not re-implement core's merge.
import { HOST_OP_BACKUP_PREPARE, HOST_OP_RESTORE_ABORT, HOST_OP_RESTORE_APPLY, HOST_OP_RESTORE_BEGIN, HOST_OP_RESTORE_CHUNK, HOST_OP_RESTORE_PLAN, HOST_OP_RESTORE_STATUS, OpError, decodeRestorePlan, encodeOpStatusForTest } from "../proto/ops";
import type { OpStatus } from "../proto/ops";
import { crc32 } from "../proto/backup";
import { FakeTransport } from "./fake";
import type { FakeTransportOptions } from "./fake";
import { PL_CFG_REQ_GET_BACKUP, PL_CFG_REQ_GET_OP_STATUS, PL_CFG_REQ_HOST_OP, TransportError } from "./types";

/** Bits 1..=6 (library) plus 14..=20 (backup), like firmware's `PL_CFG_OP_MASK` once S5 lands. */
export const BACKUP_FAKE_OP_MASK = 0x7e | (0x7f << 14);

export interface FakeBackupOptions extends Omit<FakeTransportOptions, "enableLibrary"> {
  /** The image BACKUP_PREPARE publishes. Omit for a device with nothing to export. */
  image?: Uint8Array;
  /** Replaces PLAN's reply once staging checks pass (error/payload/line/effectId...). Required to get a successful PLAN. */
  planStatus?: Partial<Pick<OpStatus, "state" | "error" | "effectId" | "line" | "band" | "value" | "payload">>;
  /** RESTORE_STATUS payloads, one per read; the last repeats. Defaults to a single `complete, 0/0`. */
  restoreStatuses?: Uint8Array[];
  /** Force the Nth (0-based) GET_BACKUP read to flip a byte once (a re-prepare race). */
  corruptFirstDownload?: boolean;
  /** Drop the op_mask bits for 14-20 (old firmware). */
  withoutBackupOps?: boolean;
}

type RestoreState = "idle" | "receiving" | "planned" | "applying" | "complete";

export class FakeBackupDevice extends FakeTransport {
  /** Every HOST_OP request body received, in order. */
  readonly requests: Uint8Array[] = [];
  private image: Uint8Array | undefined;
  private backupSeq = 0;
  private published: Uint8Array | undefined;
  private staging: { total: number; crc: number; buf: Uint8Array; have: boolean[] } | undefined;
  private planToken: number | undefined;
  private restoreState: RestoreState = "idle";
  private statusReads = 0;
  private corruptNext: boolean;
  private status: OpStatus | undefined;
  private readonly bopts: FakeBackupOptions;

  constructor(options: FakeBackupOptions = {}) {
    super({
      ...options,
      enableLibrary: true,
      info: options.info ?? { infoVer: 2, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "fake-1.0", v2: { libProto: 1, opProto: 1, mailboxLen: 1024, opMask: options.withoutBackupOps ? 0x7e : BACKUP_FAKE_OP_MASK, libraryMaxLen: 1536 } },
    });
    this.bopts = options;
    this.image = options.image;
    this.corruptNext = options.corruptFirstDownload ?? false;
  }

  override async controlIn(bRequest: number, wValue: number, length: number): Promise<DataView> {
    if (bRequest === PL_CFG_REQ_GET_BACKUP) {
      await super.controlIn(PL_CFG_REQ_GET_OP_STATUS, 0, 1); // open/stall checks + latency
      const img = this.published;
      if (!img) throw new TransportError("fake: GET_BACKUP before prepare");
      const out = img.slice(wValue, Math.min(wValue + length, img.length));
      if (this.corruptNext && out.length > 0) {
        this.corruptNext = false;
        out[0] ^= 0xff;
      }
      return new DataView(out.buffer);
    }
    if (bRequest === PL_CFG_REQ_GET_OP_STATUS && this.status) {
      await super.controlIn(bRequest, wValue, length);
      return new DataView(encodeOpStatusForTest(this.status).slice(0, length).buffer);
    }
    return super.controlIn(bRequest, wValue, length);
  }

  override async controlOut(bRequest: number, wValue: number, bytes: Uint8Array): Promise<void> {
    const op = bytes[1] ?? 0;
    if (bRequest === PL_CFG_REQ_HOST_OP && op >= HOST_OP_BACKUP_PREPARE && op <= HOST_OP_RESTORE_STATUS) {
      await super.controlOut(0xff, wValue, bytes); // open/stall checks + latency, no-op handler
      this.requests.push(bytes.slice());
      this.handle(bytes);
      return;
    }
    return super.controlOut(bRequest, wValue, bytes);
  }

  private reply(req: Uint8Array, error: OpError, payload: Uint8Array = new Uint8Array(0), extra: Partial<OpStatus> = {}): void {
    this.status = { opProto: 1, seq: req[2]!, op: req[1]!, state: error === OpError.None ? "done" : "rejected", error, effectId: 0, libraryRev: 1, persistedSeq: 0, line: 0, band: 0, value: 0, payload, ...extra };
  }

  private handle(req: Uint8Array): void {
    const view = new DataView(req.buffer, req.byteOffset, req.byteLength);
    const applying = this.restoreState === "applying";
    switch (req[1]) {
      case HOST_OP_BACKUP_PREPARE: {
        if (applying) return this.reply(req, OpError.DeviceBusy);
        if (!this.image) return this.reply(req, OpError.NotReady);
        this.backupSeq++;
        this.published = this.image.slice();
        const p = new Uint8Array(8);
        const v = new DataView(p.buffer);
        v.setUint16(0, this.image.length, true);
        v.setUint32(2, crc32(this.image), true);
        v.setUint16(6, this.backupSeq, true);
        return this.reply(req, OpError.None, p);
      }
      case HOST_OP_RESTORE_BEGIN: {
        if (applying) return this.reply(req, OpError.DeviceBusy);
        const total = view.getUint16(4, true);
        if (total < 1 || total > 4096) return this.reply(req, OpError.InvalidRequest);
        this.staging = { total, crc: view.getUint32(6, true), buf: new Uint8Array(total), have: new Array<boolean>(total).fill(false) };
        this.planToken = undefined;
        this.restoreState = "receiving";
        return this.reply(req, OpError.None);
      }
      case HOST_OP_RESTORE_CHUNK: {
        if (!this.staging || applying) return this.reply(req, OpError.NoSession);
        const offset = view.getUint16(4, true);
        const data = req.subarray(6);
        if (data.length < 1 || data.length > 1000 || offset + data.length > this.staging.total) return this.reply(req, OpError.InvalidRequest);
        this.staging.buf.set(data, offset);
        this.staging.have.fill(true, offset, offset + data.length);
        this.planToken = undefined;
        this.restoreState = "receiving";
        return this.reply(req, OpError.None);
      }
      case HOST_OP_RESTORE_PLAN: {
        const s = this.staging;
        if (!s || applying) return this.reply(req, OpError.NoSession);
        if (s.have.includes(false) || crc32(s.buf) !== s.crc) return this.reply(req, OpError.InvalidRequest);
        const scripted = this.bopts.planStatus;
        if (!scripted) return this.reply(req, OpError.InvalidRequest);
        const error = scripted.error ?? OpError.None;
        this.reply(req, error, scripted.payload ?? new Uint8Array(0), { effectId: scripted.effectId ?? 0, line: scripted.line ?? 0, band: scripted.band ?? 0, value: scripted.value ?? 0 });
        if (error === OpError.None) {
          this.planToken = decodeRestorePlan(scripted.payload ?? new Uint8Array(0))?.planToken;
          this.restoreState = "planned";
        }
        return;
      }
      case HOST_OP_RESTORE_APPLY: {
        if (applying) return this.reply(req, OpError.DeviceBusy);
        if (this.planToken === undefined) return this.reply(req, OpError.NoSession);
        if (view.getUint16(4, true) !== this.planToken) return this.reply(req, OpError.Conflict);
        this.restoreState = "applying";
        this.statusReads = 0;
        this.staging = undefined;
        return this.reply(req, OpError.None);
      }
      case HOST_OP_RESTORE_ABORT: {
        if (applying) return this.reply(req, OpError.DeviceBusy);
        this.staging = undefined;
        this.planToken = undefined;
        this.restoreState = "idle";
        return this.reply(req, OpError.None);
      }
      case HOST_OP_RESTORE_STATUS: {
        const list = this.bopts.restoreStatuses ?? [Uint8Array.of(4, 0, 0, 0, 0, 0)];
        const payload = this.restoreState === "applying" ? list[Math.min(this.statusReads++, list.length - 1)]! : Uint8Array.of(["idle", "receiving", "planned", "applying", "complete"].indexOf(this.restoreState), 0, 0, 0, 0, 0);
        if (this.restoreState === "applying" && payload[0] === 4) this.restoreState = "complete";
        return this.reply(req, OpError.None, payload);
      }
    }
  }
}
