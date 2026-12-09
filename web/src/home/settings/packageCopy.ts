// Strings for the "Update everything" card (bead pico-link-zj1c.20).
import type { ControllerOutcome, ControllerPlan } from "../../session/packageController";

export const PACKAGE_COPY = {
  title: "Update everything",
  intro: "Brings the whole board up to the latest release in one go: first the main firmware, then the Bluetooth controller chip.",
  plan: {
    two: "Step 1: the main firmware (the board restarts). Step 2: the Bluetooth controller chip (skipped if it is already up to date). Audio and Bluetooth are down while this runs, about two minutes in all.",
    one: "This board has no separate Bluetooth chip, so only the main firmware is updated.",
    oldCustom: "This board has a separate Bluetooth chip, but the firmware on it is too old to update it. Step 1: the main firmware (the board restarts). Then the Bluetooth controller chip is updated as step 2 automatically, if this release offers one.",
    unknown: "This firmware cannot update the Bluetooth chip. If your board has one, update the main firmware first, then run this again. If it has none, only the main firmware is updated.",
  },
  kept: "Your pairings, presets and settings are kept.",
  keep: "Keep the board plugged in and this page open until it says it is finished.",
  start: (v: string) => `Update everything to ${v}`,
  preparing: "Checking the release before the board is touched...",
  step: (n: number, of: number, what: string) => `Step ${n} of ${of}: ${what}`,
  stepFirmware: "main firmware",
  stepController: "Bluetooth controller",
  switching: "Main firmware installed. Waiting for the board to come back, then the Bluetooth controller is next...",
  notOfferedNote: "The Bluetooth controller image for this release is not offered yet, so only the main firmware was updated. The controller already on the board keeps working only if it already matches this release's Bluetooth baud rate; if Bluetooth does not come back, use Update controller in the Bluetooth controller card.",
  resumeTitle: "A package update was not finished",
  resumeFirmware: "The main firmware step was interrupted. Continuing starts it again (it is safe to repeat). If the board is stuck in update mode, plug it in and continue.",
  resumeController: "The main firmware is installed, but the Bluetooth controller step did not finish. Continuing finishes it (anything already written is not rewritten).",
  resume: "Continue update",
  discard: "Forget it",
  doneTitle: (v: string) => `Everything is up to date (${v}).`,
  firmware: { updated: "Main firmware: updated.", current: "Main firmware: already up to date, not rewritten." } as const,
  controller: {
    updated: "Bluetooth controller: updated.",
    current: "Bluetooth controller: already up to date, nothing was written.",
    "not-offered": "Bluetooth controller: not updated, because its image is not offered with this release yet. The existing controller keeps working only if it already matches this release's baud rate; otherwise use Update controller.",
    "no-updater": "Bluetooth controller: not part of this board, so nothing to update.",
  } as Record<ControllerOutcome, string>,
  failedTitle: (stage: "prepare" | "firmware" | "controller") =>
    stage === "controller" ? "The main firmware is updated, but the Bluetooth controller step failed." : stage === "firmware" ? "The main firmware step could not start." : "The update could not start.",
  notChanged: "The board was not changed.",
  controllerFailedHint: "The controller may be half-written, so Bluetooth stays down until the controller update finishes. Try again; nothing already written is rewritten.",
  controllerUntouchedHint: "The controller itself was not changed. Try again.",
  retry: "Try again",
  dismiss: "Dismiss",
  planNote: (p: ControllerPlan) => (p === "not-offered" ? PACKAGE_COPY.notOfferedNote : ""),
} as const;
