// Dumb components for the update wizard (bead pico-link-hzhp.4, W2). Everything here is driven by a
// `WizardView` prop; the only way a click reaches a controller is `dispatch(actionId, arg?)`, which the
// WizardModel's table maps to exactly one controller method. No safety logic, no controller imports.
// Styling is the existing web styling; Field tokens are W6.
import * as React from "react";
import { Button } from "../../components/ui/button";
import type { BoardId } from "../../update/binaryInfo";
import * as C from "./wizardCopy";
import type { BoardLine, RowStatus, WizardAction, WizardActionArg, WizardActionId, WizardDispatch, WizardProgress, WizardRow, WizardView } from "./wizardTypes";

const BOARD_NAME: Record<BoardId, string> = { pico_link_hw: "Pico Link board", pimoroni_plus2w: "Pimoroni Pico Plus 2 W" };

const BOARD_TONE: Record<BoardLine["tone"], string> = {
  ink: "text-foreground",
  accent: "text-accent",
  muted: "text-muted-foreground",
  warn: "text-warning",
};

const ROW_MARK: Record<RowStatus, string> = { pending: "○", active: "●", done: "✓", skipped: "–", needsYou: "!", failed: "×" };
const ROW_STATUS_TEXT: Record<RowStatus, string> = { pending: "not started", active: "in progress", done: "done", skipped: "skipped", needsYou: "needs you", failed: "failed" };
const ROW_TONE: Record<RowStatus, string> = {
  pending: "text-muted-foreground",
  active: "text-foreground",
  done: "text-success",
  skipped: "text-muted-foreground",
  needsYou: "text-warning",
  failed: "text-destructive",
};

export function BoardLineView({ line }: { line: BoardLine }) {
  return (
    <p className={`text-[13px] ${BOARD_TONE[line.tone]}`} data-testid="wizard-board-line" data-tone={line.tone}>
      {line.text}
    </p>
  );
}

export function ProgressBar({ progress }: { progress: WizardProgress }) {
  if (progress === null) return null;
  const det = progress.kind === "determinate";
  return (
    <div
      role="progressbar"
      aria-label="Update progress"
      aria-valuemin={det ? 0 : undefined}
      aria-valuemax={det ? 100 : undefined}
      aria-valuenow={det ? progress.percent : undefined}
      className="h-1.5 w-full overflow-hidden rounded-full bg-secondary"
      data-testid="wizard-progress"
      data-kind={progress.kind}
    >
      <div
        className={`h-full rounded-full bg-accent ${det ? "" : "w-1/3 animate-pulse"}`}
        style={det ? { width: `${progress.percent}%` } : undefined}
      />
    </div>
  );
}

/** Four rows, one bar: only the active / needs-you / failed row expands to show the phase and the bar. */
export function Stepper({ view }: { view: WizardView }) {
  if (view.rows.length === 0) return null;
  const expanded = view.rows.find((r) => r.status === "active" || r.status === "needsYou" || r.status === "failed");
  return (
    <ol className="flex flex-col gap-2" aria-label="Update steps" data-testid="wizard-stepper">
      {view.rows.map((r) => (
        <StepRow key={r.id} row={r} expanded={r === expanded} view={view} />
      ))}
    </ol>
  );
}

function StepRow({ row, expanded, view }: { row: WizardRow; expanded: boolean; view: WizardView }) {
  return (
    <li
      className="rounded-md border border-border px-3 py-2"
      aria-current={row.status === "active" || row.status === "needsYou" ? "step" : undefined}
      data-testid={`wizard-row-${row.id}`}
      data-status={row.status}
    >
      <div className="flex items-baseline gap-2 text-sm">
        <span aria-hidden="true" className={`w-4 text-center ${ROW_TONE[row.status]}`}>
          {ROW_MARK[row.status]}
        </span>
        <span className="font-medium">{row.label}</span>
        <span className="sr-only">{ROW_STATUS_TEXT[row.status]}</span>
        {row.note ? <span className={`text-[13px] ${row.tone === "warn" ? "text-warning" : "text-muted-foreground"}`}>{row.note}</span> : null}
      </div>
      {expanded ? (
        <div className="mt-2 flex flex-col gap-2 pl-6">
          {view.failure ? <FailureBlock failure={view.failure} /> : null}
          {view.phase ? <Phase phase={view.phase} /> : null}
          <ProgressBar progress={view.progress} />
          {view.confirm ? <ConfirmBlock confirm={view.confirm} /> : null}
        </div>
      ) : null}
    </li>
  );
}

