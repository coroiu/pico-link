import * as React from "react";
import { Button } from "../../components/ui/button";
import { OpError } from "../../proto/ops";
import type { LibraryController } from "../../session/library";
import { DONGLE_COPY as D } from "./dongleCopy";

type Result = "idle" | "open" | "full" | "failed";

/** Dongle > Phone > Allow a phone: opens the dongle's 60 s phone pairing window over USB (host op 28). */
export function PhoneCard({ library }: { library: LibraryController }) {
  const [sending, setSending] = React.useState(false);
  const [result, setResult] = React.useState<Result>("idle");

  const allow = async () => {
    setSending(true);
    setResult("idle");
    try {
      const outcome = await library.allowPhone();
      if (outcome.kind === "done") setResult("open");
      else if (outcome.kind === "rejected" && outcome.error === OpError.StoreFull) setResult("full");
      else setResult("failed");
    } catch {
      setResult("failed");
    } finally {
      setSending(false);
    }
  };

  return (
    <section className="field field-card field-sc mt-4" data-testid="phone-card" aria-labelledby="phone-card-title">
      <h3 id="phone-card-title" className="field-card-title mb-2">
        {D.phoneTitle}
      </h3>
      <p className="field-text mb-3">{D.phoneHelp}</p>
      <Button onClick={() => void allow()} disabled={sending} data-testid="phone-allow">
        {D.phoneButton}
      </Button>
      {result === "open" ? (
        <p className="field-hint mt-2" role="status" data-testid="phone-open">
          {D.phoneOpen}
        </p>
      ) : null}
      {result === "full" ? (
        <p className="field-error mt-2" role="alert" data-testid="phone-full">
          {D.phoneFull}
        </p>
      ) : null}
      {result === "failed" ? (
        <p className="field-error mt-2" role="alert" data-testid="phone-failed">
          {D.phoneFailed}
        </p>
      ) : null}
    </section>
  );
}
