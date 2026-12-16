// The USB audio mode (UAC2 "Standard" / UAC1 "Compatible") switch, per `.planning/design/2026-12-15-usb-mode-ux.md` 3.4-3.6.
//
// One controller outlives sessions, like the update controllers: the switch restarts the dongle, so the session that
// sent the op is gone before the answer arrives. It also holds the firmware's one-shot `last_result`, which the first
// full GET_INFO read clears -- the session reads that before any card renders.
import { HOST_OP_SET_USB_CLASS } from "../proto/ops";
import { opMaskSupports, usbModeSupported } from "../proto/info";
import type { DeviceInfo, UsbClassInfo } from "../proto/info";
import { createStore } from "./store";
import type { Store } from "./store";
import type { LibraryController } from "./library";
import type { Session } from "./session";

export const USB_CLASS_UAC1 = 1;
export const USB_CLASS_UAC2 = 2;
export const USB_CLASS_HIRES = 3;

/** After this long with no result the card stops saying the dongle is restarting, and the Unplugged dialog may show. */
export const USB_SWITCH_WINDOW_MS = 60_000;
/** How often GET_INFO is re-read while a switch or trial is unresolved and a session is up. */
export const USB_POLL_MS = 1500;
/** In `late` the poll backs off to this, and gives up after `USB_LATE_GIVE_UP_MS`. */
export const USB_LATE_POLL_MS = 5000;
export const USB_LATE_GIVE_UP_MS = 300_000;

export type UsbPhase = "rest" | "restarting" | "checking" | "late";

export interface UsbModeState {
  /** The last GET_INFO carried the v6 fields and the firmware takes SET_USB_CLASS. Kept across reconnects. */
  available: boolean;
  /** Last seen class fields; kept while the dongle restarts. */
  usb: UsbClassInfo | null;
  /** The modes to offer, in order. */
  offered: readonly number[];
  phase: UsbPhase;
  /** The class this page asked for. */
  target: number | null;
  /** The op was refused or not confirmed. */
  failed: boolean;
  /** The failure was a refusal for now over Bluetooth (the dongle just started): say try later, not "did not accept". */
  tryLater: boolean;
  /** The dongle went back: `requested` did not start, `back` is the class it runs now. Stays until dismissed. */
  reverted: { requested: number | null; back: number } | null;
  /** A switch to this class committed; the toaster shows it once. */
  done: number | null;
}

/** Pre-Hi-res firmware only: with two modes the failed one is the other one. */
export const otherUsbClass = (cls: number): number => (cls === USB_CLASS_UAC2 ? USB_CLASS_UAC1 : USB_CLASS_UAC2);

/** The class that failed, when the dongle says: GET_INFO v10 `last_trial`; before v10 (two modes only) the other one; else unknown. */
function failedClass(u: UsbClassInfo, pending: number | null): number | null {
  if (u.lastTrial !== undefined && u.lastTrial !== 0) return u.lastTrial;
  if (pending !== null) return pending;
  return u.lastTrial === undefined ? otherUsbClass(u.active) : null;
}

/** The modes to offer, Standard, Compatible, then Hi-res, limited to the ones the firmware lists (a reply without the byte means both). */
export function offeredUsbModes(info: DeviceInfo): readonly number[] {
  return [USB_CLASS_UAC2, USB_CLASS_UAC1, USB_CLASS_HIRES].filter((c) => usbModeSupported(info, c));
}

/** True while the dongle dropping off the bus is part of a switch (the Unplugged dialog stays away). */
export function expectsUsbModeDisconnect(s: UsbModeState): boolean {
  return s.phase === "restarting" || s.phase === "checking";
}

/** A trial the page did not start (restore, device Settings): shown as "Checking", segments stay usable. */
export function foreignTrial(s: UsbModeState): number | null {
  return s.phase === "rest" && s.usb !== null && s.usb.trial !== 0 ? s.usb.trial : null;
}

export interface UsbModeOptions {
  windowMs?: number;
  pollMs?: number;
  lateGiveUpMs?: number;
  setTimeoutFn?: typeof setTimeout;
  clearTimeoutFn?: typeof clearTimeout;
  setIntervalFn?: typeof setInterval;
  clearIntervalFn?: typeof clearInterval;
}

const INITIAL: UsbModeState = {
  available: false,
  usb: null,
  offered: [],
  phase: "rest",
  target: null,
  failed: false,
  tryLater: false,
  reverted: null,
  done: null,
};

export class UsbModeController {
  readonly store: Store<UsbModeState> = createStore<UsbModeState>(INITIAL);

  private readonly windowMs: number;
  private readonly pollMs: number;
  private readonly lateGiveUpMs: number;
  private readonly setTimeoutFn: typeof setTimeout;
  private readonly clearTimeoutFn: typeof clearTimeout;
  private readonly setIntervalFn: typeof setInterval;
  private readonly clearIntervalFn: typeof clearInterval;

  private session: Session | null = null;
  private library: LibraryController | null = null;
  /** The session that sent the pending op: its reads can still show the old boot, so they never mean "reverted". */
  private opSession: Session | null = null;
  private lastObserved: DeviceInfo | null = null;
  private windowTimer: ReturnType<typeof setTimeout> | undefined;
  private giveUpTimer: ReturnType<typeof setTimeout> | undefined;
  private lateTicks = 0;

