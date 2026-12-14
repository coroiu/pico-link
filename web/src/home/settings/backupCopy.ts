// Every user-visible string of the Backup / Restore flow (UX spec
// `.planning/design/2026-12-06-backup-restore-web-ux.md` sections 3-6), plus
// the plural helpers and the failure -> copy mapping. Components import
// strings from here only.
import type { BackupFailure } from "../../session/backup";
import type { BackupFileError } from "../../proto/backupFile";
import type { BackupBoard } from "../../proto/backup";
import { OpError } from "../../proto/ops";
import type { RestoreStatus } from "../../proto/ops";
import type { RestorePlanSummary } from "../../session/backup";
import type { BackupSummary } from "../../proto/backup";

// --- plurals ------------------------------------------------------------------
export const effects = (n: number): string => (n === 1 ? "1 effect" : `${n} effects`);
export const headphones = (n: number): string => (n === 1 ? "1 pair of headphones" : `${n} headphones`);
export const changes = (n: number): string => (n === 1 ? "1 change" : `${n} changes`);
export const items = (n: number): string => (n === 1 ? "1 item" : `${n} items`);

// --- static strings -------------------------------------------------------------
export const COPY = {
  settingsTitle: "Settings",
  codecTitle: "Headphone codec",
  codecHelp: "Automatic picks the best one both sides support. Changing the codec of connected headphones reconnects them.",
  codecFailed: "The dongle did not accept the change. Try again.",
  codecAutomatic: "Automatic",
  buttonTitle: "Button",
  buttonHelp: "Choose what the button on the dongle does.",
  buttonPress: "Press",
  buttonDouble: "Double press",
  buttonHold: "Hold (1 second)",
  buttonBootNote: "Hold while plugging in to update or recover firmware.",
  buttonFailed: "The dongle did not accept the change. Try again.",
  screenTitle: "Screen",
  brightnessLabel: "Brightness",
  brightnessHelp: "How bright the dongle's screen is. Dimmed states stay relative to this.",
  brightnessFailed: "The dongle did not accept the change. Try again.",
  sectionTitle: "Backup and restore",
  gateTitle: "Backup needs newer firmware",
  gateBody: "This dongle's firmware can't back up or restore yet. Update its firmware, then reload this page.",
  loading: "Loading the dongle's effects and headphones...",
  backupTitle: "Back up this board",
  backupIntro: "Saves your effects, your headphones' names and effect choices, and the dongle's settings (display, buffering, bitrate floor, Now Playing) to a file on this computer.",
  backupNotIncluded: "Not included: Bluetooth pairings. Each pairing only works with the board that made it, so after restoring onto another board you pair each pair of headphones once.",
  backupPrivacy: "The file contains your headphones' names and Bluetooth addresses. No keys or passwords.",
  backupButton: "Download backup",
  backupPreparing: "Preparing backup...",
  restoreTitle: "Restore from a backup",
  restoreIntro: "Adds the effects, headphones and settings from a backup file to this board. Nothing on this board is deleted.",
  chooseFile: "Choose backup file...",
  chooseAnother: "Choose another file",
  dropHint: "or drop it here",
  dropActive: "Drop to check this backup",
  staging: "Checking the backup against this board...",
  reviewTitle: "Restore from backup",
  whatChanges: "What changes on this board",
  mergeSentence: "Nothing on this board is deleted. Effects and headphones that are only on this board stay as they are. Where both have the same effect name or the same headphones, the backup's version is used.",
  audioSentence: "Audio may drop out for a moment while the board saves.",
  backupFirst: "Download a backup of this board first",
  editorOpen: "The effect editor is open on the dongle. Close it there (press B) to continue.",
  cancel: "Cancel",
  replanNotice: "Something changed on the dongle while you were reviewing. Here's the updated list.",
  upToDate: "This board already matches the backup. Nothing to restore.",
  done: "Done",
  storeFullTitle: "This board doesn't have room for this backup.",
  storeFullEffectsHelp: "Delete effects in the Effects tab.",
  storeFullDevicesHelp: "Forget headphones in the Devices tab, or on the dongle: Devices, select them, press X.",
  checkAgain: "Check again",
  backingUp: "Saving a backup of this board first...",
  restoreWithoutBackup: "Restore without a backup",
  tryAgain: "Try again",
  reloadPage: "Reload page",
  restoreAgain: "Restore again",
  keepPlugged: "Keep the dongle plugged in.",
  doneTitle: "Restore complete",
  partialTitle: "Restore partly finished",
  partialRepeat: "Restore the same file again to finish. It's safe to repeat: anything already restored is skipped, and nothing is duplicated or deleted.",
  pairingHow: "On the dongle, open Devices, select the headphones and press A. Put them in pairing mode, then press A again. Their effect and settings come back as soon as they pair.",
  pairingHowHeadless: "Open the Devices tab, put the headphones in pairing mode, search and pair them. Their effect and settings come back as soon as they pair.",
  noneInBackup: "none in this backup",
  settingsSame: "already the same",
  errorTitle: "Restore stopped",
  backupErrorTitle: "Backup failed",
  fileErrorTitle: "Can't use this file",
} as const;

