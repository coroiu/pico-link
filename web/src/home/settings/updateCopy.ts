// Strings for the firmware Update card (bead pico-link-zj1c.1). Uma refines
// copy later; the load-bearing promises are "pairings and presets are kept"
// and "the board can always be finished".
export const UPDATE_COPY = {
  title: "Update firmware",
  intro: "Installs a new firmware file on this board over USB, with no buttons to press.",
  kept: "Your saved pairings, presets and settings are kept. They live in a part of the board's memory that the update never touches.",
  safe: "If the update is interrupted (cable pulled, tab closed), the board stays in update mode and nothing is lost. Reconnect it and press Resume. Update mode cannot be broken by a failed update.",
  chooseFile: "Choose firmware file (.uf2)...",
  boardLabel: "Board",
  hosted: "Download the latest release",
  hostedNone: "No hosted release is published yet. Choose a file.",
  fileLine: (name: string, kb: number) => `${name} - ${kb} KB`,
  start: "Update now",
  cancel: "Choose another file",
  restarting: "Restarting the board into update mode...",
  needContinue: "The board is in update mode. Allow this page to talk to it to continue.",
  continue: "Continue",
  resume: "Resume",
  audioNote: "Audio stops while the board updates.",
  done: "Update installed. The board is restarting; this page reconnects by itself.",
  phases: {
    preparing: "Checking the board...",
    erasing: "Erasing the old firmware...",
    writing: "Writing the new firmware...",
    verifying: "Checking what was written...",
    finalizing: "Activating...",
    rebooting: "Restarting...",
  },
  unsupported: "Firmware update needs a browser with WebUSB (Chrome or Edge).",
  fallback: "Alternative without WebUSB: hold BOOTSEL while plugging the board in and drag the .uf2 onto the RP2350 drive. Your pairings are kept that way too.",
  sector0Written: "The new firmware is on the board but could not be checked, so the board was not restarted.",
} as const;
