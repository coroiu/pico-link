// Production `UpdateEnv` over WebUSB.
import type { UpdateEnv } from "../session/updateController";
import { WebUsbTransport } from "../transport/webusb";
import type { Transport } from "../transport/types";
import { bootromFilter, openPicoboot, requestBootsel } from "./webusbPicoboot";

export function webUsbUpdateEnv(transport: Transport): UpdateEnv {
  return {
    runningDevice: () => (transport instanceof WebUsbTransport ? transport.underlyingDevice : null),
    requestBootsel,
    async findBootrom() {
      const f = bootromFilter();
      const all = await navigator.usb.getDevices();
      return all.find((d) => d.vendorId === f.vendorId && d.productId === f.productId) ?? null;
    },
    chooseBootrom: () => navigator.usb.requestDevice({ filters: [bootromFilter()] }),
    openPicoboot,
  };
}
