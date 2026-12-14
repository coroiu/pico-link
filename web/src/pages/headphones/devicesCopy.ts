// Strings and rules for the Devices tab. Failure lines follow the dongle's own
// (`failure_text` in core/src/render/wizard.rs); the busy gates follow
// core/src/app/host_op_radio.rs.
import { OpError } from "../../proto/ops";
import { ConnectFailureReason } from "../../proto/radio";
import type { ConnectStep, RadioSnapshot } from "../../proto/radio";
import type { RadioOpOutcome } from "../../session/radio";

export const DEVICES_COPY = {
  title: "Headphones",
  codecAutomatic: "Automatic",
  gateTitle: "Devices needs newer firmware",
  gateBody: "This Pico Link's firmware can't pair or switch headphones from this page. Update it, then reload.",
  gateButton: "Install or update firmware",
  loading: "Reading the dongle's headphones...",
  readError: "Couldn't read Bluetooth status from the dongle.",
  savedTitle: "Your headphones",
  noneSaved: "No headphones saved yet.",
  pairTitle: "Pair new headphones",
  firstTitle: "Pair your first headphones",
  pairHelp: "Put your headphones in pairing mode, then search.",
  full: "8 headphones are saved, which is the most it holds. Forget one to pair another.",
  search: "Search",
  searchAgain: "Search again",
  searching: "Searching... This page may pause for about 10 seconds.",
  searchWarnTitle: "Pause the audio to search?",
  searchWarnBody: "Sound to your headphones stops for about 10 seconds while Pico Link searches, then comes back.",
  searchAnyway: "Search anyway",
  stop: "Stop",
  dongleSearching: "The dongle is searching. Pick from its screen.",
  nothingFound: "No headphones found. Check they are in pairing mode, then search again.",
  inUse: "Pico Link is pairing or connecting from its own buttons. This page waits until it is done.",
  forgetBody: "Its pairing and settings are removed. Effects stay.",
  qualityHelp: "Applies at once. The dongle doesn't report the saved choice to this page yet.",
} as const;

export const STEP_NAMES: { step: ConnectStep; name: string }[] = [
  { step: "connecting", name: "Link" },
  { step: "pairing", name: "Pair" },
  { step: "settingUpAudio", name: "Audio" },
  { step: "negotiatingCodec", name: "Codec" },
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
