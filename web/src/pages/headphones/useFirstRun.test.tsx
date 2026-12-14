import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, renderHook } from "@testing-library/react";
import { useFirstRun } from "./useFirstRun";
import { emptyLibrarySnapshot } from "../../proto/library";
import type { LibraryDevice } from "../../proto/library";
import type { Session } from "../../session/session";
import { setup } from "./testApp";

const CANS: LibraryDevice = { addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans" };

let session: Session | null = null;
afterEach(async () => {
  cleanup();
  await session?.stop();
  session = null;
});

async function run(devices: LibraryDevice[], presetsReady = true) {
  const env = await setup(devices, { library: { ...emptyLibrarySnapshot(1), presetsReady, devices } });
  session = env.session;
  const start = vi.fn();
  renderHook(() => useFirstRun(env.library, start));
  return { ...env, start };
}

describe("useFirstRun", () => {
  it("starts setup on a dongle with nothing saved", async () => {
    const { start } = await run([]);
    expect(start).toHaveBeenCalledTimes(1);
  });

  it("stays out of the way, also after the last pair is forgotten", async () => {
    const { start, library } = await run([CANS]);
    const snapshot = library.store.getSnapshot().snapshot!;
    library.store.set({ phase: "ready", snapshot: { ...snapshot, devices: [] } });
    expect(start).not.toHaveBeenCalled();
  });

  it("waits until the dongle has loaded its store", async () => {
    const { start, library } = await run([], false);
    expect(start).not.toHaveBeenCalled();
    library.store.set({ phase: "ready", snapshot: { ...library.store.getSnapshot().snapshot!, presetsReady: true } });
    expect(start).toHaveBeenCalledTimes(1);
  });
});
