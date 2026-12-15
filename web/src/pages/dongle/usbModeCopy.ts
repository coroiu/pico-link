// USB audio strings. The string table is `.planning/design/2026-12-15-usb-mode-ux.md` section 6; reworded under the ux-copy rules (bead pico-link-mshn).
import { USB_CLASS_UAC1, USB_CLASS_UAC2, otherUsbClass } from "../../session/usbMode";

export const usbModeName = (cls: number): string => (cls === USB_CLASS_UAC1 ? "Compatible" : cls === USB_CLASS_UAC2 ? "Full" : `Mode ${cls}`);
export const usbModeTech = (cls: number): string => (cls === USB_CLASS_UAC1 ? "UAC1" : cls === USB_CLASS_UAC2 ? "UAC2" : "");

export const USB_COPY = {
  title: "USB audio",
  help: {
    [USB_CLASS_UAC2]: "On a Mac, the volume slider follows volume changes made on the headphones. Sound quality is the same in both modes.",
    [USB_CLASS_UAC1]:
      "Try this if a game console or older device doesn't play through the dongle. Sound quality is the same in both modes. Your computer's volume slider doesn't follow the headphones.",
  } as Record<number, string>,
  confirmTitle: (cls: number) => `Switch USB audio to ${usbModeName(cls)}?`,
  confirmRestart: "The dongle restarts. Audio stops for a few seconds.",
  confirmNewDevice: "Your computer may show the dongle as a new sound device. Afterwards, check its sound output and volume.",
  confirmRevert: (cls: number) =>
    `The dongle keeps ${usbModeName(cls)} only once this computer starts using its audio. After two failed tries, it goes back to ${usbModeName(otherUsbClass(cls))} on its own.`,
  confirmGo: "Switch and restart",
  confirmCancel: "Cancel",
  restarting: "Restarting the dongle...",
  checking: (cls: number) => `Waiting for this computer to start using ${usbModeName(cls)}.`,
  late: "Still waiting for the dongle. If Chrome doesn't reconnect by itself, press Connect and pick Pico Link.",
  done: (cls: number) => `USB audio is now ${usbModeName(cls)}.`,
  reverted: (requested: number, back: number) => `This computer didn't start using ${usbModeName(requested)} after two tries. The dongle is on ${usbModeName(back)} again.`,
  ok: "OK",
  restoreNote: "The dongle restarts to apply it.",
} as const;
