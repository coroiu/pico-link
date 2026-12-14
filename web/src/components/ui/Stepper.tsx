import type * as React from "react";
import "./ui.css";

export type StepStatus = "pending" | "current" | "done" | "failed";

export interface Step {
  id: string;
  label: React.ReactNode;
  note?: React.ReactNode;
  status: StepStatus;
}

const MARK: Record<StepStatus, string> = { pending: "", current: "", done: "✓", failed: "!" };
const SPOKEN: Record<StepStatus, string> = { pending: "waiting", current: "in progress", done: "done", failed: "failed" };

/** Numbered progress for a task with a strict order (pairing). The failing step is marked, in words too. */
export function Stepper({ steps, label }: { steps: readonly Step[]; label: string }) {
  return (
    <ol className="field pl-stepper" aria-label={label} aria-live="polite">
      {steps.map((s) => (
        <li key={s.id} data-status={s.status} data-testid={`step-${s.id}`} aria-current={s.status === "current" ? "step" : undefined}>
          <span className="pl-stepper-mark" aria-hidden="true">
            {MARK[s.status]}
          </span>
          <div className="min-w-0 flex-1">
            <b>{s.label}</b>
            <span className="sr-only"> ({SPOKEN[s.status]})</span>
            {s.note ? <span className="pl-stepper-note">{s.note}</span> : null}
          </div>
        </li>
      ))}
    </ol>
  );
}
