import { describe, expect, it, vi } from "vitest";
import { Session } from "./session";
import { LibraryController } from "./library";
import { RadioController } from "./radio";
import { FakeTransport } from "../transport/fake";
import { BleRefusedError } from "../transport/ble";
import { emptyHomeSnapshot } from "../proto/telemetry";
import { libraryOpError, TRY_LATER } from "../pages/home/useOp";
import { opErrorText } from "../pages/headphones/devicesCopy";

async function started(): Promise<{ session: Session; transport: FakeTransport }> {
  const transport = new FakeTransport({
    enableLibrary: true,
    enableRadio: true,
    snapshot: () => emptyHomeSnapshot(),
    library: { libraryRev: 1, presetsReady: true, maxEffects: 8, maxDevices: 8, effects: [], devices: [{ addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans" }] },
  });
  const session = new Session(transport, { now: () => 0, visibilityDocument: undefined });
  await session.start();
  return { session, transport };
}

describe("a BLE-refused host op (op 27) reads as try-later, not a dead dongle", () => {
  it("library ops return tryLater and the Home copy says so", async () => {
    const { session, transport } = await started();
    vi.spyOn(transport, "controlOut").mockRejectedValue(new BleRefusedError("declined"));
    const outcome = await new LibraryController(session).setCushionPolicy(1);
    expect(outcome).toEqual({ kind: "tryLater" });
    expect(libraryOpError(outcome)).toBe(TRY_LATER);
    await session.stop();
  });

  it("radio ops return tryLater and the Headphones copy says so", async () => {
    const { session, transport } = await started();
    vi.spyOn(transport, "controlOut").mockRejectedValue(new BleRefusedError("declined"));
    const outcome = await new RadioController(session).setDeviceQuality("02:00:00:00:00:20", 1);
    expect(outcome).toEqual({ kind: "tryLater" });
    expect(opErrorText(outcome)).toBe("The dongle can't do that right now. Try again later.");
    await session.stop();
  });
});