// --- helpers --------------------------------------------------------------------
export function boardName(board: BackupBoard): string {
  switch (board) {
    case "pimoroni_pico_plus2_w":
      return "a Pimoroni Pico Plus 2 W";
    case "pico_link_hw":
      return "a Pico Link board";
    default:
      return "an unknown board";
  }
}

export function formatMade(created: string, firmware: string, board: BackupBoard): string {
  const d = new Date(created);
  const date = created && !Number.isNaN(d.getTime()) ? d.toLocaleDateString(undefined, { dateStyle: "medium" }) : "";
  const parts = [`${date ? `Made ${date} on ` : "Made on "}${boardName(board)}`];
  if (firmware) parts.push(`firmware ${firmware}`);
  return parts.join(" · ");
}

export const backupSaved = (filename: string, effectCount: number, deviceCount: number): string => `Saved ${filename}: ${effects(effectCount)}, ${headphones(deviceCount)} and settings.`;
export const boardLine = (effectCount: number, deviceCount: number): string => `This board: ${effects(effectCount)}, ${headphones(deviceCount)}.`;
export const settingsChanged = (n: number): string => (n === 0 ? COPY.settingsSame : `${n} changed`);
export const restoreButton = (total: number): string => `Restore ${changes(total)}`;
export const progressText = (done: number, total: number): string => `Restoring... ${done} of ${total}`;
export const changesSaved = (total: number): string => `${changes(total)} saved on this board.`;

export function deviceTag(decision: "newKeyless" | "updateBonded" | "updateKeyless", effect: string | null): { tag: string; needsPairing: boolean; effect: string } {
  const eff = `effect ${effect ?? "Off"}`;
  switch (decision) {
    case "newKeyless":
      return { tag: "added · needs pairing", needsPairing: true, effect: eff };
    case "updateBonded":
      return { tag: "updated · stays paired", needsPairing: false, effect: eff };
    default:
      return { tag: "updated · needs pairing", needsPairing: true, effect: eff };
  }
}

export function pairingNote(names: string[]): string {
  if (names.length === 1) return `${names[0]} will need pairing on this board. Pairings can't be copied between boards. Everything else about it is restored, so you only pair once.`;
  return `${names.length} headphones will need pairing on this board: ${names.join(", ")}. Pairings can't be copied between boards. Everything else about them is restored, so you only pair each one once.`;
}

export function needsPairingAfter(names: string[]): string {
  return names.length === 1 ? `${names[0]} needs pairing.` : `${names.length} headphones need pairing: ${names.join(", ")}.`;
}

export const newerFirmwareNote = (k: number): string => `This backup was made by newer firmware. ${items(k)} in it ${k === 1 ? "isn't" : "aren't"} understood by this board's firmware and will be skipped. Update this board's firmware to restore everything.`;

export function storeFullDetail(effectsOver: number, devicesOver: number, maxEffects: number, maxDevices: number): string {
  const parts: string[] = [];
  if (effectsOver > 0) parts.push(`delete ${effects(effectsOver)}`);
  if (devicesOver > 0) parts.push(`forget ${headphones(devicesOver)}`);
  return `It holds up to ${maxEffects} effects and ${maxDevices} headphones. To make room, ${parts.join(" and ")}, then try again.`;
}

export function partialText(status: RestoreStatus, total: number, summary: RestorePlanSummary | null, loaded: BackupSummary | null): string {
  const saved = status.done - status.failed;
  const name = status.failedKind === "effect" ? loaded?.effects[status.failedIndex]?.name : status.failedKind === "device" ? summary?.devices[status.failedIndex]?.name : undefined;
  const base = `${saved} of ${total} changes were saved. `;
  if (name === undefined) return `${base}${items(status.failed)} couldn't be saved.`;
  const more = status.failed > 1 ? ` and ${status.failed - 1} more` : "";
  return `${base}"${name}"${more} couldn't be saved.`;
}

// --- errors ---------------------------------------------------------------------

export type ErrorAction = "retry" | "chooseAnother" | "reload" | "restoreAgain";

export interface ErrorCopy {
  text: string;
  action: ErrorAction;
  /** Label of the recovery button. */
  button: string;
}

export function fileErrorCopy(error: BackupFileError): ErrorCopy {
  const another = (text: string): ErrorCopy => ({ text, action: "chooseAnother", button: COPY.chooseAnother });
  switch (error.kind) {
    case "notBackup":
      return another("This isn't a Pico Link backup file.");
    case "unsupportedVersion":
      return { text: "This backup was made by a newer version of this page. Reload the page to get the latest version, then try again.", action: "reload", button: COPY.reloadPage };
    case "corrupt":
      return another("This backup file is damaged and can't be read.");
    case "shaMismatch":
      return another("This backup file has been changed or cut short since it was saved, so it can't be trusted. Use an untouched copy.");
    case "badImage":
      return error.code === "unsupportedProto" ? another(NEWER_FW) : another("This backup file is damaged and can't be read.");
  }
}

