// Production `UpdateEnv` over WebUSB. `transport` is read when needed, so one
// controller can outlive sessions; it is null for the installer on the connect screens.
import type { UpdateEnv } from "../session/updateController";
import { PL_USB_PRODUCT_ID, PL_USB_VENDOR_ID, WebUsbTransport } from "../transport/webusb";
import type { Transport } from "../transport/types";
import { bootromFilter, openPicoboot, requestBootsel } from "./webusbPicoboot";

export function webUsbUpdateEnv(transport: () => Transport | null): UpdateEnv {
  return {
    runningDevice: () => {
      const t = transport();
      return t instanceof WebUsbTransport ? t.underlyingDevice : null;
    },
    requestBootsel,
    chooseRunning: () => navigator.usb.requestDevice({ filters: [{ vendorId: PL_USB_VENDOR_ID, productId: PL_USB_PRODUCT_ID }] }),
    async findBootrom() {
      const f = bootromFilter();
      const all = await navigator.usb.getDevices();
      return all.find((d) => d.vendorId === f.vendorId && d.productId === f.productId) ?? null;
    },
    chooseBootrom: () => navigator.usb.requestDevice({ filters: [bootromFilter()] }),
    openPicoboot,
  };
}
