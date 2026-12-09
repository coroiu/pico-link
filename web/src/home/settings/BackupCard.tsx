import { Button } from "../../components/ui/button";
import type { BackupController } from "../../session/backupController";
import { useStore } from "../../session/store";
import { COPY, backupSaved, boardLine, exportFailureCopy } from "./backupCopy";
import { isRestoreBusy } from "./restoreFlow";

interface BackupCardProps {
  controller: BackupController;
  effectCount: number;
  deviceCount: number;
  /** Library snapshot not loaded yet. */
  loading: boolean;
}

const TICK = (
  <svg viewBox="0 0 14 14" className="mr-1.5 inline h-3.5 w-3.5 align-[-2px] field-bk-ic-ok" aria-hidden>
    <path d="M2 7.5l3.2 3.2L12 3.5" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);

/** "Back up this board" (UX spec sec 4): idle -> preparing -> saved | failed. */
export function BackupCard({ controller, effectCount, deviceCount, loading }: BackupCardProps) {
  const card = useStore(controller.card);
  const flow = useStore(controller.flow);
  const busy = isRestoreBusy(flow);
  const preparing = card.kind === "preparing";
  const disabled = preparing || loading || busy;
  const err = card.kind === "failed" ? exportFailureCopy(card.failure) : null;

  return (
    <section className="field field-card field-sc" data-testid="backup-card" aria-labelledby="backup-card-title">
      <h3 id="backup-card-title" className="field-card-title mb-2">
        {COPY.backupTitle}
      </h3>
      <div className="field-text flex flex-col gap-2">
        <p>{COPY.backupIntro}</p>
        <p>{COPY.backupNotIncluded}</p>
        <p className="field-hint">{COPY.backupPrivacy}</p>
        {!loading ? (
          <p className="field-bk-board" data-testid="backup-board-line">
            {boardLine(effectCount, deviceCount)}
          </p>
        ) : null}
      </div>
      <div className="mt-3 flex flex-wrap items-center gap-3">
        <Button onClick={() => void controller.downloadBackup()} disabled={disabled} data-testid="backup-download">
          {preparing ? (
            <>
              <span className="inline-block h-3.5 w-3.5 animate-spin rounded-full border-2 border-current border-t-transparent" aria-hidden />
              {COPY.backupPreparing}
            </>
          ) : (
            COPY.backupButton
          )}
        </Button>
        {loading ? <span className="field-hint">{COPY.loading}</span> : null}
      </div>
      {card.kind === "saved" ? (
        <p role="status" className="field-bk-status mt-3" data-testid="backup-saved">
          {TICK}
          {backupSaved(card.filename, card.effectCount, card.deviceCount)}
        </p>
      ) : null}
      {err ? (
        <div role="alert" className="field-error mt-3 flex flex-wrap items-center gap-3" data-testid="backup-error">
          <span className="break-words">{err.text}</span>
        </div>
      ) : null}
    </section>
  );
}
