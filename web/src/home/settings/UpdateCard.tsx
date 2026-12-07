import * as React from "react";
import { Button } from "../../components/ui/button";
import type { UpdateController } from "../../session/updateController";
import { useStore } from "../../session/store";
import type { BoardId } from "../../update/binaryInfo";
import { BOARD_LABELS } from "../../update/sources";
import { UPDATE_COPY as C } from "./updateCopy";

/**
 * "Update firmware" card (design sec 8). Sits beside the Backup card in Settings.
 * `standalone` is the installer on the connect screens: no session, so the user
 * says whether the board is already in update mode or running. When a release
 * is hosted, one click downloads and installs it; a .uf2 file is the fallback.
 */
export function UpdateCard({
  controller,
  supported,
  standalone = false,
  installedVersion,
}: {
  controller: UpdateController;
  supported: boolean;
  standalone?: boolean;
  /** GET_INFO's version string of the connected board, if there is one. */
  installedVersion?: string;
}) {
  const st = useStore(controller.state);
  const [board, setBoard] = React.useState<BoardId>("pimoroni_plus2w");
  const fileRef = React.useRef<HTMLInputElement>(null);
  const latest = useStore(controller.latest)?.boards[board];

  React.useEffect(() => {
    if (supported) void controller.refreshLatest();
  }, [controller, supported]);

  const onFile = async (file: File | undefined) => {
    if (!file) return;
    controller.loadFile(file.name, new Uint8Array(await file.arrayBuffer()), board);
  };

  return (
    <section className="rounded-md border border-border bg-card p-4" data-testid="update-card" aria-labelledby="update-card-title">
      <h3 id="update-card-title" className="mb-2 text-base font-semibold">
        {standalone ? C.installTitle : C.title}
      </h3>
      <div className="flex flex-col gap-2 text-sm leading-[1.55] text-muted-foreground">
        <p>{standalone ? C.installIntro : C.intro}</p>
        {installedVersion !== undefined ? <p data-testid="update-installed">{C.installed(installedVersion)}</p> : null}
        <p data-testid="update-kept">{C.kept}</p>
        <p className="text-[13px] text-(--text-3)">{C.safe}</p>
      </div>
      {standalone ? (
        <div className="mt-3 text-sm leading-[1.55]" data-testid="update-bootsel-help">
          <p className="font-semibold">{C.bootselHead}</p>
          <ul className="list-disc pl-5 text-muted-foreground">
            <li>{C.bootselBlank}</li>
            <li>{C.bootselPimoroni}</li>
            <li>{C.bootselCustom}</li>
          </ul>
        </div>
      ) : null}
      {!supported ? (
        <p className="mt-3 text-sm" data-testid="update-unsupported">
          {C.unsupported} {C.fallback}
        </p>
      ) : (
        <div className="mt-3 flex flex-col gap-3 text-sm">
          {st.kind === "idle" || st.kind === "ready" ? (
            <div className="flex flex-wrap items-center gap-3">
              <label className="flex items-center gap-2">
                {C.boardLabel}
                <select
                  className="rounded-md border border-border bg-background px-2 py-1"
                  value={st.kind === "ready" ? st.board : board}
                  onChange={(e) => {
                    const b = e.target.value as BoardId;
                    setBoard(b);
                    controller.setBoard(b);
                  }}
                  data-testid="update-board"
                >
                  {(Object.keys(BOARD_LABELS) as BoardId[]).map((b) => (
                    <option key={b} value={b}>
                      {BOARD_LABELS[b]}
                    </option>
                  ))}
                </select>
              </label>
              {st.kind === "idle" && latest ? (
                standalone ? (
                  <>
                    <Button onClick={() => void controller.startFromBootsel(board)} data-testid="update-latest-bootsel">
                      {C.installLatest(latest.version)}
                    </Button>
                    <Button variant="outline" onClick={() => void controller.startFromRunning(board)} data-testid="update-latest-running">
                      {C.updateRunningLatest(latest.version)}
                    </Button>
                  </>
                ) : (
                  <Button onClick={() => void controller.start(board)} data-testid="update-latest">
                    {C.updateLatest(latest.version)}
                  </Button>
                )
              ) : null}
              <input ref={fileRef} type="file" accept=".uf2" className="hidden" data-testid="update-file" onChange={(e) => void onFile(e.target.files?.[0])} />
              <Button variant="outline" onClick={() => fileRef.current?.click()}>
                {st.kind === "ready" ? C.cancel : C.chooseFile}
              </Button>
              {st.kind === "ready" && latest ? (
                <Button variant="outline" onClick={() => controller.reset()} data-testid="update-back-to-latest">
                  {C.backToLatest}
                </Button>
              ) : null}
              {st.kind === "idle" && latest ? <span className="text-[13px] text-muted-foreground">{C.audioNote}</span> : null}
            </div>
          ) : null}
          {(st.kind === "ready" ? st.board : board) === "pico_link_hw" ? (
            <p className="text-warning" data-testid="update-esp32-note">
              {C.esp32Note}
            </p>
          ) : null}
          {st.kind === "ready" && st.error ? (
            <p role="alert" className="text-destructive" data-testid="update-error">
              {st.error}
            </p>
          ) : null}
          {st.kind === "idle" && st.error ? (
            <p role="alert" className="text-destructive" data-testid="update-error">
              {st.error}
            </p>
          ) : null}
          {st.kind === "ready" ? (
            <div className="flex flex-wrap items-center gap-3">
              <span data-testid="update-file-line">{C.fileLine(st.name, Math.round(st.image.data.length / 1024))}</span>
              {standalone ? (
                <>
                  <Button onClick={() => void controller.startFromBootsel()} data-testid="update-from-bootsel">
                    {C.fromBootsel}
                  </Button>
                  <Button variant="outline" onClick={() => void controller.startFromRunning()} data-testid="update-from-running">
                    {C.fromRunning}
                  </Button>
                </>
              ) : (
                <Button onClick={() => void controller.start()} data-testid="update-start">
                  {C.start}
                </Button>
              )}
              <span className="text-[13px] text-muted-foreground">{C.audioNote}</span>
            </div>
          ) : null}
          {st.kind === "downloading" ? (
            <p role="status" data-testid="update-downloading">
              {C.downloading(st.version)}
            </p>
          ) : null}
          {st.kind === "restarting" ? <p role="status">{C.restarting}</p> : null}
          {st.kind === "needContinue" ? (
            <div className="flex flex-wrap items-center gap-3">
              <p role="status">{C.needContinue}</p>
              <Button onClick={() => void controller.continueInBootsel()} data-testid="update-continue">
                {C.continue}
              </Button>
              <Button variant="outline" onClick={() => void controller.restartWithoutUpdating()} data-testid="update-restart">
                {C.restartOnly}
              </Button>
            </div>
          ) : null}
          {st.kind === "needConfirm" ? (
            <div className="flex flex-col gap-2" role="alert" data-testid="update-confirm">
              <p>{C.confirmUnknown}</p>
              <div className="flex gap-3">
                <Button onClick={() => void controller.confirmAndInstall()} data-testid="update-confirm-install">
                  {C.installAnyway}
                </Button>
                <Button variant="outline" onClick={() => void controller.restartWithoutUpdating()} data-testid="update-restart">
                  {C.restartOnly}
                </Button>
              </div>
            </div>
          ) : null}
          {st.kind === "idle" && st.notice ? (
            <p role="status" data-testid="update-notice">
              {st.notice}
            </p>
          ) : null}
          {st.kind === "updating" ? (
            <div role="status" data-testid="update-progress">
              <p>{C.phases[st.progress.phase]}</p>
              <progress className="mt-1 w-full" value={st.progress.done} max={st.progress.total} />
            </div>
          ) : null}
          {st.kind === "done" ? (
            <p role="status" data-testid="update-done">
              {standalone ? C.installDone : C.done}
            </p>
          ) : null}
          {st.kind === "failed" ? (
            <div role="alert" className="flex flex-col gap-2 text-destructive" data-testid="update-failed">
              <p className="break-words">
                {st.message}
                {st.sector0Written ? ` ${C.sector0Written}` : ""}
              </p>
              <div className="flex gap-3">
                {st.inBootsel ? (
                  <Button variant="outline" onClick={() => void controller.restartWithoutUpdating()} data-testid="update-restart">
                    {C.restartOnly}
                  </Button>
                ) : null}
                {st.held && st.reason !== "board" ? (
                  <Button onClick={() => void controller.resume()} data-testid="update-resume">
                    {C.resume}
                  </Button>
                ) : null}
                <Button variant="outline" onClick={() => controller.reset()}>
                  {C.cancel}
                </Button>
              </div>
              <p className="text-[13px] text-muted-foreground">{C.fallback}</p>
            </div>
          ) : null}
        </div>
      )}
    </section>
  );
}
