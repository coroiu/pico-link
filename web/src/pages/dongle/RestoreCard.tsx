import * as React from "react";
import { Button } from "../../components/ui/button";
import type { BackupController } from "../../session/backupController";
import { useStore } from "../../session/store";
import { COPY, changesSaved, failureCopy, fileErrorCopy, exportFailureCopy, needsPairingAfter, partialText, progressText, storeFullDetail } from "./backupCopy";
import type { ErrorCopy } from "./backupCopy";
import { RestoreReview } from "./RestoreReview";
import { pairingNames, totalChanges } from "./restoreFlow";
import type { RestoreState } from "./restoreFlow";

interface RestoreCardProps {
  controller: BackupController;
  libraryEffectNames: string[];
  boardEmpty: boolean;
  editorOpen: boolean;
  loading: boolean;
  maxEffects: number;
  maxDevices: number;
  onGoEffects: () => void;
  /** The board has no screen: there is nothing to do on the dongle itself. */
  headless?: boolean;
  /** The connected firmware has no 96 kHz audio setting. */
  noHires?: boolean;
}

const Headless = React.createContext(false);

const ICON_OK = (
  <svg viewBox="0 0 14 14" className="mr-1.5 inline h-4 w-4 align-[-2px] field-bk-ic-ok" aria-hidden>
    <path d="M2 7.5l3.2 3.2L12 3.5" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);
const ICON_WARN = (
  <svg viewBox="0 0 14 14" className="mr-1.5 inline h-4 w-4 align-[-2px] field-bk-ic-warn" aria-hidden>
    <path d="M7 1.5l6 10.5H1z M7 5.5v3 M7 10v.1" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinejoin="round" strokeLinecap="round" />
  </svg>
);
const ICON_ERR = (
  <svg viewBox="0 0 14 14" className="mr-1.5 inline h-4 w-4 align-[-2px] field-bk-ic-err" aria-hidden>
    <circle cx="7" cy="7" r="5.8" fill="none" stroke="currentColor" strokeWidth="1.4" />
    <path d="M4.8 4.8l4.4 4.4M9.2 4.8l-4.4 4.4" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
  </svg>
);

/** Focuses its heading when mounted (UX spec sec 7: step changes move focus). */
function useFocusOnMount() {
  const ref = React.useRef<HTMLHeadingElement>(null);
  React.useEffect(() => ref.current?.focus(), []);
  return ref;
}

function PairingBlock({ names }: { names: string[] }) {
  const headless = React.useContext(Headless);
  if (names.length === 0) return null;
  return (
    <div className="field-alert field-alert--warn field-bk-msg mt-3" data-testid="restore-pairing-after">
      <p>{needsPairingAfter(names)}</p>
      <p>{headless ? COPY.pairingHowHeadless : COPY.pairingHow}</p>
    </div>
  );
}

function ErrorBlock({ title, copy, onAction, extra, testId }: { title: string; copy: ErrorCopy; onAction: () => void; extra?: React.ReactNode; testId: string }) {
  const ref = useFocusOnMount();
  return (
    <div data-testid={testId}>
      <h3 ref={ref} tabIndex={-1} className="field-section field-bk-h mb-2 outline-none">
        {ICON_ERR}
        {title}
      </h3>
      <div role="alert" className="field-bk-err">
        <p className="break-words">{copy.text}</p>
      </div>
      <div className="field-bk-actions mt-3 flex flex-wrap gap-2">
        <Button onClick={onAction} data-testid="restore-error-action">
          {copy.button}
        </Button>
        {extra}
      </div>
    </div>
  );
}

/** "Restore from a backup" (UX spec sec 5): switches on the flow state. */
export function RestoreCard(props: RestoreCardProps) {
  return (
    <Headless.Provider value={props.headless ?? false}>
      <RestoreCardBody {...props} />
    </Headless.Provider>
  );
}