function Phase({ phase }: { phase: { text: string; hint?: string } }) {
  return (
    <div data-testid="wizard-phase">
      <p className="text-sm">{phase.text}</p>
      {phase.hint ? <p className="text-[13px] text-muted-foreground">{phase.hint}</p> : null}
    </div>
  );
}

export function FailureBlock({ failure }: { failure: { message: string; boardState: string } }) {
  return (
    <div role="alert" className="flex flex-col gap-1 text-destructive" data-testid="wizard-failure">
      <p className="break-words text-sm">{failure.message}</p>
      <p className="text-[13px] text-muted-foreground" data-testid="wizard-board-state">
        {failure.boardState}
      </p>
    </div>
  );
}

const ConfirmContext = React.createContext<{ picked: BoardId | null; pick: (b: BoardId) => void }>({ picked: null, pick: () => {} });

/** The board-confirm choice (rp.needConfirm). The picked board travels as the `confirmBoard` action's argument. */
export function ConfirmBlock({ confirm }: { confirm: { why: "board" | "file"; boards: BoardId[] } }) {
  const { picked, pick } = React.useContext(ConfirmContext);
  return (
    <fieldset className="flex flex-col gap-1" data-testid="wizard-confirm" data-why={confirm.why}>
      <legend className="sr-only">Which board is this?</legend>
      {confirm.boards.map((b) => (
        <label key={b} className="flex items-center gap-2 text-sm">
          <input type="radio" name="wizard-board" checked={picked === b} onChange={() => pick(b)} />
          {BOARD_NAME[b]}
        </label>
      ))}
    </fieldset>
  );
}

const ROLE_VARIANT = { primary: "default", secondary: "outline", tertiary: "ghost" } as const;

export function Actions({ actions, dispatch, picked, onFile }: { actions: WizardAction[]; dispatch: WizardDispatch; picked: BoardId | null; onFile?: (file: File) => void }) {
  const primaryRef = React.useRef<HTMLButtonElement>(null);
  const fileRef = React.useRef<HTMLInputElement>(null);
  const primaryId = actions.find((a) => a.role === "primary")?.id ?? null;
  // Focus the primary action whenever it changes (a new screen or phase), so the keyboard continues where the eye is.
  React.useEffect(() => {
    primaryRef.current?.focus();
  }, [primaryId]);
  if (actions.length === 0) return null;
  const go = (id: WizardActionId) => {
    // The picker opens straight from the click (user activation); the file's bytes reach the model through onFile.
    if (id === "chooseFile") fileRef.current?.click();
    const arg: WizardActionArg | undefined = id === "confirmBoard" && picked ? picked : undefined;
    void dispatch(id, arg);
  };
  return (
    <div className="flex flex-wrap items-center gap-3" data-testid="wizard-actions">
      <input
        ref={fileRef}
        type="file"
        accept=".uf2"
        className="hidden"
        data-testid="wizard-file"
        onChange={(e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (f) onFile?.(f);
        }}
      />
      {actions.map((a) => (
        <Button
          key={a.id + a.role}
          ref={a.role === "primary" ? primaryRef : undefined}
          variant={ROLE_VARIANT[a.role]}
          disabled={a.disabled || (a.id === "confirmBoard" && picked === null)}
          onClick={() => go(a.id)}
          data-testid={`wizard-action-${a.id}`}
          data-role={a.role}
        >
          {a.label}
        </Button>
      ))}
    </div>
  );
}

