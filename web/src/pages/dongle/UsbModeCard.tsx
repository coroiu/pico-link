import * as React from "react";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/Dialog";
import { Segmented } from "../../components/ui/Segmented";
import { useToast } from "../../components/ui/toastContext";
import { useStore } from "../../session/store";
import { USB_CLASS_HIRES, foreignTrial } from "../../session/usbMode";
import type { UsbModeController } from "../../session/usbMode";
import { TRY_LATER } from "../tryLater";
import { DONGLE_COPY as D } from "./dongleCopy";
import { USB_COPY as U, usbModeName, usbModeMeaning } from "./usbModeCopy";

/** Shows the "now" toast once, wherever the user is on the page: the switch can finish after they left the card. */
export function UsbModeToaster({ controller }: { controller: UsbModeController }) {
  const toast = useToast();
  const { done } = useStore(controller.store);
  React.useEffect(() => {
    if (done === null) return;
    toast(U.done(done));
    controller.ackDone();
  }, [done, toast, controller]);
  return null;
}

function ConfirmDialog({ target, committed, onCancel, onConfirm }: { target: number; committed: number; onCancel: () => void; onConfirm: () => void }) {
  return (
    <Dialog onClose={onCancel} labelledBy="usb-confirm-title" data-testid="usb-confirm">
      <h2 id="usb-confirm-title" className="field-card-title mb-2">
        {U.confirmTitle(target)}
      </h2>
      <p className="field-text mb-2">{U.confirmMeaning(target)}</p>
      {target === USB_CLASS_HIRES ? <p className="field-text mb-2">{U.confirmHires}</p> : null}
      <p className="field-text mb-2">{U.confirmRestart}</p>
      <p className="field-text mb-2">{U.confirmNewDevice}</p>
      <p className="field-text mb-4">{U.confirmRevert(target, committed)}</p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" data-autofocus onClick={onCancel} data-testid="usb-cancel">
          {U.confirmCancel}
        </Button>
        <Button onClick={onConfirm} data-testid="usb-go">
          {U.confirmGo}
        </Button>
      </div>
    </Dialog>
  );
}

/** Dongle > Audio > USB audio. A pick asks first; the dongle restarts, so the card follows the controller across sessions. */
export function UsbModeCard({ controller }: { controller: UsbModeController }) {
  const state = useStore(controller.store);
  const [asking, setAsking] = React.useState<number | null>(null);
  const { usb } = state;
  if (!state.available || !usb || state.offered.length < 2) return null;

  // In `late` the segments are live again so the user can retry; the "still waiting" line stays.
  const busy = state.phase !== "rest" && state.phase !== "late";
  // An active class this page does not offer (a future one): name it, no control with nothing selected.
  const activeOffered = state.offered.includes(usb.active);
  const trial = foreignTrial(state);
  const checkingFor = state.phase === "checking" ? state.target : trial;
  const line = state.phase === "restarting" ? U.restarting : state.phase === "late" ? U.late : checkingFor !== null ? U.checking(checkingFor) : null;

  const pick = (cls: number) => {
    // The active mode is a no-op, except when a trial is pending: the committed mode then cancels it.
    if (cls === usb.active && !(trial !== null && cls === usb.committed && cls !== trial)) return;
    setAsking(cls);
  };
  const go = () => {
    const cls = asking;
    setAsking(null);
    if (cls !== null) void controller.switchTo(cls);
  };

  return (
    <section className="field field-card field-sc" data-testid="usb-card" aria-labelledby="usb-card-title">
      <h3 id="usb-card-title" className="field-card-title mb-2">
        {U.title}
      </h3>
      {activeOffered ? (
        <Segmented
          label={U.title}
          options={state.offered.map((cls) => ({
            value: cls,
            label: (
              <span className="flex flex-col items-center leading-tight">
                <span>{usbModeName(cls)}</span>
                <span className="text-[11px] font-normal opacity-80">{usbModeMeaning(cls)}</span>
              </span>
            ),
          }))}
          value={usb.active}
          disabled={busy}
          grid
          onChange={pick}
        />
      ) : (
        <p className="field-text" data-testid="usb-active-only">
          {usbModeName(usb.active)}
        </p>
      )}
      {U.help[usb.active] ? <p className="field-text mt-3">{U.help[usb.active]}</p> : null}
      {line ? (
        <p className="field-hint mt-2" role="status" data-testid="usb-status">
          {line}
        </p>
      ) : null}
      {state.failed ? (
        <p className="field-error mt-2" role="alert" data-testid="usb-failed">
          {state.tryLater ? TRY_LATER : D.failed}
        </p>
      ) : null}
      {state.reverted ? (
        <div className="mt-3 flex items-center justify-between gap-3" data-testid="usb-reverted">
          <p className="field-note" role="alert">
            {U.reverted(state.reverted.requested, state.reverted.back)}
          </p>
          <Button variant="outline" size="sm" onClick={() => controller.dismissReverted()} data-testid="usb-reverted-ok">
            {U.ok}
          </Button>
        </div>
      ) : null}
      {asking !== null ? <ConfirmDialog target={asking} committed={usb.committed} onCancel={() => setAsking(null)} onConfirm={go} /> : null}
    </section>
  );
}
