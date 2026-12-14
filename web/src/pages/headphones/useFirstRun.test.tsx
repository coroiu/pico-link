import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { useFirstRun } from "./useFirstRun";
import { emptyLibrarySnapshot } from "../../proto/library";
import type { LibraryDevice } from "../../proto/library";
import { LibraryController } from "../../session/library";
import type { Session } from "../../session/session";
import { setup } from "./testApp";

const CANS: LibraryDevice = { addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans" };

let session: Session | null = null;
afterEach(async () => {
  cleanup();
  await session?.stop();
  session = null;
});

/** Long enough for a decision the hook should not be making. */
const settle = () => new Promise((r) => setTimeout(r, 50));

async function run(devices: LibraryDevice[], { presetsReady = true, storeReady = true, bluetoothUp = true } = {}) {
  const env = await setup(devices, { library: { ...emptyLibrarySnapshot(1), presetsReady, devices } });
  session = env.session;
  if (!storeReady) {
    env.transport.patchRadio({ storeReady: false });
    await env.radio.refreshRadio();
  }
  const start = vi.fn();
  const hook = renderHook(({ library, up }) => useFirstRun(library, env.radio, up, start), { initialProps: { library: env.library, up: bluetoothUp } });
  return { ...env, start, hook };
}

describe("useFirstRun", () => {
  it("starts setup on a dongle with nothing saved", async () => {
    const { start } = await run([]);
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
  });

  it("stays out of the way, also after the last pair is forgotten", async () => {
    const { start, library } = await run([CANS]);
    await settle();
    const snapshot = library.store.getSnapshot().snapshot!;
    library.store.set({ phase: "ready", snapshot: { ...snapshot, devices: [] } });
    await settle();
    expect(start).not.toHaveBeenCalled();
  });

  it("waits while the chip is down", async () => {
    const { start, hook, library } = await run([], { bluetoothUp: false });
    await settle();
    expect(start).not.toHaveBeenCalled();
    hook.rerender({ library, up: true });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
  });

  it("waits for the paired list, and does not trust the one read before it", async () => {
    const { start, transport, radio, library } = await run([CANS], { storeReady: false });
    // Before Bluetooth is up the dongle lists no pairs.
    library.store.set({ phase: "ready", snapshot: { ...library.store.getSnapshot().snapshot!, devices: [] } });
    await settle();
    expect(start).not.toHaveBeenCalled();
    transport.patchRadio({ storeReady: true });
    await radio.refreshRadio();
    await settle();
    expect(library.store.getSnapshot().snapshot!.devices).toHaveLength(1);
    expect(start).not.toHaveBeenCalled();
  });

  it("is not brought back by a reconnect after a skip", async () => {
    const { start, hook, session } = await run([]);
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    const next = new LibraryController(session);
    await next.refreshLibrary();
    hook.rerender({ library: next, up: true });
    await settle();
    expect(start).toHaveBeenCalledTimes(1);
  });
});
