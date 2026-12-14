import { Button } from "../../components/ui/button";
import type { RadioController, RadioState } from "../../session/radio";
import type { RunOp } from "./DevicesTab";
import { failureText, STEP_NAMES } from "./devicesCopy";
import { connectFailureReasonInfo } from "../../proto/radio";

interface ConnectCardProps {
  radio: RadioController;
  state: RadioState;
  nameOf: (addr: string) => string;
  connectBlocked: boolean;
  pending: boolean;
  run: RunOp;
}

/** The connect in progress (by step), or how the last one this page saw ended. */
export function ConnectCard({ radio, state, nameOf, connectBlocked, pending, run }: ConnectCardProps) {
  const { attempt } = state.snapshot;
  const outcome = state.outcome;

  if (attempt) {
    const at = STEP_NAMES.findIndex((s) => s.step === attempt.step);
    const status =
      attempt.retries > 0
        ? "Not responding. Still trying."
        : attempt.step === "disconnecting"
          ? "Disconnecting the current headphones..."
          : attempt.initiator === "autoReconnect"
            ? "Reconnecting automatically..."
            : attempt.initiator === "device"
              ? "Connecting from the dongle..."
              : "Connecting...";
    return (
      <section className="field-card mb-4" data-testid="connect-progress" aria-label="Connection progress">
        <h2 className="field-card-title mb-3 break-words">{nameOf(attempt.addr)}</h2>
        <ol className="mb-3 grid grid-cols-4 gap-1.5">
          {STEP_NAMES.map((s, i) => (
            <li key={s.step} aria-current={i === at ? "step" : undefined} data-state={i < at ? "done" : i === at ? "now" : "todo"} className="field-dev-step">
              {s.name}
            </li>
          ))}
        </ol>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p className="field-text" role="status">
            {status}
          </p>
          {attempt.initiator === "host" && radio.cancelAvailable() ? (
            <Button size="sm" variant="outline" disabled={pending} onClick={() => run(() => radio.cancelConnect(attempt.addr))}>
              Cancel
            </Button>
          ) : null}
        </div>
      </section>
    );
  }

  if (!outcome) return null;
  const name = nameOf(outcome.addr);
  const failed = outcome.result === "failed";
  const [cause, remedy] = failed ? failureText(outcome.reason, outcome.step) : ["", ""];
  const retryable = failed && outcome.reason !== undefined && connectFailureReasonInfo(outcome.reason).retryable;
  const headline = failed ? `Couldn't connect to ${name}` : outcome.result === "cancelled" ? "Cancelled" : `Connected to ${name}`;

  return (
    <section className={`field-card mb-4 ${failed ? "field-dev-failed" : ""}`} data-testid="connect-outcome" role={failed ? "alert" : "status"}>
      <h2 className="field-card-title break-words">{headline}</h2>
      {failed ? (
        <>
          <p className="field-text mt-2">{cause}</p>
          <p className="field-hint">{remedy}</p>
        </>
      ) : outcome.result === "okDegraded" ? (
        <p className="field-note mt-2">Using a fallback codec.</p>
      ) : null}
      <div className="mt-3 flex flex-wrap gap-2">
        {retryable ? (
          <Button size="sm" disabled={pending || connectBlocked} onClick={() => run(() => radio.connect(outcome.addr))}>
            Try again
          </Button>
        ) : null}
        <Button size="sm" variant="outline" onClick={() => radio.dismissOutcome()}>
          Dismiss
        </Button>
      </div>
    </section>
  );
}
