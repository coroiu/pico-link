// Shared fixtures for the USB audio switch tests: a fake dongle with GET_INFO v6, a session on it, and a controller
// whose timers the test drives by hand.
import { FakeTransport } from "../transport/fake";
import type { FakeTransportOptions } from "../transport/fake";
import { LibraryController } from "../session/library";
import { Session } from "../session/session";
import { UsbModeController } from "../session/usbMode";
import type { UsbClassInfo } from "../proto/info";
import { emptyHomeSnapshot } from "../proto/telemetry";

export const COMMITTED_FULL: UsbClassInfo = {
  active: 2,
  committed: 2,
  trial: 0,
  lastResult: 0,
};

export interface Rig {
  device: FakeTransport;
  session: Session;
  library: LibraryController;
  asked: number[];
  detach: () => void;
}

/** A controller whose window timer and poll tick are captured, not scheduled. */
export function manualController() {
  const timers: { fn: () => void; ms: number; cleared: boolean }[] = [];
  const ticks: (() => void)[] = [];
  const controller = new UsbModeController({
    windowMs: 60_000,
    setTimeoutFn: ((fn: () => void, ms: number) => {
      const t = { fn, ms, cleared: false };
      timers.push(t);
      return t as unknown as ReturnType<typeof setTimeout>;
    }) as unknown as typeof setTimeout,
    clearTimeoutFn: ((t: { cleared: boolean }) => {
      t.cleared = true;
    }) as unknown as typeof clearTimeout,
    setIntervalFn: ((fn: () => void) => {
      ticks.push(fn);
      return ticks.length as unknown as ReturnType<typeof setInterval>;
    }) as unknown as typeof setInterval,
    clearIntervalFn: (() => undefined) as unknown as typeof clearInterval,
  });
  return {
    controller,
    /** Fires the 60 s window as if it elapsed. */
    expireWindow: () => {
      for (const t of timers) if (!t.cleared && t.ms === 60_000) {
        t.cleared = true;
        t.fn();
      }
    },
    /** Fires the late give-up timer. */
    expireGiveUp: () => {
      for (const t of timers) if (!t.cleared && t.ms === 300_000) {
        t.cleared = true;
        t.fn();
      }
    },
    windowTimers: () => timers.filter((t) => !t.cleared),
    /** One poll tick of the most recent attach. */
    tick: () => ticks[ticks.length - 1]?.(),
  };
}

export async function rig(controller: UsbModeController, usbClass: UsbClassInfo | undefined, opts: FakeTransportOptions = {}): Promise<Rig> {
  const asked: number[] = [];
  const device = new FakeTransport({
    enableLibrary: true,
    snapshot: () => ({ ...emptyHomeSnapshot(), snapSeq: 1 }),
    usbClass,
    onUsbClass: (cls) => asked.push(cls),
    ...opts,
  });
  const session = new Session(device, {
    now: () => 0,
    visibilityDocument: undefined,
  });
  await session.start();
  const library = new LibraryController(session, { opStatusPollMs: 0 });
  library.start();
  const detach = controller.attach(session, library);
  return { device, session, library, asked, detach };
}

export async function stopRig(r: Rig): Promise<void> {
  r.detach();
  r.library.stop();
  await r.session.stop();
}
