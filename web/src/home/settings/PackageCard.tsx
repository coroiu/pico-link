import { Button } from "../../components/ui/button";
import type { BoardContext, PackageController } from "../../session/packageController";
import { useStore } from "../../session/store";
import { PACKAGE_COPY as C } from "./packageCopy";

/**
 * "Update everything" (bead pico-link-zj1c.20): the one path that updates the main firmware and then the
 * Bluetooth controller. The step details (progress, Continue, confirm board) are the Update firmware and
 * Bluetooth controller cards, shown right below while their step runs.
 */
export function PackageCard({ controller, ctx, release, supported }: { controller: PackageController; ctx: BoardContext; release: string | null; supported: boolean }) {
  const st = useStore(controller.state);
  const busy = st.kind === "preparing" || st.kind === "firmware" || st.kind === "switching" || st.kind === "controller";
  const total = (plan: string) => (plan === "update" ? 2 : 1);
  return (
    <section className="rounded-md border border-border bg-card p-4" data-testid="package-card" aria-labelledby="package-card-title">
      <h3 id="package-card-title" className="mb-2 text-base font-semibold">
        {C.title}
      </h3>
      <div className="flex flex-col gap-2 text-sm leading-[1.55] text-muted-foreground">
        <p>{C.intro}</p>
        <p data-testid="package-plan">{ctx.espSupported ? C.plan.two : ctx.board === "other" ? C.plan.one : ctx.board === "custom" ? C.plan.oldCustom : C.plan.unknown}</p>
        <p className="text-[13px] text-(--text-3)">{C.kept}</p>
      </div>
      <div className="mt-3 flex flex-col gap-3 text-sm">
        {st.kind === "preparing" ? (
          <p role="status" data-testid="package-preparing">
            {C.preparing}
          </p>
        ) : null}
        {st.kind === "firmware" ? (
          <div role="status" data-testid="package-step" className="flex flex-col gap-1">
            <p className="font-medium">{C.step(1, total(st.plan), C.stepFirmware)}</p>
            {C.planNote(st.plan) ? <p className="text-warning" data-testid="package-note">{C.planNote(st.plan)}</p> : null}
            <p className="text-[13px] text-muted-foreground">{C.keep}</p>
          </div>
        ) : null}
        {st.kind === "switching" ? (
          <div role="status" data-testid="package-switching" className="flex flex-col gap-1">
            <p className="font-medium">{C.step(1, 2, C.stepFirmware)}</p>
            <p>{C.switching}</p>
            <p className="text-[13px] text-muted-foreground">{C.keep}</p>
          </div>
        ) : null}
        {st.kind === "controller" ? (
          <div role="status" data-testid="package-step" className="flex flex-col gap-1">
            <p className="font-medium">{C.step(2, 2, C.stepController)}</p>
            <p className="text-[13px] text-muted-foreground">{C.keep}</p>
          </div>
        ) : null}
        {st.kind === "resume" ? (
          <div role="alert" className="flex flex-col gap-2" data-testid="package-resume">
            <p className="font-medium">{C.resumeTitle}</p>
            <p>{st.stage === "firmware" ? C.resumeFirmware : C.resumeController}</p>
            <div className="flex gap-3">
              <Button onClick={() => void controller.resume(ctx)} data-testid="package-resume-go">
                {C.resume}
              </Button>
              <Button variant="outline" onClick={() => controller.discardResume()} data-testid="package-discard">
                {C.discard}
              </Button>
            </div>
          </div>
        ) : null}
        {st.kind === "done" ? (
          <div role="status" className="flex flex-col gap-1" data-testid="package-done">
            <p className="font-medium">{C.doneTitle(st.release)}</p>
            <p>{C.firmware[st.firmware]}</p>
            <p data-testid="package-controller-outcome" data-outcome={st.controller} className={st.controller === "not-offered" ? "text-warning" : undefined}>
              {C.controller[st.controller]}
            </p>
            <div>
              <Button variant="outline" onClick={() => controller.reset()} data-testid="package-dismiss">
                {C.dismiss}
              </Button>
            </div>
          </div>
        ) : null}
        {st.kind === "failed" ? (
          <div role="alert" className="flex flex-col gap-2 text-destructive" data-testid="package-failed">
            <p className="font-medium">{C.failedTitle(st.stage)}</p>
            <p className="break-words">{st.message}</p>
            {!st.changed && st.stage !== "firmware" ? <p className="text-[13px] text-muted-foreground">{C.notChanged}</p> : null}
            {st.stage === "controller" ? (
              <p className="text-[13px] text-muted-foreground" data-testid="package-failed-hint">
                {st.halfWritten ? C.controllerFailedHint : C.controllerUntouchedHint}
              </p>
            ) : null}
            <div className="flex gap-3">
              {st.retry ? (
                <Button
                  onClick={() => void (st.stage === "controller" ? controller.resume(ctx) : (controller.reset(), controller.start(ctx)))}
                  data-testid="package-retry"
                >
                  {C.retry}
                </Button>
              ) : null}
              <Button variant="outline" onClick={() => controller.reset()} data-testid="package-dismiss">
                {C.dismiss}
              </Button>
            </div>
          </div>
        ) : null}
        {st.kind === "idle" && supported && release ? (
          <div>
            <Button onClick={() => void controller.start(ctx)} disabled={busy} data-testid="package-start">
              {C.start(release)}
            </Button>
          </div>
        ) : null}
      </div>
    </section>
  );
}
