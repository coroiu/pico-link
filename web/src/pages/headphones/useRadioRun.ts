import * as React from "react";
import type { LibraryController } from "../../session/library";
import type { RadioOpOutcome } from "../../session/radio";
import { opErrorText } from "./devicesCopy";

/** Runs one radio action, then re-reads what it can change; its refusal, if any, is shown on the page. */
export type RunOp = (op: () => Promise<RadioOpOutcome>, options?: { searching: boolean }) => Promise<RadioOpOutcome>;

export function useRadioRun(library: LibraryController | null) {
  const [pending, setPending] = React.useState(false);
  const [error, setError] = React.useState<string | null>(null);
  const run: RunOp = async (op, options) => {
    setPending(true);
    setError(null);
    try {
      const outcome = await op();
      setError(opErrorText(outcome));
      // A search changes nothing saved, and the dongle stalls reads while it runs.
      if (!options?.searching) await library?.refreshLibrary();
      return outcome;
    } finally {
      setPending(false);
    }
  };
  return { pending, error, run };
}
