// Dumb components for the update wizard (bead pico-link-hzhp.4, W2). Everything here is driven by a
// `WizardView` prop; the only way a click reaches a controller is `dispatch(actionId, arg?)`, which the
// WizardModel's table maps to exactly one controller method. No safety logic, no controller imports.
// Styling is Field for web (W6): the `field-*` classes in index.css, scoped by `.field` on the wizard root.
import * as React from "react";
import { Button } from "../../components/ui/button";
import type { BoardId } from "../../update/binaryInfo";
import type { ChangelogEntry } from "../../update/sources";
import * as C from "./wizardCopy";
import type { BoardLine, RowStatus, WizardAction, WizardActionArg, WizardActionId, WizardDispatch, WizardProgress, WizardRow, WizardView } from "./wizardTypes";

const BOARD_NAME: Record<BoardId, string> = { pico_link_hw: "Pico Link board", pimoroni_plus2w: "Pimoroni Pico Plus 2 W", pico2_w: "Raspberry Pi Pico 2 W" };

const ROW_MARK: Record<RowStatus, string> = { pending: "○", active: "●", done: "✓", skipped: "–", needsYou: "!", failed: "×" };
const ROW_STATUS_TEXT: Record<RowStatus, string> = { pending: "not started", active: "in progress", done: "done", skipped: "skipped", needsYou: "needs you", failed: "failed" };

export function BoardLineView({ line }: { line: BoardLine }) {
  return (
    <p className="field-board" data-testid="wizard-board-line" data-tone={line.tone}>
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
      className="field-track"
      data-testid="wizard-progress"
      data-kind={progress.kind}
    >
      <div
        className={det ? "field-fill" : "field-fill field-fill--indeterminate"}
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
    <ol className="field-panel" aria-label="Update steps" data-testid="wizard-stepper">
      {view.rows.map((r) => (
        <StepRow key={r.id} row={r} expanded={r === expanded} view={view} />
      ))}
    </ol>
  );
}

function StepRow({ row, expanded, view }: { row: WizardRow; expanded: boolean; view: WizardView }) {
  return (
    <li
      className="field-step"
      aria-current={row.status === "active" || row.status === "needsYou" ? "step" : undefined}
      data-testid={`wizard-row-${row.id}`}
      data-status={row.status}
    >
      <div className="field-step-head">
        <span aria-hidden="true" className="field-step-mark">
          {ROW_MARK[row.status]}
        </span>
        <span className="field-step-label">{row.label}</span>
        <span className="sr-only">{ROW_STATUS_TEXT[row.status]}</span>
        {row.note ? <span className={row.tone === "warn" ? "field-step-note field-step-note--warn" : "field-step-note"}>{row.note}</span> : null}
      </div>
      {expanded ? (
        <div className="field-step-body">
          {view.failure ? <FailureBlock failure={view.failure} /> : null}
          {view.phase ? <Phase phase={view.phase} /> : null}
          <ProgressBar progress={view.progress} />
          {view.confirm ? <ConfirmBlock confirm={view.confirm} /> : null}
        </div>
      ) : null}
    </li>
  );
}

function Phase({ phase }: { phase: NonNullable<WizardView["phase"]> }) {
  return (
    <div data-testid="wizard-phase">
      <p className={phase.tone === "warn" ? "field-note" : "field-text"}>{phase.text}</p>
      {phase.hint ? <p className="field-hint">{phase.hint}</p> : null}
    </div>
  );
}

