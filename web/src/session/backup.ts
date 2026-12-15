// Backup / restore over iface 6 (bead pico-link-vu67.8; wire contract
// `.planning/design/2026-12-06-backup-wire-protocol.md`). Plain functions
// over a `Session`: every control transfer goes through
// `session.enqueueCommand`, so it shares the single-flight queue with
// telemetry polling and `LibraryController`. No UI state here (S7).
//
// Sequence numbers: each op first reads GET_OP_STATUS and uses `last.seq+1`,
// not the per-session counter in `hostOp.ts` (library and radio). The two can
// hand out the same `seq`; that is safe because both match replies on `seq`
// AND `op`, and ops 14..20 are only ever sent from here.
import { backupFileName, buildBackupFile } from "../proto/backupFile";
import type { BackupFile, LoadedBackup } from "../proto/backupFile";
import { BACKUP_MAX_LEN, RESTORE_MAX_TOTAL_LEN, crc32 } from "../proto/backup";
import { opMaskSupports } from "../proto/info";
import {
  HOST_OP_BACKUP_PREPARE,
  HOST_OP_RESTORE_ABORT,
  HOST_OP_RESTORE_APPLY,
  HOST_OP_RESTORE_BEGIN,
  HOST_OP_RESTORE_CHUNK,
  HOST_OP_RESTORE_PLAN,
  HOST_OP_RESTORE_STATUS,
  OpError,
  RESTORE_CHUNK_MAX,
  decodeBackupPrepareResult,
  decodeOpStatus,
  decodeRestorePlan,
  decodeRestoreStatus,
  decodeStoreFullCounts,
  encodeBackupPrepareRequest,
  encodeRestoreAbortRequest,
  encodeRestoreApplyRequest,
  encodeRestoreBeginRequest,
  encodeRestoreChunkRequest,
  encodeRestorePlanRequest,
  encodeRestoreStatusRequest,
} from "../proto/ops";
import type { DeviceDecision, OpStatus, RestorePlan, RestoreStatus } from "../proto/ops";
import { PL_CFG_REQ_GET_BACKUP, PL_CFG_REQ_GET_OP_STATUS, PL_CFG_REQ_HOST_OP } from "../transport/types";
import type { Session } from "./session";

/** op_mask bits the page needs: 14..=20. */
const BACKUP_OPS = [HOST_OP_BACKUP_PREPARE, HOST_OP_RESTORE_BEGIN, HOST_OP_RESTORE_CHUNK, HOST_OP_RESTORE_PLAN, HOST_OP_RESTORE_APPLY, HOST_OP_RESTORE_ABORT, HOST_OP_RESTORE_STATUS];

export const BACKUP_PAGE_LEN = 512;

export type BackupFailure =
  /** Firmware has no backup ops (op_mask bits 14-20): "update firmware on this board". */
  | { kind: "unavailable" }
  /** No result within the op timeout. */
  | { kind: "timeout" }
  /** A control transfer threw (unplugged / stalled): re-run the same file, it is safe to repeat. */
  | { kind: "transport"; message: string }
  /** Stores not loaded yet. */
  | { kind: "notReady" }
  /** `editor`: device effects editor open; `device`: pairing wizard / connect in flight / a restore applying. */
  | { kind: "busy"; reason: "editor" | "device" }
  /** Staging lost (aborted, lease expired, already applying): start over. */
  | { kind: "noSession" }
  /** Library changed since PLAN: re-plan. */
  | { kind: "conflict" }
  /** Nothing can be applied until this many effects are deleted / devices forgotten. */
  | { kind: "storeFull"; effectsOver: number; devicesOver: number }
  /** Strict validation refused a record. `section`: 2 effects, 3 devices, or null for the whole image. */
  | { kind: "invalidContent"; error: OpError; section: "effects" | "devices" | null; index: number; band: number; value: number }
  /** Downloaded bytes do not match the device's length/crc. */
  | { kind: "crcMismatch" }
  /** The device answered with something this layer cannot parse, or a short download. */
  | { kind: "badReply" }
  /** Any other device refusal. */
  | { kind: "rejected"; error: OpError };

export type Result<T> = { ok: true; value: T } | { ok: false; failure: BackupFailure };