  constructor(options: UsbModeOptions = {}) {
    this.windowMs = options.windowMs ?? USB_SWITCH_WINDOW_MS;
    this.pollMs = options.pollMs ?? USB_POLL_MS;
    this.lateGiveUpMs = options.lateGiveUpMs ?? USB_LATE_GIVE_UP_MS;
    this.setTimeoutFn = options.setTimeoutFn ?? (((...a: Parameters<typeof setTimeout>) => setTimeout(...a)) as typeof setTimeout);
    this.clearTimeoutFn = options.clearTimeoutFn ?? ((id) => clearTimeout(id));
    this.setIntervalFn = options.setIntervalFn ?? (((...a: Parameters<typeof setInterval>) => setInterval(...a)) as typeof setInterval);
    this.clearIntervalFn = options.clearIntervalFn ?? ((id) => clearInterval(id));
  }

  /** Follows a session (and its library, which sends the op). Returns the detach function; state survives it. */
  attach(session: Session, library: LibraryController): () => void {
    this.session = session;
    this.library = library;
    const look = (): void => {
      const s = session.statusStore.getSnapshot();
      if (s.phase === "ready" && s.info) this.observe(s.info, session);
    };
    const unsubscribe = session.statusStore.subscribe(look);
    const lateEvery = Math.max(1, Math.round(USB_LATE_POLL_MS / this.pollMs));
    const poll = this.setIntervalFn(() => {
      if (this.store.getSnapshot().phase === "late") {
        if (++this.lateTicks % lateEvery !== 0) return;
      } else {
        this.lateTicks = 0;
      }
      if (this.needsPoll()) void session.refreshInfo().catch(() => undefined);
    }, this.pollMs);
    look();
    return () => {
      unsubscribe();
      this.clearIntervalFn(poll);
      if (this.session === session) {
        this.session = null;
        this.library = null;
      }
    };
  }

  /** Ends the window timer for good (page teardown). */
  dispose(): void {
    this.clearTimers();
  }

  private clearTimers(): void {
    if (this.windowTimer !== undefined) this.clearTimeoutFn(this.windowTimer);
    if (this.giveUpTimer !== undefined) this.clearTimeoutFn(this.giveUpTimer);
    this.windowTimer = undefined;
    this.giveUpTimer = undefined;
  }

  private needsPoll(): boolean {
    const s = this.store.getSnapshot();
    return s.phase !== "rest" || (s.usb?.trial ?? 0) !== 0;
  }

  /** Asks for `cls`. Resolves once the op is acked (the card shows "Restarting") or has failed. */
  async switchTo(cls: number): Promise<void> {
    const library = this.library;
    const session = this.session;
    if (!library || !session) {
      this.store.update((s) => ({ ...s, failed: true }));
      return;
    }
    this.store.update((s) => ({ ...s, failed: false, tryLater: false }));
    let ok = false;
    let tryLater = false;
    try {
      const outcome = await library.setUsbClass(cls);
      ok = outcome.kind === "done";
      tryLater = outcome.kind === "tryLater";
    } catch {
      // The op may have landed just before the dongle dropped: a lost session means it restarted.
      ok = session.statusStore.getSnapshot().phase === "lost";
    }
    if (!ok) {
      this.store.update((s) => ({ ...s, failed: true, tryLater }));
      return;
    }
    this.opSession = session;
    this.store.update((s) => ({
      ...s,
      phase: "restarting",
      target: cls,
      reverted: null,
      done: null,
    }));
    this.clearTimers();
    this.windowTimer = this.setTimeoutFn(() => {
      this.windowTimer = undefined;
      const s = this.store.getSnapshot();
      if (s.phase !== "restarting" && s.phase !== "checking") return;
      this.store.update((x) => ({ ...x, phase: "late" }));
      this.lateTicks = 0;
      // Bounded: after this the card is back at rest with the plain failure line, and the poll stops.
      this.giveUpTimer = this.setTimeoutFn(() => {
        this.giveUpTimer = undefined;
        if (this.store.getSnapshot().phase !== "late") return;
        this.settle();
        this.store.update((x) => ({
          ...x,
          phase: "rest",
          target: null,
          failed: true,
        }));
      }, this.lateGiveUpMs);
    }, this.windowMs);
  }

  /** The "OK" on the reverted notice. */
  dismissReverted(): void {
    this.store.update((s) => ({ ...s, reverted: null }));
  }

  /** The toaster has shown the "now" message. */
  ackDone(): void {
    this.store.update((s) => ({ ...s, done: null }));
  }

  private settle(): void {
    this.clearTimers();
    this.opSession = null;
  }

  /** Folds one GET_INFO read. Each read is folded once, so a re-render cannot revive a dismissed notice. */
  observe(info: DeviceInfo, from: Session): void {
    if (info === this.lastObserved) return;
    this.lastObserved = info;
    const u = info.usbClass;
    if (!u || !info.v2 || !opMaskSupports(info.v2.opMask, HOST_OP_SET_USB_CLASS)) {
      this.store.update((s) => ({ ...s, available: false }));
      return;
    }
    this.store.update((s) => {
      let next: UsbModeState = {
        ...s,
        available: true,
        usb: u,
        offered: offeredUsbModes(info),
      };
      const pending = s.phase !== "rest" ? s.target : null;
      // The one-shot result: latch it before anything else, a later read will say 0.
      if (u.lastResult === 2)
        next = {
          ...next,
          reverted: {
            requested: failedClass(u, pending),
            back: u.active,
          },
        };
      if (pending === null) return next;
      if (u.trial === 0 && u.active === pending) {
        this.settle();
        return {
          ...next,
          phase: "rest",
          target: null,
          reverted: null,
          done: pending,
        };
      }
      if (u.trial === 0 && from !== this.opSession) {
        // Booted, no trial, not the class asked for: it went back, even if `last_result` was already consumed.
        this.settle();
        return {
          ...next,
          phase: "rest",
          target: null,
          reverted: next.reverted ?? { requested: pending, back: u.active },
        };
      }
      if (u.trial !== 0 && s.phase === "restarting") return { ...next, phase: "checking" };
      return next;
    });
  }
}
