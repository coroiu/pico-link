// The ONE place the update controllers are built (bead pico-link-hzhp.5, W3; design viewmodel doc sec 4/6): one
// UpdateController (the old separate installer instance is gone), the EspController and the PackageController over the
// real WebUSB environments, plus the single point where the `?pkg=` / `?esp=` fakes are swapped in. It also owns the two
// effects that react to the board: `detectUpdaterMode` on USB connect/disconnect, and `boardReturned` when a session
// becomes ready. No guard lives here; the controllers keep every check.
import * as React from "react";
import type { Session } from "../../session/session";
import { EspController } from "../../session/espController";
import { localPackageStorage, PackageController } from "../../session/packageController";
import type { BoardContext } from "../../session/packageController";
import { UpdateController } from "../../session/updateController";
import { isWebUsbSupported, WebUsbTransport } from "../../transport/webusb";
import { webUsbEspEnv } from "../../update/webusbEsp";
import { webUsbUpdateEnv } from "../../update/webusbEnv";
import type { UpdateControllers } from "./wizardModel";

export interface ResolvedControllers {
  /**
   * Always present: while a fake scenario is still loading these are the real (idle) controllers, so the page can
   * render its normal shell for a frame; the wizard model is rebuilt when the fake arrives.
   */
  controllers: UpdateControllers;
  /** A fake scenario is still being built: `controllers` are the idle real ones and the page must not show the wizard yet. */
  loading: boolean;
  /** True when a fake triple is in use or loading (it simulates its own board return). */
  fake: boolean;
  /** The scenario's board context; null = the page's own. */
  fakeCtx: BoardContext | null;
  fakeControllerDown: boolean;
}

interface Opts {
  useFake: boolean;
  /** The current session (read lazily by the WebUSB environments, which outlive sessions). */
  sessionRef: React.RefObject<Session | null>;
  /** A session is ready (the board is running normal firmware and talking to us). */
  ready: boolean;
  /** The page's board context, read when the board returns. */
  ctxRef: React.RefObject<BoardContext>;
  /** Test seam: a prebuilt fake triple instead of the URL scenarios. */
  override?: { controllers: UpdateControllers; ctx: BoardContext | null; controllerDown: boolean };
}

function fakeParams(useFake: boolean): URLSearchParams | null {
  if (!useFake || typeof window === "undefined") return null;
  const q = new URLSearchParams(window.location.search);
  return q.get("pkg") !== null || q.get("esp") !== null ? q : null;
}

export function useUpdateControllers({ useFake, sessionRef, ready, ctxRef, override }: Opts): ResolvedControllers {
  const real = React.useMemo<UpdateControllers>(() => {
    const rp = new UpdateController(webUsbUpdateEnv(() => sessionRef.current?.transport ?? null));
    const esp = new EspController(
      webUsbEspEnv(() => (sessionRef.current?.transport instanceof WebUsbTransport ? sessionRef.current.transport.underlyingDevice : null)),
      () => {
        const board = rp.latest.getSnapshot()?.boards.pico_link_hw;
        return { entry: board?.esp32, rpHciBaud: board?.hciBaud };
      },
      {
        // A board in updater mode has no session, so nothing else has loaded the release manifest.
        ensureBundled: async () => {
          if (rp.latest.getSnapshot()) return;
          await rp.refreshLatest();
          if (!rp.latest.getSnapshot()) throw new Error("manifest unavailable");
        },
      },
    );
    return { rp, esp, pkg: new PackageController(rp, esp, localPackageStorage()) };
  }, [sessionRef]);

  const wants = React.useMemo(() => (override ? false : fakeParams(useFake) !== null), [useFake, override]);
  const [built, setBuilt] = React.useState<{ controllers: UpdateControllers; ctx: BoardContext | null; controllerDown: boolean } | "loading" | null>(wants ? "loading" : null);
  React.useEffect(() => {
    const q = wants ? fakeParams(useFake) : null;
    if (!q) return;
    let live = true;
    // Dynamic: the fake ESP32 and its images are test code and stay out of the main bundle.
    void import("../../dev/fakeControllers").then(async (m) => {
      const f = await m.buildFakeControllers(q, real.rp);
      if (live) setBuilt(f);
    });
    return () => {
      live = false;
    };
  }, [wants, useFake, real]);

  const fakeBuilt = override ?? (built === "loading" ? null : built);
  const controllers = fakeBuilt ? fakeBuilt.controllers : real;
  const isFake = fakeBuilt !== null || built === "loading";

  // A board already in updater mode (an interrupted controller update brings it back there by itself) has no normal
  // session, so look for it on load and on every USB connect/disconnect.
  const esp = controllers.esp;
  React.useEffect(() => {
    if (!isWebUsbSupported() || typeof navigator.usb.addEventListener !== "function") return;
    const look = () => void esp.detectUpdaterMode();
    look();
    navigator.usb.addEventListener("connect", look);
    navigator.usb.addEventListener("disconnect", look);
    return () => {
      navigator.usb.removeEventListener("connect", look);
      navigator.usb.removeEventListener("disconnect", look);
    };
  }, [esp]);

  // The session is back: pending prompts are stale and the package may advance to its next step. A fake triple
  // simulates its own board return (its `run()`), so it is left alone: the page's golden session is ready from the
  // start and would race the scenario's own state.
  React.useEffect(() => {
    if (!ready || isFake) return;
    controllers.rp.boardReturned();
    controllers.esp.boardReturned();
    void controllers.pkg.boardReturned(ctxRef.current);
  }, [ready, controllers, isFake, ctxRef]);

  return { controllers, loading: built === "loading", fake: isFake, fakeCtx: fakeBuilt?.ctx ?? null, fakeControllerDown: fakeBuilt?.controllerDown ?? false };
}