export interface BackupOptions {
  /** Delay between GET_OP_STATUS polls. Default 15ms. */
  opStatusPollMs?: number;
  /** Wait for an op to leave `state == none`. Default 3000ms. */
  opStatusTimeoutMs?: number;
  /** RESTORE_STATUS poll interval while applying. Default 100ms. */
  applyPollMs?: number;
  /** Give up on apply completing. Default 15000ms (device itself fails stragglers after 5 s). */
  applyTimeoutMs?: number;
  now?: () => number;
}

const DEFAULTS = { opStatusPollMs: 15, opStatusTimeoutMs: 3000, applyPollMs: 100, applyTimeoutMs: 15_000 };

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

function ok<T>(value: T): Result<T> {
  return { ok: true, value };
}

function fail<T>(failure: BackupFailure): Result<T> {
  return { ok: false, failure };
}

/** `true` when GET_INFO says this firmware has every backup op. */
export function backupAvailable(session: Session): boolean {
  // Backup carries pairing state and stays on the cable (BLE design section 4).
  if (session.transport.kind !== "usb") return false;
  const v2 = session.statusStore.getSnapshot().info?.v2;
  return !!v2 && v2.opProto > 0 && BACKUP_OPS.every((op) => opMaskSupports(v2.opMask, op));
}

const VALIDATION_ERRORS: OpError[] = [OpError.InvalidRequest, OpError.BlobVersion, OpError.BandCount, OpError.ReservedBandKind, OpError.NameInvalid, OpError.NameTaken, OpError.GainRange, OpError.FreqRange, OpError.QRange, OpError.PreampRange];

function failureFromStatus(s: OpStatus): BackupFailure {
  switch (s.error) {
    case OpError.NotReady:
      return { kind: "notReady" };
    case OpError.EditorOpen:
      return { kind: "busy", reason: "editor" };
    case OpError.DeviceBusy:
      return { kind: "busy", reason: "device" };
    case OpError.NoSession:
      return { kind: "noSession" };
    case OpError.Conflict:
      return { kind: "conflict" };
    case OpError.StoreFull: {
      const c = decodeStoreFullCounts(s.payload);
      return c ? { kind: "storeFull", effectsOver: c.effectsOver, devicesOver: c.devicesOver } : { kind: "badReply" };
    }
    default:
      if (VALIDATION_ERRORS.includes(s.error)) {
        const section = s.effectId === 2 ? "effects" : s.effectId === 3 ? "devices" : null;
        return { kind: "invalidContent", error: s.error, section, index: s.line, band: s.band, value: s.value };
      }
      return { kind: "rejected", error: s.error };
  }
}

class Runner {
  private readonly o: Required<Omit<BackupOptions, "now">>;
  private readonly now: () => number;

  private readonly session: Session;

  constructor(session: Session, options: BackupOptions) {
    this.session = session;
    this.o = { ...DEFAULTS, ...options };
    this.now = options.now ?? (() => performance.now());
  }

  /** Sends one HOST_OP and waits for its result. Transport errors become `transport` failures. */
  async op(opCode: number, build: (seq: number) => Uint8Array): Promise<Result<OpStatus>> {
    try {
      const status = await this.session.enqueueCommand(async () => {
        const t = this.session.transport;
        const lastView = await t.controlIn(PL_CFG_REQ_GET_OP_STATUS, 0, 256);
        const last = decodeOpStatus(new Uint8Array(lastView.buffer, lastView.byteOffset, lastView.byteLength));
        const seq = ((last?.seq ?? 0) + 1) & 0xff;
        await t.controlOut(PL_CFG_REQ_HOST_OP, 0, build(seq));
        const deadline = this.now() + this.o.opStatusTimeoutMs;
        for (;;) {
          const view = await t.controlIn(PL_CFG_REQ_GET_OP_STATUS, 0, 256);
          const s = decodeOpStatus(new Uint8Array(view.buffer, view.byteOffset, view.byteLength));
          if (s && s.seq === seq && s.op === opCode && s.state !== "none") return s;
          if (this.now() >= deadline) return "timeout" as const;
          await sleep(this.o.opStatusPollMs);
        }
      });
      if (status === "timeout") return fail({ kind: "timeout" });
      if (status.state === "rejected") return fail(failureFromStatus(status));
      return ok(status);
    } catch (e) {
      return fail({ kind: "transport", message: e instanceof Error ? e.message : String(e) });
    }
  }

