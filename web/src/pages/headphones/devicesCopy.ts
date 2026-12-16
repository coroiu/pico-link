// Strings and rules for the Headphones page and the pairing flow. Failure lines follow the dongle's own
// (`failure_text` in core/src/render/wizard.rs); the busy gates follow
// core/src/app/host_op_radio.rs.
import { TRY_LATER } from "../tryLater";
import { OpError } from "../../proto/ops";
import { ConnectFailureReason } from "../../proto/radio";
import type { ConnectStep, RadioAttempt, RadioSnapshot } from "../../proto/radio";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { RadioOpOutcome } from "../../session/radio";

export const DEVICES_COPY = {
  title: "Headphones",
  codecAutomatic: "Automatic",
  maxSampleRate: "Max sample rate",
  rate96: "96 kHz",
  rate48: "48 kHz",
  gateTitle: "This function needs newer firmware",
  gateBody: "This Pico Link's firmware can't pair or switch headphones from this page. Update it, then reload.",
  gateButton: "Install or update firmware",
  loading: "Reading the dongle's headphones...",
  readError: "Couldn't read Bluetooth status from the dongle.",
  noneTitle: "No headphones saved yet",
  noneBody: "Put a pair in pairing mode, then search for them from here.",
  pair: "Pair new headphones",
  firstTitle: "Pair your first headphones",
  full: "8 headphones are saved, which is the most it holds. Forget one to pair another.",
  search: "Search for headphones",
  searchAgain: "Search again",
  searchWarnTitle: "Pause the sound to search?",
  searchAnyway: "Search anyway",
  stop: "Stop",
  dongleSearching: "Pico Link is searching from its own buttons.",
  inUse: "Pico Link is pairing or connecting from its own buttons. This page waits until it is done.",
  forgetBody: "Its pairing and settings are removed. Sound profiles stay.",
  reconnects: "Pico Link reconnects to the most recent pair by itself when it is plugged in.",
  unknownQuality: "This firmware doesn't report the saved choice. Applies at once.",
  appliesAtOnce: "Applies at once.",
  saved: "Saved on the dongle",
} as const;

/** Levels arrive only while audio is sent; one this fresh means something is playing. */
const LEVEL_FRESH_MS = 2000;

export function audioPlaying(text: HomeSnapshot): boolean {
  if (text.voice?.state === "on") return true;
  return text.linkConnected && text.levelPresent && text.uptimeMs - text.receivedMs < LEVEL_FRESH_MS;
}

export const STEP_NAMES: { step: ConnectStep; name: string; note: string }[] = [
  { step: "connecting", name: "Link", note: "Reaching the headphones" },
  { step: "pairing", name: "Pair", note: "Exchanging keys, saved on the dongle" },
  { step: "settingUpAudio", name: "Audio", note: "Opening the audio channel" },
  { step: "negotiatingCodec", name: "Codec", note: "Agreeing on the best codec" },
];

/** `[what happened, what to do about it]`. */
export function failureText(reason: ConnectFailureReason | undefined, step: ConnectStep | undefined): [string, string] {
  switch (reason) {
    case ConnectFailureReason.Timeout:
      return ["The headphones did not respond.", "Check they are on and in range."];
    case ConnectFailureReason.Rejected:
      return step === "settingUpAudio"
        ? ["The headphones refused the audio link.", "Put them back in pairing mode and try again."]
        : ["The headphones refused to pair.", "Remove Pico Link from their paired list."];
    case ConnectFailureReason.NoA2dpSink:
      return ["This device can't play audio.", "Pick a pair of headphones or a speaker."];
    case ConnectFailureReason.NeedsPin:
      return ["These headphones need a PIN.", "Pico Link can't enter a PIN code."];
    default:
      return ["Bluetooth reported an error.", "Try again."];
  }
}

/** `null` when there is nothing to tell the user. */
export function opErrorText(outcome: RadioOpOutcome): string | null {
  switch (outcome.kind) {
    case "done":
      return null;
    case "unavailable":
      return "This needs newer firmware.";
    case "timeout":
    case "failed":
      return "The dongle did not answer. Try again.";
    case "tryLater":
      return TRY_LATER;
    case "rejected":
      switch (outcome.error) {
        case OpError.DeviceBusy:
          return "The dongle is in use. Finish on the dongle, then try again.";
        case OpError.RadioBusy:
          return "Bluetooth is busy with another connection.";
        case OpError.NotReady:
          return "The dongle is still starting up. Try again in a moment.";
        case OpError.UnknownDevice:
          return "The dongle no longer sees that device. Search again.";
        case OpError.NotConnected:
          return "Those headphones are already disconnected.";
        case OpError.PairedFull:
          return "8 headphones are saved. Forget one first.";
        default:
          return "The dongle did not accept that.";
      }
  }
}

/** Which actions the dongle would refuse right now. */
export function radioGates(radio: RadioSnapshot) {
  const attempt = radio.attempt;
  const wizard = radio.deviceWizardOpen;
  const dongleOwns = wizard || attempt?.initiator === "device";
  const hostAttempt = attempt?.initiator === "host";
  return {
    dongleOwns,
    connectBlocked: dongleOwns || hostAttempt,
    disconnectBlocked: wizard || (attempt !== undefined && !hostAttempt),
    searchBlocked: dongleOwns || hostAttempt || radio.pairedFull || !radio.storeReady,
  };
}

/** What a connect in progress is doing, in words. */
export function attemptStatus(attempt: RadioAttempt): string {
  if (attempt.retries > 0) return "Not responding. Still trying.";
  if (attempt.step === "disconnecting") return "Disconnecting the current headphones...";
  if (attempt.initiator === "autoReconnect") return "Reconnecting automatically...";
  if (attempt.initiator === "device") return "Connecting from the dongle...";
  return "Connecting...";
}