export function FailureBlock({ failure }: { failure: { message: string; boardState: string } }) {
  return (
    <div role="alert" className="field-alert" data-testid="wizard-failure">
      <p className="field-alert-message">{failure.message}</p>
      <p className="field-hint" data-testid="wizard-board-state">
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
    <fieldset className="field-options" data-testid="wizard-confirm" data-why={confirm.why}>
      <legend className="sr-only">Which board is this?</legend>
      {confirm.boards.map((b) => (
        <label key={b} className="field-option">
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
    <div className="field-actions" data-testid="wizard-actions">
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
          className={`field-btn field-btn--${a.role}`}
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

/** "What's new" for the releases the update brings, collapsed until opened. Notes are plain text, never HTML. */
export function Changelog({ entries }: { entries: ChangelogEntry[] }) {
  const count = entries.reduce((n, e) => n + e.sections.reduce((m, s) => m + s.items.length, 0), 0);
  return (
    <details className="field-panel field-changelog" data-testid="wizard-changelog">
      <summary className="field-changelog-summary">
        What&apos;s new <span className="field-hint">({count} {count === 1 ? "change" : "changes"})</span>
      </summary>
      {entries.map((e) => (
        <section key={e.version} className="field-changelog-release" data-testid={`wizard-changelog-${e.version}`}>
          <h2 className="field-changelog-version">
            v{e.version}
            {e.date ? <span className="field-hint"> {e.date}</span> : null}
          </h2>
          {e.sections.map((s) => (
            <div key={s.title}>
              <h3 className="field-changelog-heading">{s.title}</h3>
              <ul className="field-changelog-list">
                {s.items.map((it) => (
                  <li key={it}>{it}</li>
                ))}
              </ul>
            </div>
          ))}
        </section>
      ))}
    </details>
  );
}

function ScreenHead({ view }: { view: WizardView }) {
  const s = view.screen;
  switch (s.kind) {
    case "plan":
      return (
        <>
          <h1 id="wizard-title" className="field-title">{s.title}</h1>
          <p className="field-body">{s.body}</p>
          {s.note ? <p className="field-note" data-testid="wizard-note">{s.note}</p> : null}
          {s.changelog && s.changelog.length > 0 ? <Changelog entries={s.changelog} /> : null}
        </>
      );
    case "run":
      return <h1 id="wizard-title" className="field-title">{s.title}</h1>;
    case "result":
      return (
        <>
          <h1 id="wizard-title" className={s.tone === "warn" ? "field-title field-title--warn" : "field-title"}>{s.title}</h1>
          <div className="field-result" data-testid="wizard-result-lines">
            {s.lines.map((l) => (
              <p key={l}>{l}</p>
            ))}
          </div>
        </>
      );
    case "start":
      return (
        <>
          <h1 id="wizard-title" className="field-title">{C.TITLE.start}</h1>
          <p className="field-body"><strong>{C.ACTION_LABEL.chooseBootsel}.</strong> {C.BODY.start.bootsel}</p>
          <p className="field-body"><strong>{C.ACTION_LABEL.chooseRunning}.</strong> {C.BODY.start.running}</p>
          {view.phase ? <p className="field-text" data-testid="wizard-start-reason">{view.phase.text}</p> : null}
        </>
      );
    case "finish":
      return (
        <>
          <h1 id="wizard-title" className="field-title">{C.TITLE.finish}</h1>
          <p className="field-body">{C.BODY.finish}</p>
        </>
      );
    case "unfinished":
      return (
        <>
          <h1 id="wizard-title" className="field-title">{C.TITLE.unfinished}</h1>
          <p className="field-body">{C.BODY.unfinished[s.stage]}</p>
        </>
      );
    case "fileReady":
      return (
        <>
          <h1 id="wizard-title" className="field-title">{C.TITLE.fileReady}</h1>
          <p className="field-body" data-testid="wizard-file-line">
            {s.name !== undefined && s.kb !== undefined ? (view.actions.some((a) => a.id === "fileStart") ? C.FILE.readyConnected(s.name, s.kb) : C.FILE.ready(s.name, s.kb)) : C.FILE.choose}
          </p>
          {s.error ? <p role="alert" className="field-error" data-testid="wizard-file-error">{s.error}</p> : null}
        </>
      );
    case "unsupported":
      return (
        <>
          <h1 id="wizard-title" className="field-title">{C.TITLE.unsupported}</h1>
          <p className="field-body">{C.BODY.unsupported}</p>
        </>
      );
    case "usbOnly":
      return (
        <>
          <h1 id="wizard-title" className="field-title">{C.TITLE.usbOnly}</h1>
          <p className="field-body" data-testid="wizard-usb-only">{C.BODY.usbOnly}</p>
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
        className="field field-wizard"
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
