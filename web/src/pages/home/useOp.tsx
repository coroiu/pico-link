import * as React from "react";
import { useToast } from "../../components/ui/toastContext";
import { BleRefusedError } from "../../transport/ble";
import type { OpOutcome } from "../../session/library";

/** The dongle declined a change over Bluetooth (op 27): nothing was applied. */
export const TRY_LATER = "The dongle can't do that right now. Try again later.";
export const SAVED = "Saved on the dongle";

/** The message for a library op that did not go through; `null` when it did. */
export function libraryOpError(outcome: OpOutcome): string | null {
  switch (outcome.kind) {
    case "done":
      return null;
    case "editorOpen":
      return "The editor on the dongle is open. Close it there first.";
    case "unavailable":
      return "This needs newer firmware.";
    case "timeout":
      return "The dongle did not answer. Try again.";
    case "tryLater":
      return TRY_LATER;
    default:
      return "The dongle did not accept that.";
  }
}

/**
 * One change sent to the dongle from a Home card: the card is busy while it is in flight, a refusal shows in the card,
 * and success raises `done` as a toast. `op` resolves to the error text, or `null`.
 */
export function useOp() {
  const toast = useToast();
  const [pending, setPending] = React.useState(false);
  const [error, setError] = React.useState<string | null>(null);
  const run = (op: () => Promise<string | null>, done?: string) => {
    setPending(true);
    setError(null);
    void op()
      .catch((err: unknown) => (err instanceof BleRefusedError ? TRY_LATER : "The dongle did not answer. Try again."))
      .then((message) => {
        setPending(false);
        setError(message);
        if (message === null && done) toast(done);
      });
  };
  return { pending, error, run };
}

export function OpError({ error }: { error: string | null }) {
  return error ? (
    <p className="field-error mt-2" role="alert">
      {error}
    </p>
  ) : null;
}
