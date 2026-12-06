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
  <svg viewBox="0 0 14 14" className="mr-1.5 inline h-3.5 w-3.5 align-[-2px] text-success" aria-hidden>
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
    <section className="rounded-md border border-border bg-card p-4" data-testid="backup-card" aria-labelledby="backup-card-title">
      <h3 id="backup-card-title" className="mb-2 text-base font-semibold">
        {COPY.backupTitle}
      </h3>
      <div className="flex flex-col gap-2 text-sm leading-[1.55] text-muted-foreground">
        <p>{COPY.backupIntro}</p>
        <p>{COPY.backupNotIncluded}</p>
        <p className="text-[13px] text-(--text-3)">{COPY.backupPrivacy}</p>
        {!loading ? (
          <p className="text-foreground" data-testid="backup-board-line">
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
        {loading ? <span className="text-[13px] text-muted-foreground">{COPY.loading}</span> : null}
      </div>
      {card.kind === "saved" ? (
        <p role="status" className="mt-3 text-sm" data-testid="backup-saved">
          {TICK}
          {backupSaved(card.filename, card.effectCount, card.deviceCount)}
        </p>
      ) : null}
      {err ? (
        <div role="alert" className="mt-3 flex flex-wrap items-center gap-3 text-sm text-destructive" data-testid="backup-error">
          <span className="break-words">{err.text}</span>
        </div>
      ) : null}
    </section>
  );
}