function ScreenHead({ view }: { view: WizardView }) {
  const s = view.screen;
  switch (s.kind) {
    case "plan":
      return (
        <>
          <h2 id="wizard-title" className="text-lg font-semibold">{s.title}</h2>
          <p className="text-sm leading-[1.55] text-muted-foreground">{s.body}</p>
          {s.note ? <p className="text-[13px] text-warning" data-testid="wizard-note">{s.note}</p> : null}
        </>
      );
    case "run":
      return <h2 id="wizard-title" className="text-lg font-semibold">{s.title}</h2>;
    case "result":
      return (
        <>
          <h2 id="wizard-title" className={`text-lg font-semibold ${s.tone === "warn" ? "text-warning" : ""}`}>{s.title}</h2>
          <div className="flex flex-col gap-1 text-sm text-muted-foreground" data-testid="wizard-result-lines">
            {s.lines.map((l) => (
              <p key={l}>{l}</p>
            ))}
          </div>
        </>
      );
    case "start":
      return (
        <>
          <h2 id="wizard-title" className="text-lg font-semibold">{C.TITLE.start}</h2>
          <p className="text-sm text-muted-foreground"><strong className="font-medium text-foreground">{C.ACTION_LABEL.chooseBootsel}.</strong> {C.BODY.start.bootsel}</p>
          <p className="text-sm text-muted-foreground"><strong className="font-medium text-foreground">{C.ACTION_LABEL.chooseRunning}.</strong> {C.BODY.start.running}</p>
          {view.phase ? <p className="text-sm" data-testid="wizard-start-reason">{view.phase.text}</p> : null}
        </>
      );
    case "finish":
      return (
        <>
          <h2 id="wizard-title" className="text-lg font-semibold">{C.TITLE.finish}</h2>
          <p className="text-sm text-muted-foreground">{C.BODY.finish}</p>
        </>
      );
    case "unfinished":
      return (
        <>
          <h2 id="wizard-title" className="text-lg font-semibold">{C.TITLE.unfinished}</h2>
          <p className="text-sm text-muted-foreground">{C.BODY.unfinished[s.stage]}</p>
        </>
      );
    case "fileReady":
      return (
        <>
          <h2 id="wizard-title" className="text-lg font-semibold">{C.TITLE.fileReady}</h2>
          <p className="text-sm text-muted-foreground" data-testid="wizard-file-line">
            {s.name !== undefined && s.kb !== undefined ? (view.actions.some((a) => a.id === "fileStart") ? C.FILE.readyConnected(s.name, s.kb) : C.FILE.ready(s.name, s.kb)) : C.FILE.choose}
          </p>
          {s.error ? <p role="alert" className="text-sm text-destructive" data-testid="wizard-file-error">{s.error}</p> : null}
        </>
      );
    case "unsupported":
      return (
        <>
          <h2 id="wizard-title" className="text-lg font-semibold">{C.TITLE.unsupported}</h2>
          <p className="text-sm text-muted-foreground">{C.BODY.unsupported}</p>
        </>
      );
    case "hidden":
      return null;
  }
}

/** The wizard page. Renders nothing for a `hidden` view; the host decides what replaces it. */
export function UpdateWizard({ view, dispatch, onFile }: { view: WizardView; dispatch: WizardDispatch; onFile?: (file: File) => void }) {
  const [picked, setPicked] = React.useState<BoardId | null>(null);
  const ctx = React.useMemo(() => ({ picked, pick: setPicked }), [picked]);
  if (view.screen.kind === "hidden") return null;
  return (
    <ConfirmContext.Provider value={ctx}>
      <section
        className="mx-auto flex max-w-[640px] flex-col gap-4 rounded-md border border-border bg-card p-4"
        aria-labelledby="wizard-title"
        aria-busy={view.busy}
        data-testid="update-wizard"
        data-screen={view.screen.kind}
        data-busy={view.busy}
      >
        <ScreenHead view={view} />
        {view.boardLine ? <BoardLineView line={view.boardLine} /> : null}
        <Stepper view={view} />
        {/* Polite live region for phase changes; the visible phase text lives in the expanded row. */}
        <div className="sr-only" role="status" aria-live="polite" data-testid="wizard-live">
          {view.phase?.text ?? ""}
        </div>
        <Actions actions={view.actions} dispatch={dispatch} picked={picked} onFile={onFile} />
      </section>
    </ConfirmContext.Provider>
  );
}
