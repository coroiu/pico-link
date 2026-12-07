import { describe, expect, it } from "vitest";
import { requestBootsel } from "./webusbPicoboot";

function fakeDevice(transfer: () => Promise<{ status: string }>) {
  const setups: unknown[] = [];
  const device = {
    opened: true,
    configuration: {},
    claimInterface: async () => {},
    controlTransferOut: async (setup: unknown) => {
      setups.push(setup);
      return transfer();
    },
  } as unknown as USBDevice;
  return { device, setups };
}

describe("requestBootsel", () => {
  it("sends the class request picotool sends to the reset interface", async () => {
    const { device, setups } = fakeDevice(async () => ({ status: "ok" }));
    await requestBootsel(device);
    expect(setups).toEqual([{ requestType: "class", recipient: "interface", request: 1, value: 1, index: 4 }]);
  });

  it("treats a dropped transfer as success", async () => {
    const { device } = fakeDevice(async () => {
      throw new Error("device disconnected");
    });
    await expect(requestBootsel(device)).resolves.toBeUndefined();
  });

  it("reports a stall when the board stays attached", async () => {
    const { device } = fakeDevice(async () => ({ status: "stall" }));
    await expect(requestBootsel(device, async () => true)).rejects.toThrow("rejected");
  });

  it("ignores a stall from a board that has gone", async () => {
    const { device } = fakeDevice(async () => ({ status: "stall" }));
    await expect(requestBootsel(device, async () => false)).resolves.toBeUndefined();
  });
});
