// Wizard strings (UX doc sec 3-5). The selector returns finished strings; components stay dumb.
import type { BoardId } from "../../update/binaryInfo";
import type { WizardActionId } from "./wizardTypes";

export const vv = (s: string): string => (s === "" || s.startsWith("v") ? s : `v${s}`);

export const KEPT = "Pairings, sound profiles and settings were kept.";
/** Instead of `KEPT` when the install changed between the Pimoroni and Pico 2 W builds. */
export const PAIR_AGAIN = "You may need to pair your headphones again.";

export const ROW_LABEL = { release: "Check the release", firmware: "Main firmware", controller: "Bluetooth chip", online: "Back online" } as const;

export const ACTION_LABEL: Record<WizardActionId, string> = {
  start: "Update now",
  chooseBootsel: "In update mode",
  chooseRunning: "Running Pico Link",
  allowBootrom: "Allow access",
  confirmBoard: "Install anyway",
  chipSwitch: "Switch to Pico 2 W firmware",
  chipKeep: "Keep current firmware",
  restartWithoutUpdating: "Restart board without updating",
  rpResume: "Resume",
  rpDismiss: "Close",
  allowUpdater: "Allow access",
  finish: "Finish update",
  continueResume: "Continue update",
  discard: "Discard",
  retryStart: "Try again",
  retryController: "Try again",
  connect: "Connect",
  fileStart: "Install this file",
  chooseFile: "Install from a file instead",
  refreshRelease: "Try again",
  done: "Done",
  close: "Close",
};

export const START_LABEL = { update: "Update now", current: "Check Bluetooth chip", repair: "Repair Bluetooth", pimoroni: "Update now" } as const;

export const PLAN = {
  update: (installed: string | null, target: string) => ({
    title: `Update to ${target}`,
    body: `${installed ? `Installed: ${installed}. ` : ""}This updates the main firmware, then the Bluetooth chip. About two minutes. Audio and Bluetooth are off meanwhile.`,
  }),
  current: (target: string) => ({
    title: `Main firmware is the latest (${target})`,
    body: "To check the Bluetooth chip, the board restarts into its updater for a few seconds. Audio stops during the check. If the chip is already up to date, nothing is written to it.",
  }),
  repair: (target: string) => ({
    title: "Bluetooth chip is not responding",
    body: `The board cannot bring Bluetooth up. This reinstalls the chip's firmware (and the main firmware first if it is not ${target}). About two minutes.`,
  }),
  pimoroni: (target: string) => ({ title: `Update to ${target}`, body: "This board has no separate Bluetooth chip, so only the main firmware is updated. Under a minute." }),
  pimoroniCurrent: (target: string) => ({ title: `Up to date (${target})`, body: "Nothing to do." }),
  loading: { title: "Checking for the latest release", body: "Looking up the latest release..." },
  unavailable: { title: "No release available", body: "The latest release could not be loaded right now. The board was not changed." },
  stale: "That update was for a different release. Start again from here.",
  chipPreview: "checked, written only if it differs",
  chipUnknown: "If this board has one",
};

/** Start screen (E6/E7): why the two board choosers are disabled. */
export const START_REASON = {
  loading: "Checking for the latest release...",
  unavailable: "Could not reach the release list. Check your connection.",
  retry: "Retry",
} as const;

const MADE_FOR: Record<BoardId, string> = { pimoroni_plus2w: "the Pimoroni Pico Plus 2 W", pico_link_hw: "the Pico Link board", pico2_w: "the Raspberry Pi Pico 2 W" };