function RestoreCardBody({ controller, libraryEffectNames, boardEmpty, editorOpen, loading, maxEffects, maxDevices, onGoEffects, noHires }: RestoreCardProps) {
  const state: RestoreState = useStore(controller.flow);
  const inputRef = React.useRef<HTMLInputElement>(null);
  const chooseRef = React.useRef<HTMLButtonElement>(null);
  const [dragging, setDragging] = React.useState(false);

  const pick = () => inputRef.current?.click();
  const onFile = (file: File | undefined) => {
    if (file) void controller.loadFile(file);
  };

  // Cancel returns focus to "Choose backup file..." (UX spec sec 7).
  const prevKind = React.useRef(state.kind);
  React.useEffect(() => {
    if (state.kind === "idle" && prevKind.current !== "idle") chooseRef.current?.focus();
    prevKind.current = state.kind;
  }, [state.kind]);

  const act = (action: ErrorCopy["action"], restoreAgain: () => void) => () => {
    if (action === "reload") window.location.reload();
    else if (action === "chooseAnother") {
      void controller.dismiss();
      pick();
    }
    else if (action === "restoreAgain") restoreAgain();
    else void controller.retry();
  };

  let body: React.ReactNode;
  switch (state.kind) {
    case "idle":
    case "fileError":
    case "checking": {
      const fe = state.kind === "fileError" ? fileErrorCopy(state.error) : null;
      body = (
        <>
          <h3 id="restore-card-title" className="field-card-title mb-2">
            {COPY.restoreTitle}
          </h3>
          <p className="field-text">{COPY.restoreIntro}</p>
          {fe ? (
            <div className="mt-3" data-testid="restore-file-error">
              <p role="alert" className="field-bk-err">
                {ICON_ERR}
                {fe.text}
              </p>
            </div>
          ) : null}
          <div className="mt-3 flex flex-wrap items-center gap-3">
            {fe && fe.action === "reload" ? (
              <Button onClick={() => window.location.reload()} data-testid="restore-error-action">
                {fe.button}
              </Button>
            ) : null}
            <Button ref={chooseRef} variant="outline" onClick={pick} disabled={loading || state.kind === "checking"} data-testid="restore-choose">
              {fe && fe.action === "chooseAnother" ? COPY.chooseAnother : COPY.chooseFile}
            </Button>
            <span className="field-hint">{dragging ? COPY.dropActive : COPY.dropHint}</span>
          </div>
          {loading ? <p className="field-hint mt-2">{COPY.loading}</p> : null}
        </>
      );
      break;
    }
    case "staging":
      body = (
        <p role="status" aria-live="polite" className="field-bk-status" data-testid="restore-staging">
          {COPY.staging}
        </p>
      );
      break;
    case "review":
    case "upToDate":
      body = <RestoreReview controller={controller} state={state} libraryEffectNames={libraryEffectNames} boardEmpty={boardEmpty} editorOpen={editorOpen} noHires={noHires} />;
      break;
    case "storeFull":
      body = (
        <StoreFull controller={controller} state={state} libraryEffectNames={libraryEffectNames} maxEffects={maxEffects} maxDevices={maxDevices} onGoEffects={onGoEffects} />
      );
      break;
    case "backingUp":
      body = (
        <p role="status" aria-live="polite" className="field-bk-status" data-testid="restore-backing-up">
          {COPY.backingUp}
        </p>
      );
      break;
    case "backupFailed": {
      const c = exportFailureCopy(state.failure);
      body = (
        <ErrorBlock
          title={COPY.backupErrorTitle}
          testId="restore-backup-failed"
          copy={{ ...c, text: `Couldn't save a backup of this board, so nothing was restored. ${c.text}`, action: "retry", button: COPY.tryAgain }}
          onAction={() => void controller.confirm(true)}
          extra={
            <Button variant="outline" onClick={() => void controller.confirm(false)} data-testid="restore-without-backup">
              {COPY.restoreWithoutBackup}
            </Button>
          }
        />
      );
      break;
    }
    case "applying":
      body = <Applying state={state} />;
      break;
    case "done":
    case "partial":
      body = <Result state={state} controller={controller} />;
      break;
    case "failed": {
      const c = failureCopy(state.failure, state.phase, state.plan, state.held?.loaded.summary ?? null);
      body = (
        <ErrorBlock
          title={COPY.errorTitle}
          testId="restore-failed"
          copy={c}
          onAction={act(c.action, () => (state.held ? void controller.retry(true) : void controller.dismiss()))}
          extra={
            <Button variant="outline" onClick={() => void controller.dismiss()} data-testid="restore-failed-dismiss">
              {COPY.done}
            </Button>
          }
        />
      );
      break;
    }
  }

  return (
    <section
      className={`field field-card field-sc${dragging ? " field-bk-drag" : ""}`}
      data-testid="restore-card"
      aria-labelledby={state.kind === "idle" || state.kind === "fileError" || state.kind === "checking" ? "restore-card-title" : undefined}
      onDragOver={(e) => {
        if (state.kind !== "idle" && state.kind !== "fileError") return;
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragging(false);
        if (state.kind === "idle" || state.kind === "fileError") onFile(e.dataTransfer.files[0]);
      }}
    >
      <input ref={inputRef} type="file" accept=".json,application/json" className="hidden" data-testid="restore-file-input" onChange={(e) => {
        onFile(e.target.files?.[0]);
        e.target.value = "";
      }} />
      {body}
    </section>
  );
}

