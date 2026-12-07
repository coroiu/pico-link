// WebUSB side of the update: (1) iface-4 RESET_REQUEST_BOOTSEL on the running
// device, (2) a `PicobootLink` over the bootrom's vendor interface. Not unit
// tested (needs hardware); see the FWU-1 bead's hardware checklist.
import type { PicobootLink } from "./picoboot";

export const BOOTROM_VENDOR_ID = 0x2e8a;
export const BOOTROM_PRODUCT_ID_RP2350 = 0x000f;
/** `ITF_NUM_RESET`, FROZEN at 4 (firmware/src/usb_descriptors.h). */
export const RESET_INTERFACE_NUMBER = 4;
/** picotool's RESET_REQUEST_BOOTSEL; wValue 1 = disable MSC, keep PICOBOOT. */
export const RESET_REQUEST_BOOTSEL = 0x01;
const PICOBOOT_IF_RESET = 0x41;

async function attachedAfterAMoment(device: USBDevice): Promise<boolean> {
  await new Promise((r) => setTimeout(r, 1500));
  return (await navigator.usb.getDevices()).includes(device);
}

/**
 * Claims iface 4 on the running Pico Link and asks it to reboot into BOOTSEL.
 * The device resets mid-transfer, so a transfer error is the success case.
 */
export async function requestBootsel(
  device: USBDevice,
  stillAttached: (d: USBDevice) => Promise<boolean> = attachedAfterAMoment,
): Promise<void> {
  if (!device.opened) await device.open();
  if (device.configuration === null) await device.selectConfiguration(1);
  await device.claimInterface(RESET_INTERFACE_NUMBER);
  let result: USBOutTransferResult;
  try {
    // CLASS, not vendor (as picotool): TinyUSB hands vendor-type requests to the
    // vendor callback, never to the reset interface's driver, which then stalls.
    result = await device.controlTransferOut({ requestType: "class", recipient: "interface", request: RESET_REQUEST_BOOTSEL, value: 1, index: RESET_INTERFACE_NUMBER });
  } catch {
    return; // Expected: the device drops off the bus.
  }
  // Chrome can also report "stall" for a board that is dropping off the bus, so
  // it only means rejection if the board is still there afterwards.
  if (result.status === "stall" && (await stillAttached(device))) throw new Error("the board rejected the restart request");
}

export function bootromFilter(): USBDeviceFilter {
  return { vendorId: BOOTROM_VENDOR_ID, productId: BOOTROM_PRODUCT_ID_RP2350 };
}

export async function openPicoboot(device: USBDevice): Promise<PicobootLink> {
  if (!device.opened) await device.open();
  if (device.configuration === null) await device.selectConfiguration(1);
  const found = device.configuration?.interfaces
    .map((i) => ({ i, alt: i.alternates.find((a) => a.interfaceClass === 0xff) }))
    .find((x) => x.alt && x.alt.endpoints.some((e) => e.direction === "in" && e.type === "bulk") && x.alt.endpoints.some((e) => e.direction === "out" && e.type === "bulk"));
  if (!found || !found.alt) throw new Error("No PICOBOOT interface found on this device.");
  const ifn = found.i.interfaceNumber;
  const epIn = found.alt.endpoints.find((e) => e.direction === "in" && e.type === "bulk")!.endpointNumber;
  const epOut = found.alt.endpoints.find((e) => e.direction === "out" && e.type === "bulk")!.endpointNumber;
  await device.claimInterface(ifn);
  return {
    async out(data) {
      const copy = new Uint8Array(data.length);
      copy.set(data);
      const r = await device.transferOut(epOut, copy);
      if (r.status !== "ok") throw new Error(`PICOBOOT OUT failed: ${r.status}`);
    },
    async in(length) {
      const r = await device.transferIn(epIn, length);
      if (r.status !== "ok") throw new Error(`PICOBOOT IN failed: ${r.status}`);
      return r.data ? new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength) : new Uint8Array(0);
    },
    async resetInterface() {
      // As picotool: INTERFACE_RESET alone leaves the host side of a stalled endpoint halted.
      for (const [direction, ep] of [["in", epIn], ["out", epOut]] as const) {
        try {
          await device.clearHalt(direction, ep);
        } catch {
          // not halted, or the platform refuses: the reset below still runs
        }
      }
      await device.controlTransferOut({ requestType: "vendor", recipient: "interface", request: PICOBOOT_IF_RESET, value: 0, index: ifn });
    },
    async close() {
      try {
        await device.releaseInterface(ifn);
      } catch {
        // gone already
      }
      try {
        await device.close();
      } catch {
        // gone already
      }
    },
  };
}
