// WebUSB side of "Check controller" (bead pico-link-zj1c.17). Not unit tested
// (needs hardware); the logic above it is, through `EspEnv` and `ControlPipe`.
import type { EspEnv, EspUpdaterSession } from "../session/espController";
import { PL_CONFIG_INTERFACE_NUMBER, PL_USB_PRODUCT_ID, PL_USB_VENDOR_ID, isUpdaterModeDevice } from "../transport/webusb";
import { APPROVED_NAME, ApprovedMissingError, parseApproved } from "./esp/approved";
import { fetchRelease } from "./esp/manifest";
import { type ControlPipe, UpdaterLink } from "./esp/updaterLink";
import { FIRMWARE_DIR } from "./sources";

/** iface-6 bRequest ENTER_ESP_UPDATER, wValue "ES" (firmware/src/esp_updater_logic.h). */
const REQ_ENTER_ESP_UPDATER = 0x0a;
const ENTER_WVALUE = 0x4553;
/** The updater configuration's one vendor interface. */
const UPDATER_INTERFACE = 0;

const copy = (b: Uint8Array): Uint8Array<ArrayBuffer> => {
  const out = new Uint8Array(b.length);
  out.set(b);
  return out;
};

function pipeFor(device: USBDevice): ControlPipe {
  const setup = (request: number, value: number) => ({ requestType: "class" as const, recipient: "interface" as const, request, value, index: UPDATER_INTERFACE });
  return {
    async in(request, value, length) {
      const r = await device.controlTransferIn(setup(request, value), length);
      if (r.status !== "ok" || !r.data) throw new Error(`updater request 0x${request.toString(16)} failed: ${r.status}`);
      return new Uint8Array(r.data.buffer.slice(r.data.byteOffset, r.data.byteOffset + r.data.byteLength));
    },
    async out(request, value, data) {
      const r = await device.controlTransferOut(setup(request, value), data ? copy(data) : undefined);
      if (r.status !== "ok") throw new Error(`updater request 0x${request.toString(16)} failed: ${r.status}`);
    },
  };
}

async function openUpdater(device: USBDevice): Promise<EspUpdaterSession> {
  if (!device.opened) await device.open();
  if (device.configuration === null) await device.selectConfiguration(1);
  await device.claimInterface(UPDATER_INTERFACE);
  return {
    link: new UpdaterLink(pipeFor(device)),
    async close() {
      try {
        await device.releaseInterface(UPDATER_INTERFACE);
      } catch {
        // gone already (the board resets on exit)
      }
      try {
        await device.close();
      } catch {
        // gone already
      }
    },
  };
}

export function webUsbEspEnv(running: () => USBDevice | null): EspEnv {
  const filter = { vendorId: PL_USB_VENDOR_ID, productId: PL_USB_PRODUCT_ID };
  return {
    runningDevice: running,
    async enterUpdater(device) {
      let result: USBOutTransferResult;
      try {
        result = await device.controlTransferOut({ requestType: "class", recipient: "interface", request: REQ_ENTER_ESP_UPDATER, value: ENTER_WVALUE, index: PL_CONFIG_INTERFACE_NUMBER });
      } catch {
        return; // the board resets as it accepts the request
      }
      if (result.status === "stall") throw new Error("this firmware does not offer the controller updater");
    },
    async findUpdater() {
      return (await navigator.usb.getDevices()).find((d) => d.vendorId === filter.vendorId && d.productId === filter.productId && isUpdaterModeDevice(d)) ?? null;
    },
    chooseUpdater: () => navigator.usb.requestDevice({ filters: [filter] }),
    isUpdater: isUpdaterModeDevice,
    openUpdater,
    loadRelease: (entry) => fetchRelease(entry),
    async loadApproved() {
      const res = await fetch(FIRMWARE_DIR + APPROVED_NAME, { cache: "no-cache" });
      if (res.status === 404) throw new ApprovedMissingError("The approved controller list is not published.");
      if (!res.ok) throw new Error(`The approved controller list could not be fetched (${res.status}).`);
      return parseApproved(await res.text());
    },
  };
}
