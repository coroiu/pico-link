// The device-management half of `FakeTransport`: the radio session state behind
// `GET_RADIO` and ops 7..13, mirroring the gates in
// `core/src/app/host_op_radio.rs`. With a `script` it also plays time forward
// (scan results arrive, connect steps advance and conclude); without one, tests
// drive it through the hooks.
import { emptyRadioSnapshot } from "../proto/radio";
import type { ConnectFailureReason, ConnectOutcomeResult, ConnectStep, RadioScanEntry, RadioSnapshot } from "../proto/radio";
import type { LibraryDevice, LibrarySnapshot } from "../proto/library";
import { HOST_OP_CONNECT, HOST_OP_CONNECT_CANCEL, HOST_OP_DISCONNECT, HOST_OP_FORGET, HOST_OP_SCAN_START, HOST_OP_SCAN_STOP, HOST_OP_SET_DEVICE_QUALITY, OpError } from "../proto/ops";

/** `op_mask` bits for ops 7..13. */
export const RADIO_OP_MASK =
  (1 << HOST_OP_SCAN_START) | (1 << HOST_OP_SCAN_STOP) | (1 << HOST_OP_CONNECT) | (1 << HOST_OP_DISCONNECT) | (1 << HOST_OP_FORGET) | (1 << HOST_OP_SET_DEVICE_QUALITY) | (1 << HOST_OP_CONNECT_CANCEL);

const MAX_PAIRED = 8;

export interface FakeRadioScript {
  now?: () => number;
  /** `SCAN_START` claims the scan at once; `discovering` turns true this much later, as on the dongle. */
  startDelayMs?: number;
  /** A scan result appears this often. */
  foundEveryMs: number;
  /** The inquiry ends after this long. */
  scanMs: number;
  /** Time spent in each connect step. */
  stepMs: number;
  /** Addresses whose connect attempts fail, and why. */
  fail?: Record<string, ConnectFailureReason>;
}

export type FakeRadioResult = { ok: true; word: number } | { ok: false; error: OpError };

/** The library the radio model reads and writes (paired devices live there). */
export interface FakeLibraryStore {
  get(): LibrarySnapshot;
  /** Replaces the paired devices and bumps `library_rev`. */
  setDevices(devices: LibraryDevice[]): void;
}

const addrOf = (req: Uint8Array): string =>
  Array.from(req.subarray(4, 10))
    .map((b) => b.toString(16).toUpperCase().padStart(2, "0"))
    .join(":");

const ok = (word = 0): FakeRadioResult => ({ ok: true, word });
const refuse = (error: OpError): FakeRadioResult => ({ ok: false, error });

export class FakeRadio {
  private state: RadioSnapshot = { ...emptyRadioSnapshot(1), storeReady: true };
  private candidates: RadioScanEntry[] = [];
  private scanSeq = 0;
  private attemptSeq = 0;
  private scanStartedAt = 0;
  private attemptStartedAt = 0;

  private readonly library: FakeLibraryStore;
  private readonly script: FakeRadioScript | undefined;

  constructor(library: FakeLibraryStore, script?: FakeRadioScript) {
    this.library = library;
    this.script = script;
  }

  private now(): number {
    return this.script?.now?.() ?? performance.now();
  }

  connectedAddr(): string | null {
    return this.library.get().devices.find((d) => d.connected)?.addr ?? null;
  }

  /** What the next scan reveals. */
  setCandidates(entries: RadioScanEntry[]): void {
    this.candidates = entries;
  }

  /** Overrides snapshot fields, e.g. `deviceWizardOpen` or a device-owned `attempt`. */
  patch(partial: Partial<RadioSnapshot>): void {
    this.commit(partial);
  }

  snapshot(): RadioSnapshot {
    this.tick();
    return { ...this.state, pairedFull: this.library.get().devices.length >= MAX_PAIRED };
  }

  private commit(partial: Partial<RadioSnapshot>): void {
    this.state = { ...this.state, ...partial, radioRev: this.state.radioRev + 1 };
  }

  private listed(entries: RadioScanEntry[]): RadioScanEntry[] {
    const paired = new Set(this.library.get().devices.map((d) => d.addr));
    return entries.map((e) => ({ ...e, alreadyPaired: paired.has(e.addr) }));
  }

  private tick(): void {
    const script = this.script;
    if (!script) return;
    const now = this.now();
    if (!this.state.discovering && this.state.scanOwner === "host" && now >= this.scanStartedAt) this.commit({ discovering: true });
    if (this.state.discovering && this.state.scanOwner === "host") {
      const elapsed = now - this.scanStartedAt;
      const count = Math.min(this.candidates.length, Math.floor(elapsed / script.foundEveryMs));
      if (count !== this.state.scan.length) this.commit({ scan: this.listed(this.candidates.slice(0, count)), scanTotalAudio: count });
      // The list outlives the inquiry, as it does in core.
      if (elapsed >= script.scanMs) this.commit({ discovering: false, scanOwner: "none" });
    }
    const attempt = this.state.attempt;
    if (attempt && attempt.initiator === "host") {
      const isNew = !this.library.get().devices.some((d) => d.addr === attempt.addr);
      const steps: ConnectStep[] = [
        ...(this.connectedAddr() ? (["disconnecting"] as const) : []),
        "connecting",
        ...(isNew ? (["pairing"] as const) : []),
        "settingUpAudio",
        "negotiatingCodec",
      ];
      const index = Math.floor((now - this.attemptStartedAt) / script.stepMs);
      const reason = script.fail?.[attempt.addr];
      // A failing attempt stops at its second-to-last step.
      if (reason !== undefined && index >= steps.length - 1) this.resolve("failed", reason);
      else if (index >= steps.length) this.resolve("ok");
      else if (attempt.step !== steps[index]) this.commit({ attempt: { ...attempt, step: steps[index] } });
    }
  }

