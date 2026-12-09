import * as React from "react";
import { Button } from "../../components/ui/button";
import type { EspController } from "../../session/espController";
import { useStore } from "../../session/store";
import { CONTROLLER_COPY as C } from "./controllerCopy";

/**
 * Bluetooth controller card (bead pico-link-zj1c.17, design sec 4): a read-only
 * "Check controller" and "Update controller". Shown only on a board whose GET_INFO says it has an
 * updatable ESP32. The write is offered after a check (bead pico-link-zj1c.18).
 */
export function ControllerCard({ controller, supported }: { controller: EspController; supported: boolean }) {
  const st = useStore(controller.state);
  const busy = st.kind === "entering" || st.kind === "identifying" || st.kind === "updating";
  const [confirming, setConfirming] = React.useState(false);
  const recovering = st.kind === "recovery";
  const offerUpdate = supported && !busy && ((st.kind === "result" && controller.canUpdate(st.report)) || (st.kind === "failed" && st.retry === true));
  return (
    <section className="rounded-md border border-border bg-card p-4" data-testid="controller-card" aria-labelledby="controller-card-title">
      <h3 id="controller-card-title" className="mb-2 text-base font-semibold">
        {C.title}
      </h3>
      <div className="flex flex-col gap-2 text-sm leading-[1.55] text-muted-foreground">
        <p>{C.intro}</p>
        <p className="text-[13px] text-(--text-3)">{C.timing}</p>
        <p className="text-[13px]">
          <a className="underline" href={`${import.meta.env.BASE_URL}LICENSE.esptool-js`} target="_blank" rel="noreferrer" data-testid="controller-licence">
            {C.licence}
          </a>
        </p>
      </div>
      <div className="mt-3 flex flex-col gap-3 text-sm">
        {recovering ? (
          <div role="status" className="flex flex-col gap-2" data-testid="controller-recovery">
            <p>{C.recovery}</p>
            <p className="text-[13px] text-muted-foreground">{C.recoveryBody}</p>
            <div>
              <Button onClick={() => void controller.update()} data-testid="controller-finish">
                {C.finish}
              </Button>
            </div>
          </div>
        ) : null}
        {st.kind === "entering" ? <p role="status">{C.entering}</p> : null}
        {st.kind === "needAllow" ? (
          <div className="flex flex-wrap items-center gap-3">
            <p role="status">{C.needAllow}</p>
            <Button onClick={() => void controller.continueInUpdater()} data-testid="controller-continue">
              {C.continue}
            </Button>
            {st.error ? (
              <p role="alert" className="text-destructive" data-testid="controller-error">
                {st.error}
              </p>
            ) : null}
          </div>
        ) : null}
        {st.kind === "identifying" ? <p role="status">{C.identifying}</p> : null}
        {st.kind === "result" ? (
          <div role="status" className="flex flex-col gap-1" data-testid="controller-result">
            {st.report.installedVersion !== undefined ? <p data-testid="controller-installed">{C.installed(st.report.installedVersion || "unknown")}</p> : null}
            <p data-testid="controller-verdict" data-verdict={st.report.verdict}>
              {C.verdict(st.report)}
            </p>
            {st.report.identity.source === "md5" ? <p className="text-[13px] text-muted-foreground">{C.fromMd5}</p> : null}
            {st.report.bundledProblem ? <p className="text-warning">{C.bundledProblem(st.report.bundledProblem)}</p> : null}
            {st.rebooting ? <p className="text-[13px] text-muted-foreground">{C.rebooting}</p> : null}
          </div>
        ) : null}
        {st.kind === "updating" ? (
          <div role="status" className="flex flex-col gap-1" data-testid="controller-updating">
            <p>{C.updating}</p>
            {st.progress ? (
              <>
                <progress className="w-full" max={100} value={st.progress.total > 0 ? Math.floor((st.progress.done / st.progress.total) * 100) : 0} data-testid="controller-progress" />
                <p className="text-[13px]">{C.updatingPhase(C.phases[st.progress.phase], st.progress.total > 0 ? Math.floor((st.progress.done / st.progress.total) * 100) : 0)}</p>
              </>
            ) : null}
          </div>
        ) : null}
        {st.kind === "updated" ? (
          <div role="status" className="flex flex-col gap-1" data-testid="controller-updated">
            <p>{C.updated}</p>
            {st.written.length === 0 ? <p className="text-[13px] text-muted-foreground">{C.updatedSkipped}</p> : null}
          </div>
        ) : null}
        {st.kind === "failed" ? (
          <p role="alert" className="break-words text-destructive" data-testid="controller-failed">
            {st.message}
          </p>
        ) : null}
        {offerUpdate && !confirming ? (
          <div>
            <Button onClick={() => setConfirming(true)} data-testid="controller-update">
              {C.update}
            </Button>
          </div>
        ) : null}
        {offerUpdate && confirming ? (
          <div className="flex flex-col gap-2 rounded-md border border-border p-3" role="alertdialog" aria-label={C.updateConfirmTitle} data-testid="controller-update-confirm">
            <p className="font-medium">{C.updateConfirmTitle}</p>
            <p className="text-muted-foreground">{C.updateConfirmBody}</p>
            <div className="flex gap-2">
              <Button
                onClick={() => {
                  setConfirming(false);
                  void controller.update();
                }}
                data-testid="controller-update-go"
              >
                {C.updateConfirm}
              </Button>
              <Button variant="outline" onClick={() => setConfirming(false)}>
                {C.updateCancel}
              </Button>
            </div>
          </div>
        ) : null}
        {supported && !busy && !recovering && st.kind !== "needAllow" && !confirming ? (
          <div>
            <Button variant="outline" onClick={() => void (st.kind === "idle" ? controller.start() : (controller.reset(), controller.start()))} data-testid="controller-check">
              {st.kind === "result" || st.kind === "failed" ? C.checkAgain : C.check}
            </Button>
          </div>
        ) : null}
      </div>
    </section>
  );
}
