import * as React from "react";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/Dialog";
import { Switch } from "../../components/ui/Switch";
import { useToast } from "../../components/ui/toastContext";
import type { UsbHideInfo } from "../../proto/info";
import type { LibraryController } from "../../session/library";
import { DONGLE_COPY as D } from "./dongleCopy";
import { USB_HIDE_COPY as H } from "./usbHideCopy";

function ConfirmDialog({ onCancel, onConfirm }: { onCancel: () => void; onConfirm: () => void }) {
  return (
    <Dialog onClose={onCancel} labelledBy="usb-hide-confirm-title" data-testid="usb-hide-confirm">
      <h2 id="usb-hide-confirm-title" className="field-card-title mb-2">
        {H.confirmTitle}
      </h2>
      <p className="field-text mb-2">{H.confirmBody1}</p>
      <p className="field-text mb-2">{H.confirmBody2}</p>
      <p className="field-text mb-4">{H.confirmBody3}</p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" data-autofocus onClick={onCancel} data-testid="usb-hide-cancel">
          {H.confirmCancel}
        </Button>
        <Button onClick={onConfirm} data-testid="usb-hide-go">
          {H.confirmGo}
        </Button>
      </div>
    </Dialog>
  );
}

/** Dongle > Audio > Hide USB audio. Turning it on asks first; turning it off does not. */
export function UsbHideCard({ library, hide }: { library: LibraryController; hide: UsbHideInfo }) {
  const toast = useToast();
  const [asking, setAsking] = React.useState(false);
  const [sending, setSending] = React.useState(false);
  const [failed, setFailed] = React.useState(false);

  const send = async (on: boolean) => {
    setSending(true);
    setFailed(false);
    try {
      const ok = (await library.setUsbHide(on)).kind === "done";
      setFailed(!ok);
      if (ok) toast(D.saved);
    } catch {
      setFailed(true);
    } finally {
      setSending(false);
    }
  };
  const toggle = (on: boolean) => {
    if (on) setAsking(true);
    else void send(false);
  };

  return (
    <section className="field field-card field-sc" data-testid="usb-hide-card" aria-labelledby="usb-hide-title">
      <div className="flex items-center justify-between gap-3">
        <h3 id="usb-hide-title" className="field-card-title">
          {H.toggleLabel}
        </h3>
        <Switch label={H.toggleLabel} checked={hide.enabled} disabled={sending} onChange={toggle} />
      </div>
      <p className="field-text mt-2">{H.help}</p>
      {hide.enabled && hide.hidden ? (
        <p className="field-hint mt-2" role="status" data-testid="usb-hide-status">
          {H.statusHidden}
        </p>
      ) : null}
      {failed ? (
        <p className="field-error mt-2" role="alert" data-testid="usb-hide-failed">
          {D.failed}
        </p>
      ) : null}
      {asking ? (
        <ConfirmDialog
          onCancel={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            void send(true);
          }}
        />
      ) : null}
    </section>
  );
}
