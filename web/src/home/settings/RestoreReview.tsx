import * as React from "react";
import { Button } from "../../components/ui/button";
import type { BackupController } from "../../session/backupController";
import { COPY, deviceTag, formatMade, newerFirmwareNote, pairingNote, restoreButton, settingsChanged } from "./backupCopy";
import { effectTags, totalChanges } from "./restoreFlow";
import type { RestoreState } from "./restoreFlow";

type ReviewState = Extract<RestoreState, { kind: "review" | "upToDate" }>;

interface RestoreReviewProps {
  controller: BackupController;
  state: ReviewState;
  libraryEffectNames: string[];
  /** The library has nothing to lose: the back-up-first checkbox is hidden (D2). */
  boardEmpty: boolean;
  editorOpen: boolean;
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="grid grid-cols-1 gap-x-4 gap-y-0.5 border-t border-border py-2 first:border-t-0 sm:grid-cols-[110px_1fr]">
      <dt className="text-muted-foreground">{label}</dt>
      <dd>{children}</dd>
    </div>
  );
}

const WARN_BOX = "border-l-[3px] border-warning bg-secondary/40 px-3 py-2 text-sm leading-[1.55]";

/** The review is the confirmation (UX spec 5.4): the button names the change count. */
export function RestoreReview({ controller, state, libraryEffectNames, boardEmpty, editorOpen }: RestoreReviewProps) {
  const headingRef = React.useRef<HTMLHeadingElement>(null);
  React.useEffect(() => headingRef.current?.focus(), []);

  const { held, plan } = state;
  const summary = held.loaded.summary;
  const file = held.loaded.file;
  const total = totalChanges(plan);
  const tags = effectTags(
    summary.effects.map((e) => e.name),
    libraryEffectNames,
    plan,
  );
  const needPairing = plan.needPairing;
  const showBackupFirst = state.kind === "review" && !boardEmpty && !state.forceNoBackup;
  const backupFirst = state.kind === "review" && showBackupFirst && state.backupFirst;

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") void controller.dismiss();
  };

  return (
    <div onKeyDown={onKeyDown} data-testid="restore-review">
      {state.kind === "review" && state.notice ? (
        <p role="status" className={`mb-3 ${WARN_BOX}`} data-testid="restore-replan-notice">
          {COPY.replanNotice}
        </p>
      ) : null}
      <h3 ref={headingRef} tabIndex={-1} className="text-lg font-semibold outline-none">
        {COPY.reviewTitle}
      </h3>
      <p className="mt-1 break-all text-sm" data-testid="restore-filename">
        {held.filename}
      </p>
      <p className="text-[13px] text-(--text-3)" data-testid="restore-made">
        {formatMade(file.created, file.firmware, summary.board)}
      </p>

      {state.kind === "upToDate" ? (
        <div className="mt-4 flex flex-col gap-3">
          <p className="text-sm" data-testid="restore-uptodate">
            {COPY.upToDate}
          </p>
          {plan.skippedUnknown > 0 ? <p className={WARN_BOX}>{newerFirmwareNote(plan.skippedUnknown)}</p> : null}
          <div className="flex justify-end">
            <Button onClick={() => void controller.dismiss()} data-testid="restore-done">
              {COPY.done}
            </Button>
          </div>
        </div>
      ) : (
        <>
          <h4 className="mt-4 mb-1 text-sm font-semibold">{COPY.whatChanges}</h4>
          <dl className="text-sm" data-testid="restore-list">
            <Row label="Settings">{settingsChanged(plan.plan.settingsChanged)}</Row>
            <Row label="Effects">
              {summary.effects.length === 0 ? (
                <span className="text-muted-foreground">{COPY.noneInBackup}</span>
              ) : tags ? (
                <ul>
                  {tags.map((t) => (
                    <li key={t.name} className="break-words">
                      {t.name} <span className="text-muted-foreground">{t.tag === "new" ? "new" : "replaces the one on this board"}</span>
                    </li>
                  ))}
                </ul>
              ) : (
                `${plan.plan.effectsCreate} new, ${plan.plan.effectsOverwrite} replaced`
              )}
            </Row>
            <Row label="Headphones">
              {plan.devices.length === 0 ? (
                <span className="text-muted-foreground">{COPY.noneInBackup}</span>
              ) : (
                <ul className="flex flex-col gap-1">
                  {plan.devices.map((d, i) => {
                    const t = deviceTag(d.decision, d.effect);
                    return (
                      <li key={`${d.addr}-${i}`} className="break-words">
                        {d.name}{" "}
                        <span className="text-muted-foreground">
                          <span className={t.needsPairing ? "text-warning" : ""}>{t.tag}</span> · {t.effect}
                        </span>
                      </li>
                    );
                  })}
                </ul>
              )}
            </Row>
          </dl>

          {needPairing.length > 0 ? (
            <p className={`mt-4 ${WARN_BOX}`} data-testid="restore-pairing-note">
              {pairingNote(needPairing)}
            </p>
          ) : null}
          {plan.skippedUnknown > 0 ? (
            <p className={`mt-3 ${WARN_BOX}`} data-testid="restore-newer-fw">
              {newerFirmwareNote(plan.skippedUnknown)}
            </p>
          ) : null}
          <p className="mt-4 text-sm leading-[1.55] text-muted-foreground">{COPY.mergeSentence}</p>
          <p className="mt-2 text-sm text-muted-foreground">{COPY.audioSentence}</p>
          {showBackupFirst && state.kind === "review" ? (
            <label className="mt-3 flex items-center gap-2 text-sm">
              <input type="checkbox" checked={state.backupFirst} onChange={() => controller.toggleBackupFirst()} data-testid="restore-backup-first" />
              {COPY.backupFirst}
            </label>
          ) : null}
          {editorOpen ? (
            <p role="status" className="mt-3 text-sm text-warning" data-testid="restore-editor-open">
              {COPY.editorOpen}
            </p>
          ) : null}
          <div className="mt-4 flex flex-wrap justify-end gap-2">
            <Button variant="outline" onClick={() => void controller.dismiss()} data-testid="restore-cancel">
              {COPY.cancel}
            </Button>
            <Button onClick={() => void controller.confirm(backupFirst)} disabled={editorOpen} data-testid="restore-confirm">
              {restoreButton(total)}
            </Button>
          </div>
        </>
      )}
    </div>
  );
}
