import { Button } from "../../components/ui/button";
import type { EspController } from "../../session/espController";
import { useStore } from "../../session/store";
import { CONTROLLER_COPY as C } from "./controllerCopy";

/**
 * Bluetooth controller card (bead pico-link-zj1c.17, design sec 4): a read-only
 * "Check controller". Shown only on a board whose GET_INFO says it has an
 * updatable ESP32. No write is offered here (that is ESP-6).
 */
export function ControllerCard({ controller, supported }: { controller: EspController; supported: boolean }) {
  const st = useStore(controller.state);
  const busy = st.kind === "entering" || st.kind === "identifying";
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
        {st.kind === "failed" ? (
          <p role="alert" className="break-words text-destructive" data-testid="controller-failed">
            {st.message}
          </p>
        ) : null}
        {supported && !busy && st.kind !== "needAllow" ? (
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