function StoreFull({ controller, state, libraryEffectNames, maxEffects, maxDevices, onGoEffects }: { controller: BackupController; state: Extract<RestoreState, { kind: "storeFull" }>; libraryEffectNames: string[]; maxEffects: number; maxDevices: number; onGoEffects: () => void }) {
  const ref = useFocusOnMount();
  const headless = React.useContext(Headless);
  void libraryEffectNames;
  return (
    <div data-testid="restore-store-full">
      <h3 ref={ref} tabIndex={-1} className="field-section field-bk-h outline-none">
        {COPY.reviewTitle}
      </h3>
      <p className="field-bk-file mt-1 break-all">{state.held.filename}</p>
      <div role="alert" className="field-alert field-bk-msg mt-4">
        <p className="font-semibold">{COPY.storeFullTitle}</p>
        <p>{storeFullDetail(state.effectsOver, state.devicesOver, maxEffects, maxDevices)}</p>
        {state.effectsOver > 0 ? (
          <p>
            <button type="button" className="field-bk-link" onClick={onGoEffects} data-testid="restore-go-effects">
              {COPY.storeFullEffectsHelp}
            </button>
          </p>
        ) : null}
        {state.devicesOver > 0 ? <p>{headless ? COPY.storeFullDevicesHelpHeadless : COPY.storeFullDevicesHelp}</p> : null}
      </div>
      <div className="field-bk-actions mt-4 flex flex-wrap justify-end gap-2">
        <Button variant="outline" onClick={() => void controller.dismiss()} data-testid="restore-cancel">
          {COPY.cancel}
        </Button>
        <Button onClick={() => void controller.retry()} data-testid="restore-check-again">
          {COPY.checkAgain}
        </Button>
      </div>
    </div>
  );
}

function Applying({ state }: { state: Extract<RestoreState, { kind: "applying" }> }) {
  const { done, total } = state;
  // Announce at most every 25%: the visible text updates live, the live region only on quartiles.
  const quartile = total > 0 ? Math.floor((done / total) * 4) : 0;
  const announced = progressText(Math.round((quartile * total) / 4), total);
  return (
    <div data-testid="restore-applying">
      <p className="field-bk-status mb-2" aria-hidden data-testid="restore-progress-text">
        {progressText(done, total)}
      </p>
      <span className="sr-only" role="status" aria-live="polite">
        {announced}
      </span>
      <progress className="field-progress w-full" max={Math.max(total, 1)} value={done} aria-label={progressText(done, total)} />
      <p className="field-hint mt-2">{COPY.keepPlugged}</p>
    </div>
  );
}

function Result({ state, controller }: { state: Extract<RestoreState, { kind: "done" | "partial" }>; controller: BackupController }) {
  const ref = useFocusOnMount();
  const total = state.status.total;
  const names = pairingNames(state.plan);
  if (state.kind === "done") {
    return (
      <div data-testid="restore-done-panel">
        <h3 ref={ref} tabIndex={-1} className="field-section field-bk-h mb-1 outline-none">
          {ICON_OK}
          {COPY.doneTitle}
        </h3>
        <p className="field-bk-status">{changesSaved(state.plan ? totalChanges(state.plan) : total)}</p>
        <PairingBlock names={names} />
        <div className="field-bk-actions mt-4 flex justify-end">
          <Button onClick={() => void controller.dismiss()} data-testid="restore-done">
            {COPY.done}
          </Button>
        </div>
      </div>
    );
  }
  return (
    <div data-testid="restore-partial-panel">
      <h3 ref={ref} tabIndex={-1} className="field-section field-bk-h mb-1 outline-none">
        {ICON_WARN}
        {COPY.partialTitle}
      </h3>
      <p className="field-bk-status break-words" data-testid="restore-partial-text">
        {partialText(state.status, total, state.plan, state.held?.loaded.summary ?? null)}
      </p>
      <p className="field-text mt-2">{COPY.partialRepeat}</p>
      <PairingBlock names={names} />
      <div className="field-bk-actions mt-4 flex flex-wrap justify-end gap-2">
        <Button variant="outline" onClick={() => void controller.dismiss()} data-testid="restore-done">
          {COPY.done}
        </Button>
        {state.held ? (
          <Button onClick={() => void controller.retry(true)} data-testid="restore-again">
            {COPY.restoreAgain}
          </Button>
        ) : null}
      </div>
    </div>
  );
}