  /** Concludes the in-flight attempt the way the dongle's connect result would. */
  resolve(result: ConnectOutcomeResult, reason?: ConnectFailureReason): void {
    const attempt = this.state.attempt;
    if (!attempt) return;
    this.commit({
      connecting: false,
      attempt: undefined,
      lastOutcome: { seq: attempt.seq, addr: attempt.addr, result, reason: result === "failed" ? reason : undefined },
    });
    if (result !== "ok" && result !== "okDegraded") return;
    const devices = this.library.get().devices;
    const name = this.candidates.find((c) => c.addr === attempt.addr)?.name ?? "";
    const known = devices.some((d) => d.addr === attempt.addr) ? devices : [...devices, { addr: attempt.addr, name, presetId: 0, connected: false, codecs: 0b1_1110, codecPin: 0 }];
    this.library.setDevices(known.map((d) => ({ ...d, connected: d.addr === attempt.addr })));
  }

  private busyForNewChoice(): boolean {
    return this.state.deviceWizardOpen || this.state.attempt?.initiator === "device";
  }

  private busy(): boolean {
    const attempt = this.state.attempt;
    return this.state.deviceWizardOpen || (attempt !== undefined && attempt.initiator !== "host");
  }

  private stopScan(): void {
    if (this.state.discovering || this.state.scanOwner === "host") this.commit({ discovering: false, scanOwner: "none" });
  }

  handle(op: number, req: Uint8Array): FakeRadioResult {
    this.tick();
    const devices = this.library.get().devices;
    switch (op) {
      case HOST_OP_SCAN_START: {
        if (devices.length >= MAX_PAIRED) return refuse(OpError.PairedFull);
        if (this.busyForNewChoice()) return refuse(OpError.DeviceBusy);
        if (this.state.attempt?.initiator === "host") return refuse(OpError.RadioBusy);
        if (this.state.discovering && this.state.scanOwner === "host") return ok(this.state.scanSeq);
        this.scanSeq = (this.scanSeq + 1) & 0xffff;
        const delay = this.script?.startDelayMs ?? 0;
        this.scanStartedAt = this.now() + delay;
        // Without a script every candidate is listed at once.
        const scan = this.script ? [] : this.listed(this.candidates);
        this.commit({ attempt: undefined, connecting: false, discovering: delay === 0, scanOwner: "host", scanSeq: this.scanSeq, scan, scanTotalAudio: scan.length });
        return ok(this.scanSeq);
      }
      case HOST_OP_SCAN_STOP: {
        if (!this.state.discovering) return ok();
        if (this.state.scanOwner === "device") return refuse(OpError.DeviceBusy);
        this.stopScan();
        return ok();
      }
      case HOST_OP_CONNECT: {
        const addr = addrOf(req);
        if (addr === this.connectedAddr()) return ok(0);
        if (this.busyForNewChoice()) return refuse(OpError.DeviceBusy);
        if (this.state.attempt?.initiator === "host") return refuse(OpError.RadioBusy);
        const paired = devices.some((d) => d.addr === addr);
        if (!paired && !this.candidates.some((c) => c.addr === addr)) return refuse(OpError.UnknownDevice);
        if (!paired && devices.length >= MAX_PAIRED) return refuse(OpError.PairedFull);
        this.stopScan();
        this.attemptSeq = (this.attemptSeq + 1) & 0xffff;
        this.attemptStartedAt = this.now();
        this.commit({ connecting: true, attempt: { seq: this.attemptSeq, addr, initiator: "host", step: undefined, retries: 0 } });
        return ok(this.attemptSeq);
      }
      case HOST_OP_CONNECT_CANCEL: {
        const attempt = this.state.attempt;
        if (!attempt || attempt.addr !== addrOf(req)) return ok();
        if (attempt.initiator !== "host") return refuse(OpError.DeviceBusy);
        this.resolve("cancelled");
        return ok();
      }
      case HOST_OP_DISCONNECT: {
        const addr = addrOf(req);
        if (this.busy()) return refuse(OpError.DeviceBusy);
        if (addr !== this.connectedAddr()) return refuse(OpError.NotConnected);
        this.library.setDevices(devices.map((d) => ({ ...d, connected: false })));
        return ok();
      }
      case HOST_OP_FORGET: {
        const addr = addrOf(req);
        if (!devices.some((d) => d.addr === addr)) return refuse(OpError.UnknownDevice);
        if (this.state.attempt?.addr === addr) return refuse(OpError.DeviceBusy);
        this.library.setDevices(devices.filter((d) => d.addr !== addr));
        this.commit({ scan: this.listed(this.state.scan) });
        return ok();
      }
      case HOST_OP_SET_DEVICE_QUALITY: {
        if (!devices.some((d) => d.addr === addrOf(req))) return refuse(OpError.UnknownDevice);
        const quality = req[10];
        if (quality < 1 || quality > 4) return refuse(OpError.InvalidRequest);
        this.library.setDevices(devices.map((d) => (d.addr === addrOf(req) ? { ...d, ldacQuality: quality } : d)));
        return ok();
      }
      default:
        return refuse(OpError.UnknownOp);
    }
  }
}
