// Strings for the Bluetooth controller card (bead pico-link-zj1c.17).
import type { ControllerReport } from "../../update/esp/identify";

export const CONTROLLER_COPY = {
  title: "Bluetooth controller",
  intro: "This board has a separate ESP32 chip that does the Bluetooth. This checks which controller firmware is on it. Nothing is changed on the chip.",
  timing: "The board restarts for a few seconds while it checks, so audio and Bluetooth drop briefly.",
  check: "Check controller",
  checkAgain: "Check again",
  entering: "Restarting the board into its controller updater...",
  needAllow: "The board is in updater mode. Allow this page to talk to it to continue.",
  continue: "Continue",
  identifying: "Reading the controller...",
  rebooting: "Restarting the board back to normal...",
  licence: "Contains code from esptool-js (Apache-2.0)",
  notChecked: "Not checked yet",
  installed: (v: string) => `Installed controller: ${v}`,
  verdict: (r: ControllerReport): string => {
    const b = r.bundledVersion;
    switch (r.verdict) {
      case "current":
        return `Up to date${b ? ` (${b})` : ""}.`;
      case "different":
        return `Not the version that ships with this release${b ? ` (${b})` : ""}.`;
      case "baud-mismatch":
        return "This controller is built for a different Bluetooth speed than the board firmware, so Bluetooth cannot work with it.";
      case "foreign":
        return "The controller firmware is not a Pico Link one.";
      case "empty":
        return "The controller has no firmware on it.";
      case "unknown":
        return `The controller version could not be read${b ? ` and it is not the bundled ${b}` : ""}.`;
    }
  },
  bundledProblem: (why: string) => `The bundled controller cannot be offered: ${why}`,
  fromMd5: "Identified by comparing its contents with the bundled version.",
} as const;