/** The one chip warning (bead pico-link-g40i.15): a Pico 2 W with firmware for a board with a screen. */
export const CHIP = {
  warning(s: { keep: BoardId; canSwitch: boolean; chose: boolean }) {
    const what = `firmware made for ${MADE_FOR[s.keep]}`;
    return {
      text: `${s.chose ? `You chose ${what}, which has a screen, for` : `You're running ${what}, which has a screen, on`} a Raspberry Pi Pico 2 W, which has no screen. This setup isn't supported.`,
      hint: s.canSwitch ? "The Pico 2 W firmware has no screen support." : "To switch, restart without updating and install the Pico 2 W file. It has no screen support.",
    };
  },
  keepLabel: (chose: boolean) => (chose ? "Install it anyway" : "Keep current firmware"),
};

export const PHASE = {
  preparing: "Checking the release before the board is touched...",
  starting: "Starting...",
  downloading: (v: string) => `Downloading ${v}...`,
  g1: { text: "Restarting the board into update mode. A few seconds.", hint: "The board's screen is off or frozen during this step. That is normal." },
  g1Headless: { text: "Restarting the board into update mode. A few seconds.", hint: "The board's light stops during this step. That is normal." },
  needContinue: { text: "The board is in update mode, but Chrome needs your OK to talk to it. In the list, pick RP2350 Boot.", hint: undefined },
  needConfirm: { text: "The installed firmware could not be identified. Choose your board.", hint: undefined },
  looksLikePico2: "It looks like a Raspberry Pi Pico 2 W.",
  rp: { preparing: "Checking the board...", erasing: "Erasing the old firmware...", writing: "Writing the new firmware...", verifying: "Checking what was written...", finalizing: "Activating...", rebooting: "Restarting..." },
  rpDone: "Main firmware installed. Activating...",
  restartNoChange: "Restarting without changes",
  g3: "Main firmware installed. The board is restarting, then the Bluetooth chip is next. About 5 seconds.",
  g4: { text: "Restarting the board into its Bluetooth updater. The board's screen says Updating Bluetooth.", hint: undefined },
  needAllow: "The board is in its Bluetooth updater, but Chrome needs your OK. In the list, pick Pico Link ESP Updater.",
  esp: { connecting: "Connecting...", comparing: "Comparing...", erasing: "Erasing...", writing: "Writing...", verifying: "Verifying..." },
  espHint: "Do not unplug. The board's screen shows the same progress.",
  g6: "Bluetooth chip done. The board is restarting; Bluetooth comes back in a moment.",
  g7: "The board is still in its Bluetooth updater. It returns to normal by itself in about two minutes. Nothing more is needed.",
  g8: "Main firmware installed. The board is restarting. About 5 seconds.",
  late: "Still waiting for the board. If Chrome does not reconnect by itself, press Connect and pick Pico Link. Unplugging and replugging is safe now.",
  recoveryNeedsYou: "The board is in its Bluetooth updater because an update was interrupted.",
  halfWrittenHint: "Keep the board plugged in. To use the board without Bluetooth for now, unplug it and hold B while plugging it back in.",
};

export const BOARD_STATE = {
  unchanged: "The board was not changed.",
  rpHeld: "The board is in update mode and can always be finished. Nothing is lost.",
  sector0: "The new firmware is on the board but could not be checked, so the board was not restarted.",
  wrongBoard: "This image is for a different board. Nothing was written.",
  halfWritten: "Main firmware is updated. The Bluetooth chip may be half-written, so Bluetooth is off until this finishes. Keep the board plugged in.",
  chipUntouched: "Main firmware is updated. The Bluetooth chip was not changed.",
  recovery: "The board is in its Bluetooth updater. Finish the update to bring Bluetooth back.",
};

export const TITLE = {
  run: (target: string) => (target ? `Updating to ${target}` : "Updating"),
  file: "Installing firmware",
  cancelled: "Nothing was changed",
  recovery: "Finishing the Bluetooth update",
  failed: "The update stopped",
  finish: "Finish the Bluetooth update",
  unfinished: "An update was not finished",
  unsupported: "Updating needs WebUSB",
  usbOnly: "Updating needs a USB cable",
  fileReady: "Install a firmware file",
  start: "Where is the board right now?",
  result: { both: (v: string) => `Pico Link is up to date · ${v}`, notOffered: (v: string) => `Main firmware updated to ${v}`, noUpdater: (v: string) => `Up to date · ${v}`, recovery: "Bluetooth is back", file: "Firmware installed" },
};

export const BODY = {
  finish: "The board started in its Bluetooth updater because an update was interrupted. Bluetooth is off until it is finished. What was already written is not written again.",
  unfinished: { firmware: "The main firmware step was interrupted. Continuing starts it again; that is safe to repeat.", controller: "The main firmware is installed. The Bluetooth chip step did not finish." },
  start: { bootsel: "A new or blank board, or one you plugged in while holding BOOTSEL (Pico 2 W, Pimoroni) or the knob (Pico Link board).", running: "It is running normally, but this page is not connected to it." },
  usbOnly: "Connect with a USB cable to do this. Over Bluetooth this page can change settings, but it cannot update the dongle.",
  unsupported: "Alternative without WebUSB: hold BOOTSEL while plugging the board in and drag the .uf2 onto the RP2350 drive. Your pairings are kept that way too.",
};

export const FILE = {
  ready: (name: string, kb: number) => `${name} (${kb} KB). Pick where the board is, then it is checked and installed.`,
  readyConnected: (name: string, kb: number) => `${name} (${kb} KB). The board is restarted into update mode, then the file is installed.`,
  choose: "Choose a .uf2 firmware file for your board.",
  cancel: "Cancel",
  another: "Choose another file",
};

export const RESULT = {
  firmware: { updated: "Main firmware: updated.", current: (v: string) => `Main firmware: already ${v}, not rewritten.` },
  controller: { updated: "Bluetooth chip: updated.", current: "Bluetooth chip: already up to date, nothing written.", notOffered: "Bluetooth chip: not updated. This firmware release has no Bluetooth chip image to install, so the chip was left as it was. If Bluetooth stays off, open Settings > Advanced > Bluetooth chip." },
  recovery: "Bluetooth chip: update finished.",
  file: "Main firmware: installed.",
};

export const BOARD = {
  connected: (version: string | undefined, name: string) => `Board: connected${version ? ` · ${version}` : ""} · ${name}`,
  restarting: "Board: restarting (expected)",
  updateMode: "Board: in update mode",
  updater: "Board: in Bluetooth updater",
  none: "Board: not connected",
  notFound: "Board: not found",
};