  async page(offset: number): Promise<Result<Uint8Array>> {
    try {
      const bytes = await this.session.enqueueCommand(async () => {
        const v = await this.session.transport.controlIn(PL_CFG_REQ_GET_BACKUP, offset, BACKUP_PAGE_LEN);
        return new Uint8Array(v.buffer.slice(v.byteOffset, v.byteOffset + v.byteLength));
      });
      return ok(bytes);
    } catch (e) {
      return fail({ kind: "transport", message: e instanceof Error ? e.message : String(e) });
    }
  }
}

// --- Export ------------------------------------------------------------------

/** One prepare + paged download + crc check. */
async function downloadOnce(r: Runner): Promise<Result<Uint8Array>> {
  const prep = await r.op(HOST_OP_BACKUP_PREPARE, encodeBackupPrepareRequest);
  if (!prep.ok) return prep;
  const info = decodeBackupPrepareResult(prep.value.payload);
  if (!info || info.len === 0 || info.len > BACKUP_MAX_LEN) return fail({ kind: "badReply" });
  const image = new Uint8Array(info.len);
  let offset = 0;
  while (offset < info.len) {
    const page = await r.page(offset);
    if (!page.ok) return page;
    if (page.value.length === 0) return fail({ kind: "badReply" });
    const n = Math.min(page.value.length, info.len - offset);
    image.set(page.value.subarray(0, n), offset);
    offset += n;
  }
  if (crc32(image) !== info.crc32) return fail({ kind: "crcMismatch" });
  return ok(image);
}

/**
 * BACKUP_PREPARE, page GET_BACKUP 512 B at a time until `len`, verify the
 * whole-image crc32, wrap in the file envelope. A crc mismatch re-prepares
 * once (a re-prepare mid-download changes `backup_seq` and the published
 * bytes) before reporting `crcMismatch`. Read-only on the device.
 */
export async function backupExport(session: Session, options: BackupOptions = {}): Promise<Result<BackupFile>> {
  if (!backupAvailable(session)) return fail({ kind: "unavailable" });
  const r = new Runner(session, options);
  let res = await downloadOnce(r);
  if (!res.ok && res.failure.kind === "crcMismatch") res = await downloadOnce(r);
  if (!res.ok) return res;
  const firmware = session.statusStore.getSnapshot().info?.version ?? "";
  try {
    return ok(await buildBackupFile(res.value, { firmware }));
  } catch {
    return fail({ kind: "badReply" });
  }
}

export { backupFileName };

// --- Restore -------------------------------------------------------------------

export interface PlannedDevice {
  name: string;
  addr: string;
  /** Effect name the backup assigns, `null` = Off. */
  effect: string | null;
  decision: DeviceDecision;
  /** `true` when the headphones must be re-paired on this board. */
  needsPairing: boolean;
}

export interface RestorePlanSummary {
  plan: RestorePlan;
  planToken: number;
  devices: PlannedDevice[];
  /** Names of devices that need pairing after the restore. */
  needPairing: string[];
  /** The image came from newer firmware: this many items will not be restored. */
  skippedUnknown: number;
}

