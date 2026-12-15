import * as React from "react";
import { Button } from "../../components/ui/button";
import type { EspController } from "../../session/espController";
import { useStore } from "../../session/store";
import type { DeviceInfo } from "../../proto/info";
import { CONTROLLER_COPY as C } from "./controllerCopy";
import { espReported } from "./espReported";

/** One re-read of GET_INFO after the firmware said it is still reading the chip. */
export const ESP_REREAD_MS = 2000;

/**
 * Bluetooth controller card (bead pico-link-zj1c.17, design sec 4): a read-only
 * "Check controller" and "Update controller". Shown only on a board whose GET_INFO says it has an
 * updatable ESP32. The write is offered after a check (bead pico-link-zj1c.18).
 */
export function ControllerCard({ controller, supported, info, refreshInfo }: { controller: EspController; supported: boolean; /** Latest GET_INFO; the reported-version line shows from it. */ info?: DeviceInfo | null; /** Re-reads GET_INFO (used once when the chip is still being read). */ refreshInfo?: () => Promise<void> | void }) {
  const st = useStore(controller.state);
  const busy = st.kind === "entering" || st.kind === "identifying" || st.kind === "updating";
  const [confirming, setConfirming] = React.useState(false);
  const recovering = st.kind === "recovery";
  const [rereadDone, setRereadDone] = React.useState(false);
  const stillReading = espReported(info).kind === "pending";
  React.useEffect(() => {
    if (!stillReading || rereadDone || !refreshInfo) return;
    const t = setTimeout(() => {
      setRereadDone(true);
      void refreshInfo();
    }, ESP_REREAD_MS);
    return () => clearTimeout(t);
  }, [stillReading, rereadDone, refreshInfo]);
  const reported = espReported(info, rereadDone || !refreshInfo);
  const offerUpdate = supported && !busy && ((st.kind === "result" && controller.canUpdate(st.report)) || (st.kind === "failed" && st.retry === true));
  return (
    <section className="field field-controller field-sc" data-testid="controller-card" aria-labelledby="controller-card-title">
      <h3 id="controller-card-title" className="field-card-title mb-2">
        {C.title}
      </h3>
      <div className="field-text flex flex-col gap-2">
        <p>{C.intro}</p>
        {reported.kind !== "hidden" ? (
          <p data-testid="controller-reported" data-state={reported.kind}>
            {reported.kind === "pending" ? C.reportedPending : reported.kind === "version" ? C.reported(reported.version) : C.reportedNone}
          </p>
        ) : null}
        <p className="field-hint">{C.timing}</p>
        <p className="field-hint">
          <a className="underline" href={`${import.meta.env.BASE_URL}LICENSE.esptool-js`} target="_blank" rel="noreferrer" data-testid="controller-licence">
            {C.licence}
          </a>
        </p>
      </div>
      <div className="field-text mt-3 flex flex-col gap-3">
        {recovering ? (
          <div role="status" className="flex flex-col gap-2" data-testid="controller-recovery">
            <p>{C.recovery}</p>
            <p className="field-hint">{C.recoveryBody}</p>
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
              <p role="alert" className="field-error" data-testid="controller-error">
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
            {st.report.identity.source === "md5" ? <p className="field-hint">{C.fromMd5}</p> : null}
            {st.report.bundledProblem ? <p className="field-note">{C.bundledProblem(st.report.bundledProblem)}</p> : null}
            {st.rebooting ? <p className="field-hint">{C.rebooting}</p> : null}
          </div>
        ) : null}
        {st.kind === "updating" ? (
          <div role="status" className="flex flex-col gap-1" data-testid="controller-updating">
            <p>{C.updating}</p>
            {st.progress ? (
              <>
                <progress className="field-progress w-full" max={100} value={st.progress.total > 0 ? Math.floor((st.progress.done / st.progress.total) * 100) : 0} data-testid="controller-progress" />
                <p className="field-hint">{C.updatingPhase(C.phases[st.progress.phase], st.progress.total > 0 ? Math.floor((st.progress.done / st.progress.total) * 100) : 0)}</p>
              </>
            ) : null}
          </div>
        ) : null}
        {st.kind === "updated" ? (
          <div role="status" className="flex flex-col gap-1" data-testid="controller-updated">
            <p>{C.updated}</p>
            {st.written.length === 0 ? <p className="field-hint">{C.updatedSkipped}</p> : null}
          </div>
        ) : null}
        {st.kind === "failed" ? (
          <p role="alert" className="field-error break-words" data-testid="controller-failed">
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
          <div className="field-confirm flex flex-col gap-2" role="alertdialog" aria-label={C.updateConfirmTitle} data-testid="controller-update-confirm">
            <p className="field-confirm-title">{C.updateConfirmTitle}</p>
            <p className="field-text">{C.updateConfirmBody}</p>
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
