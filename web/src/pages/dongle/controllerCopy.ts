// Strings for the Bluetooth controller card (bead pico-link-zj1c.17).
import type { ControllerReport } from "../../update/esp/identify";

export const CONTROLLER_COPY = {
  title: "Bluetooth chip",
  intro: "This board has a separate ESP32 chip that does the Bluetooth. This checks which controller firmware is on it. Nothing is changed on the chip by the check.",
  timing: "The board restarts for a few seconds while it checks, so audio and Bluetooth drop briefly.",
  // DRAFT copy (bead pico-link-l9py.4), pending the copy-editor pass: what the board reports without a restart.
  reportedPending: "Reading the controller version...",
  reported: (v: string) => `Installed controller: ${v}`,
  reportedNone: "The board did not report the controller version.",
  check: "Check controller",
  checkAgain: "Check again",
  entering: "Restarting the board into its controller updater...",
  needAllow: "The board is in updater mode. Allow this page to talk to it to continue.",
  continue: "Continue",
  identifying: "Reading the controller...",
  rebooting: "Restarting the board back to normal...",
  licence: "Contains code from esptool-js (Apache-2.0)",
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
  update: "Update controller",
  updateConfirmTitle: "Install the bundled controller firmware?",
  updateConfirmBody: "This erases and rewrites the Bluetooth chip's firmware and takes about a minute. Keep the board plugged in and this page open until it finishes. Audio and Bluetooth are down meanwhile.",
  updateConfirm: "Yes, update",
  updateCancel: "Cancel",
  updating: "Updating the controller. Do not unplug the board.",
  updatingPhase: (phase: string, pct: number) => `${phase} ${pct}%`,
  phases: { connecting: "Connecting", comparing: "Comparing", erasing: "Erasing", writing: "Writing", verifying: "Verifying" } as const,
  updated: "The controller was updated. The board is restarting; Bluetooth comes back in a moment.",
  updatedSkipped: "It already matched; nothing needed writing.",
  recovery: "The board is in controller updater mode. An update was interrupted or is unfinished, so Bluetooth is not running. Finish the update to bring it back.",
  recoveryBody: "Keep the board plugged in and this page open until it finishes. If you would rather use the board without Bluetooth for now, unplug it and hold B while plugging it back in.",
  finish: "Finish update",
  bundledProblem: (why: string) => `The bundled controller cannot be offered: ${why}`,
  fromMd5: "Identified by comparing its contents with the bundled version.",
} as const;
