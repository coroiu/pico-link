// USB audio strings. The string table is `.planning/design/2026-12-15-usb-mode-ux.md` section 6; reworded under the ux-copy rules (bead pico-link-mshn).
import { USB_CLASS_HIRES, USB_CLASS_UAC1, USB_CLASS_UAC2 } from "../../session/usbMode";

export const usbModeName = (cls: number): string => (cls === USB_CLASS_UAC1 ? "Compatible" : cls === USB_CLASS_UAC2 ? "Standard" : cls === USB_CLASS_HIRES ? "Hi-res" : `Mode ${cls}`);
// The same words the device shows beside each mode name.
export const usbModeMeaning = (cls: number): string => (cls === USB_CLASS_UAC1 ? "For game consoles and older devices" : cls === USB_CLASS_UAC2 ? "For computers" : cls === USB_CLASS_HIRES ? "For 96 kHz music" : "");

const ALIASES = "Standard is also called UAC2, and Compatible is also called UAC1.";

export const USB_COPY = {
  title: "USB audio",
  help: {
    [USB_CLASS_UAC2]: "On a Mac, the volume slider follows volume changes made on the headphones. Standard and Compatible sound the same. " + ALIASES,
    [USB_CLASS_UAC1]:
      "Try this if a game console or older device doesn't play through the dongle. Standard and Compatible sound the same. Your computer's volume slider doesn't follow the headphones. " + ALIASES,
    [USB_CLASS_HIRES]: "Only helps with 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz. Hi-res is also called UAC2 at 96 kHz.",
  } as Record<number, string>,
  confirmTitle: (cls: number) => `Switch USB audio to ${usbModeName(cls)}?`,
  confirmMeaning: (cls: number) => `${usbModeName(cls)}: ${usbModeMeaning(cls)}.`,
  confirmHires: "Headphones that can't play 96 kHz get 48 kHz.",
  confirmRestart: "The dongle restarts. Audio stops for a few seconds.",
  confirmNewDevice: "A connected computer may show the dongle as a new sound device. Afterwards, check its sound output and volume.",
  /** `committed`: the class the dongle returns to (the one it runs now, from `usb.committed`), not "the other one": there are three. */
  confirmRevert: (cls: number, committed: number) =>
    `The dongle keeps ${usbModeName(cls)} once this computer starts using it. After two failed tries, it goes back to ${usbModeName(committed)}.`,
  confirmGo: "Switch and restart",
  confirmCancel: "Cancel",
  restarting: "Restarting the dongle...",
  checking: (cls: number) => `Waiting for this computer to start using ${usbModeName(cls)}.`,
  late: "Still waiting for the dongle. If Chrome doesn't reconnect by itself, press Connect and pick Pico Link.",
  done: (cls: number) => `USB audio is now ${usbModeName(cls)}.`,
  /** `requested` is null when neither this page nor the dongle knows which mode failed. */
  reverted: (requested: number | null, back: number) =>
    requested === null
      ? `The new mode didn't work after two tries. The dongle is on ${usbModeName(back)} again (${usbModeMeaning(back).toLowerCase()}).`
      : `${usbModeName(requested)} didn't work after two tries. The dongle is on ${usbModeName(back)} again (${usbModeMeaning(back).toLowerCase()}).`,
  ok: "OK",
  restoreNote: "The dongle restarts to apply it.",
} as const;