const NEWER_FW = "This backup was made by newer firmware. Update this board's firmware, then try again.";

/** `before`: staging / review / backing up. `applyRefused`: APPLY was refused before any write. `during`: the restore was accepted (or may have been). */
export type FailurePhase = "before" | "applyRefused" | "during";

const PROBLEMS: Partial<Record<OpError, string>> = {
  [OpError.GainRange]: "a gain outside the allowed range",
  [OpError.FreqRange]: "a frequency outside the allowed range",
  [OpError.QRange]: "a Q value outside the allowed range",
  [OpError.PreampRange]: "a preamp outside the allowed range",
  [OpError.BandCount]: "too many bands",
  [OpError.ReservedBandKind]: "a band type this firmware doesn't know",
  [OpError.NameInvalid]: "a name that isn't allowed",
  [OpError.NameTaken]: "the same name as another effect in the backup",
  [OpError.InvalidRequest]: "damaged data",
};

export const OP_ERROR_NAMES: Record<number, string> = Object.fromEntries(Object.entries(OpError).map(([k, v]) => [v, k]));

/** Maps a `BackupFailure` to copy. `summary`/`loaded` name the offending record for `invalidContent`. */
export function failureCopy(failure: BackupFailure, phase: FailurePhase, summary: RestorePlanSummary | null, loaded: BackupSummary | null): ErrorCopy {
  const nothing = phase === "during" ? "" : " Nothing was changed.";
  const retry = (text: string): ErrorCopy => ({ text, action: "retry", button: COPY.tryAgain });
  const lost = phase === "during";
  switch (failure.kind) {
    case "unavailable":
      return { text: COPY.gateBody, action: "reload", button: COPY.reloadPage };
    case "notReady":
      return retry(`The dongle is still starting up. Try again in a few seconds.${nothing}`);
    case "busy":
      return retry(failure.reason === "editor" ? `The effect editor is open on the dongle. Close it there (press B), then try again.${nothing}` : `The dongle is busy pairing or connecting headphones. Wait for it to finish, then try again.${nothing}`);
    case "noSession":
    case "conflict":
      if (lost) return { text: LOST_DURING, action: "restoreAgain", button: COPY.restoreAgain };
      if (phase === "applyRefused") return retry(`The dongle's contents keep changing. Close any open screens on the dongle, then try again.${nothing}`);
      return retry(`The dongle dropped the upload. Try again.${nothing}`);
    case "storeFull":
      return retry(COPY.storeFullTitle);
    case "invalidContent": {
      let subject = "Something";
      if (failure.section === "effects") {
        const n = loaded?.effects[failure.index]?.name;
        if (n !== undefined) subject = `The effect "${n}"`;
      } else if (failure.section === "devices") {
        const n = summary?.devices[failure.index]?.name ?? loaded?.devices[failure.index]?.name;
        if (n !== undefined) subject = `The headphones "${n}"`;
      }
      if (failure.error === OpError.BlobVersion) return { text: NEWER_FW, action: "chooseAnother", button: COPY.chooseAnother };
      const problem = PROBLEMS[failure.error] ?? "damaged data";
      return { text: `${subject} in this backup has ${problem}, so it can't be restored.${nothing}`, action: "chooseAnother", button: COPY.chooseAnother };
    }
    case "timeout":
    case "transport":
      return lost ? { text: LOST_DURING, action: "restoreAgain", button: COPY.restoreAgain } : retry(`Lost contact with the dongle. Check it's plugged in, then try again.${nothing}`);
    case "crcMismatch":
      return retry("The backup got garbled on its way from the dongle. Try again.");
    case "badReply":
      return { text: "The dongle sent a reply this page doesn't understand. Reload the page and try again. If it keeps happening, update the dongle's firmware.", action: "reload", button: COPY.reloadPage };
    case "rejected":
      return retry(`The dongle refused the restore (error ${OP_ERROR_NAMES[failure.error] ?? failure.error}).${nothing}`);
  }
}

const LOST_DURING = "Lost contact with the dongle during the restore. Reconnect it, then restore the same file again. It's safe to repeat: nothing is duplicated or deleted.";

/** Backup (export) failures: never "nothing changed" noise, a plain retry. */
export function exportFailureCopy(failure: BackupFailure): ErrorCopy {
  if (failure.kind === "timeout" || failure.kind === "transport") return { text: "Lost contact with the dongle. Check it's plugged in, then try again.", action: "retry", button: COPY.tryAgain };
  const c = failureCopy(failure, "before", null, null);
  return { ...c, text: c.text.replace(" Nothing was changed.", "") };
}
