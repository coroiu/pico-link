// The production effects of useUpdateControllers (bead pico-link-hzhp.5 review follow-up 2): REAL controllers, a fake
// navigator.usb and a ready flag. They must do exactly what the old CompanionApp effects did: `detectUpdaterMode` on load and
// on every USB connect/disconnect (listeners removed on unmount), and rp/esp/pkg `boardReturned` when a session becomes
// ready, with the page's board context for the package; never while a fake scenario is in use.
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EspController } from "../../session/espController";
import { PackageController, type BoardContext } from "../../session/packageController";
import { UpdateController } from "../../session/updateController";
import { useUpdateControllers } from "./useUpdateControllers";

type Listener = () => void;
let listeners: Record<string, Listener[]>;
let removed: string[];

beforeEach(() => {
  listeners = {};
  removed = [];
  vi.stubGlobal("navigator", {
    usb: {
      addEventListener: (t: string, l: Listener) => void (listeners[t] ??= []).push(l),
      removeEventListener: (t: string, l: Listener) => {
        removed.push(t);
        listeners[t] = (listeners[t] ?? []).filter((x) => x !== l);
      },
      getDevices: async () => [],
    },
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const ctx: BoardContext = { connected: true, espSupported: true, board: "custom", version: "v0.1.0" };

function setup(opts: { ready: boolean; override?: Parameters<typeof useUpdateControllers>[0]["override"] }) {
  const detect = vi.spyOn(EspController.prototype, "detectUpdaterMode").mockResolvedValue(undefined as never);
  const rpBack = vi.spyOn(UpdateController.prototype, "boardReturned").mockImplementation(() => {});
  const espBack = vi.spyOn(EspController.prototype, "boardReturned").mockImplementation(() => {});
  const pkgBack = vi.spyOn(PackageController.prototype, "boardReturned").mockResolvedValue(undefined as never);
  const sessionRef = { current: null };
  const ctxRef = { current: ctx };
  const hook = renderHook((p: { ready: boolean }) => useUpdateControllers({ useFake: false, sessionRef, ctxRef, ready: p.ready, override: opts.override }), { initialProps: { ready: opts.ready } });
  return { detect, rpBack, espBack, pkgBack, hook };
}

describe("detectUpdaterMode effect", () => {
  it("looks once on load, again on every connect and disconnect, and unsubscribes on unmount", () => {
    const { detect, hook } = setup({ ready: false });
    expect(detect).toHaveBeenCalledTimes(1);
    act(() => listeners.connect.forEach((l) => l()));
    expect(detect).toHaveBeenCalledTimes(2);
    act(() => listeners.disconnect.forEach((l) => l()));
    expect(detect).toHaveBeenCalledTimes(3);
    hook.unmount();
    expect(removed.sort()).toEqual(["connect", "disconnect"]);
    expect(listeners.connect).toHaveLength(0);
    expect(listeners.disconnect).toHaveLength(0);
  });

  it("does nothing when WebUSB is unsupported", () => {
    vi.stubGlobal("navigator", {});
    const { detect } = setup({ ready: false });
    expect(detect).not.toHaveBeenCalled();
  });
});

describe("boardReturned effect", () => {
  it("fires rp, esp and pkg (with the page's board context) when the session becomes ready, once", () => {
    const { rpBack, espBack, pkgBack, hook } = setup({ ready: false });
    expect(rpBack).not.toHaveBeenCalled();
    expect(espBack).not.toHaveBeenCalled();
    expect(pkgBack).not.toHaveBeenCalled();
    hook.rerender({ ready: true });
    expect(rpBack).toHaveBeenCalledTimes(1);
    expect(espBack).toHaveBeenCalledTimes(1);
    expect(pkgBack).toHaveBeenCalledTimes(1);
    expect(pkgBack).toHaveBeenCalledWith(ctx);
    hook.rerender({ ready: true });
    expect(rpBack).toHaveBeenCalledTimes(1);
  });

  it("fires again on the next ready edge (the board came back after an update restart)", () => {
    const { rpBack, hook } = setup({ ready: true });
    expect(rpBack).toHaveBeenCalledTimes(1);
    hook.rerender({ ready: false });
    hook.rerender({ ready: true });
    expect(rpBack).toHaveBeenCalledTimes(2);
  });

  it("is left alone while a fake triple is in use (it simulates its own board return)", () => {
    const real = renderHook(() => useUpdateControllers({ useFake: false, sessionRef: { current: null }, ctxRef: { current: ctx }, ready: false })).result.current.controllers;
    const { rpBack, espBack, pkgBack } = setup({ ready: true, override: { controllers: real, ctx: null, controllerDown: false } });
    expect(rpBack).not.toHaveBeenCalled();
    expect(espBack).not.toHaveBeenCalled();
    expect(pkgBack).not.toHaveBeenCalled();
  });
});
