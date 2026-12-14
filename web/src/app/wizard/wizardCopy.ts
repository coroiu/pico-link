// Wizard strings (UX doc sec 3-5). The selector returns finished strings; components stay dumb.
import type { BoardId } from "../../update/binaryInfo";
import type { ChipPackage } from "../../update/chip";
import type { WizardActionId } from "./wizardTypes";

export const vv = (s: string): string => (s === "" || s.startsWith("v") ? s : `v${s}`);

export const KEPT = "Pairings, sound profiles and settings were kept.";

export const ROW_LABEL = { release: "Check the release", firmware: "Main firmware", controller: "Bluetooth chip", online: "Back online" } as const;

export const ACTION_LABEL: Record<WizardActionId, string> = {
  start: "Update now",
  chooseBootsel: "In update mode",
  chooseRunning: "Running Pico Link",
  allowBootrom: "Allow access",
  confirmBoard: "Install anyway",
  chipSwitch: "Install the right firmware",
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
    body: "The Bluetooth chip can only be checked by restarting the board into its updater for a few seconds. Audio drops while it checks. Nothing is written if it already matches.",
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

export const BOARD_NAME: Record<BoardId, string> = { pico_link_hw: "Pico Link board", pimoroni_plus2w: "Pimoroni Pico Plus 2 W", pico2_w: "Raspberry Pi Pico 2 W" };

const CHIP_FACT: Record<ChipPackage, string> = {
  rp2350a: "This board has an RP2350A chip, as on a Raspberry Pi Pico 2 W.",
  rp2350b: "This board has an RP2350B chip, so it is not a Raspberry Pi Pico 2 W.",
};

const PAIR_AGAIN = "After switching you may need to pair your headphones again.";

/** The chip-mismatch warning (bead pico-link-g40i.15) and its buttons. */
export const CHIP = {
  fact: CHIP_FACT,
  warning(s: { chip: ChipPackage; installed: BoardId | null; keep: BoardId | null; switchTo: BoardId[] }): { text: string; hint: string } {
    const about = s.keep
      ? `${s.keep === s.installed ? "It runs" : "You are about to install"} the ${BOARD_NAME[s.keep]} firmware`
      : `It runs the ${BOARD_NAME[s.installed ?? "pico2_w"]} firmware`;
    const text = `${CHIP_FACT[s.chip]} ${about}, which is not a supported setup.`;
    const hint: string[] = [];
    if (s.chip === "rp2350a") {
      hint.push(s.switchTo.length ? "The Raspberry Pi Pico 2 W firmware is the right one." : "The right firmware is the Raspberry Pi Pico 2 W one: restart without updating, then install that file.");
      if (s.keep) hint.push("It has no screen support: if you attached a screen, keep the current firmware.");
      else hint.push("It has no screen support: if you attached a screen, restart without updating.");
    } else {
      hint.push(s.switchTo.length ? "Install the firmware made for your board." : "Restart without updating, then install the file made for your board.");
    }
    if (s.switchTo.length) hint.push(PAIR_AGAIN);
    return { text, hint: hint.join(" ") };
  },
  switchLabel: (to: BoardId | null) => (to ? `Install ${BOARD_NAME[to]} firmware` : "Install selected firmware"),
  keepLabel: (b: BoardId) => `Keep ${BOARD_NAME[b]} firmware`,
};

export const PHASE = {
  preparing: "Checking the release before the board is touched...",
  starting: "Starting...",
  downloading: (v: string) => `Downloading ${v}...`,
  g1: { text: "Restarting the board into update mode. A few seconds.", hint: "The board's screen is off or frozen during this step. That is normal." },
  g1Headless: { text: "Restarting the board into update mode. A few seconds.", hint: "The board's light stops during this step. That is normal." },
  needContinue: { text: "The board is in update mode, but Chrome needs your OK to talk to it. In the list, pick RP2350 Boot.", hint: undefined },
  needConfirm: { text: "The installed firmware could not be identified. Choose your board.", hint: undefined },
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
  recovery: "Finishing the Bluetooth update",
  failed: "The update stopped",
  finish: "Finish the Bluetooth update",
  unfinished: "An update was not finished",
  unsupported: "Updating needs WebUSB",
  fileReady: "Install a firmware file",
  start: "Where is the board right now?",
  result: { both: (v: string) => `Pico Link is up to date · ${v}`, notOffered: (v: string) => `Main firmware updated to ${v}`, noUpdater: (v: string) => `Up to date · ${v}`, recovery: "Bluetooth is back", file: "Firmware installed" },
};

export const BODY = {
  finish: "The board started in its Bluetooth updater because an update was interrupted. Bluetooth is off until it is finished. What was already written is not written again.",
  unfinished: { firmware: "The main firmware step was interrupted. Continuing starts it again; that is safe to repeat.", controller: "The main firmware is installed. The Bluetooth chip step did not finish." },
  start: { bootsel: "Blank or new board, or you held BOOTSEL (Pico 2 W, Pimoroni) / the knob (Pico Link board) while plugging in.", running: "It is running normally, but this page is not connected to it." },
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
  controller: { updated: "Bluetooth chip: updated.", current: "Bluetooth chip: already up to date, nothing written.", notOffered: "Bluetooth chip: not updated. This release does not offer its image yet. If Bluetooth does not come back, open Settings > Advanced > Bluetooth chip." },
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