/** BEGIN, upload in chunks of at most 1000 B, PLAN. Aborts the staging session on any failure after BEGIN. */
export async function restorePlan(session: Session, backup: Pick<LoadedBackup & { ok: true }, "imageBytes" | "summary">, options: BackupOptions = {}): Promise<Result<RestorePlanSummary>> {
  if (!backupAvailable(session)) return fail({ kind: "unavailable" });
  const bytes = backup.imageBytes;
  if (bytes.length < 1 || bytes.length > RESTORE_MAX_TOTAL_LEN) return fail({ kind: "invalidContent", error: OpError.InvalidRequest, section: null, index: 0, band: 0, value: 0 });
  const r = new Runner(session, options);

  const abort = async <T>(f: Result<T>): Promise<Result<T>> => {
    await r.op(HOST_OP_RESTORE_ABORT, encodeRestoreAbortRequest);
    return f;
  };

  const begin = await r.op(HOST_OP_RESTORE_BEGIN, (seq) => encodeRestoreBeginRequest(seq, bytes.length, crc32(bytes)));
  // A timed-out BEGIN may still have been accepted late: free the staging buffer.
  if (!begin.ok) return begin.failure.kind === "timeout" ? abort(begin as Result<RestorePlanSummary>) : begin;

  for (let offset = 0; offset < bytes.length; offset += RESTORE_CHUNK_MAX) {
    const chunk = bytes.subarray(offset, Math.min(offset + RESTORE_CHUNK_MAX, bytes.length));
    const res = await r.op(HOST_OP_RESTORE_CHUNK, (seq) => encodeRestoreChunkRequest(seq, offset, chunk));
    if (!res.ok) return abort(res as Result<RestorePlanSummary>);
  }

  const planRes = await r.op(HOST_OP_RESTORE_PLAN, encodeRestorePlanRequest);
  if (!planRes.ok) return abort(planRes as Result<RestorePlanSummary>);
  const plan = decodeRestorePlan(planRes.value.payload);
  const imgDevices = backup.summary.devices;
  if (!plan || plan.deviceDecisions.length !== imgDevices.length) return abort(fail({ kind: "badReply" }));

  const devices: PlannedDevice[] = imgDevices.map((d, i) => {
    const decision = plan.deviceDecisions[i]!;
    return { name: d.name, addr: d.addr, effect: d.effect, decision, needsPairing: decision !== "updateBonded" };
  });
  return ok({ plan, planToken: plan.planToken, devices, needPairing: devices.filter((d) => d.needsPairing).map((d) => d.name), skippedUnknown: plan.skippedUnknown });
}

export interface RestoreOutcome {
  status: RestoreStatus;
  /** `failed > 0`: a partial restore. Re-run the same file; merge is idempotent. */
  partial: boolean;
}

/**
 * RESTORE_APPLY with the plan token, then polls RESTORE_STATUS until the
 * device reports `complete`. `onProgress` gets every status read. A refused
 * apply (stale token = `conflict`, lost staging = `noSession`, ...) is a
 * failure; echoes the device could not confirm come back as `partial`.
 */
export async function restoreApply(session: Session, planToken: number, options: BackupOptions & { onProgress?: (s: RestoreStatus) => void } = {}): Promise<Result<RestoreOutcome>> {
  if (!backupAvailable(session)) return fail({ kind: "unavailable" });
  const r = new Runner(session, options);
  const o = { ...DEFAULTS, ...options };
  const now = options.now ?? (() => performance.now());

  const apply = await r.op(HOST_OP_RESTORE_APPLY, (seq) => encodeRestoreApplyRequest(seq, planToken));
  if (!apply.ok) return apply;

  const deadline = now() + o.applyTimeoutMs;
  for (;;) {
    const st = await r.op(HOST_OP_RESTORE_STATUS, encodeRestoreStatusRequest);
    if (!st.ok) return st;
    const status = decodeRestoreStatus(st.value.payload);
    if (!status) return fail({ kind: "badReply" });
    options.onProgress?.(status);
    if (status.state === "complete") return ok({ status, partial: status.failed > 0 });
    // Anything but applying/complete after APPLY means staging was lost.
    if (status.state !== "applying") return fail({ kind: "noSession" });
    if (now() >= deadline) return fail({ kind: "timeout" });
    await sleep(o.applyPollMs);
  }
}

/** Drops the staging buffer and any finished result. */
export async function restoreAbort(session: Session, options: BackupOptions = {}): Promise<Result<void>> {
  if (!backupAvailable(session)) return fail({ kind: "unavailable" });
  const res = await new Runner(session, options).op(HOST_OP_RESTORE_ABORT, encodeRestoreAbortRequest);
  return res.ok ? ok(undefined) : res;
}

/** One RESTORE_STATUS read (for a page that resumes after reload). */
export async function restoreStatus(session: Session, options: BackupOptions = {}): Promise<Result<RestoreStatus>> {
  if (!backupAvailable(session)) return fail({ kind: "unavailable" });
  const res = await new Runner(session, options).op(HOST_OP_RESTORE_STATUS, encodeRestoreStatusRequest);
  if (!res.ok) return res;
  const status = decodeRestoreStatus(res.value.payload);
  return status ? ok(status) : fail({ kind: "badReply" });
}
