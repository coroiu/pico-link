import type * as React from "react";
import { Dialog } from "../components/ui/Dialog";
import { PAIR_DIALOG_COPY as C } from "../pages/dongle/phonesCopy";
import type { PairView } from "../transport/approval";
import type { PairingController } from "../session/pairing";
import { useStore } from "../session/store";

interface Words {
  title: string;
  body: string;
  /** Under the body: the live countdown. */
  note?: string;
  /** Primary action. */
  primary?: { label: string; run: (c: PairingController) => void };
  /** Secondary action. */
  secondary?: { label: string; run: (c: PairingController) => void };
  busy?: boolean;
}

const CLOSE = { label: C.close, run: (c: PairingController) => c.close() };

/** What the dialog says at each stage (exported for the copy review and the tests). */
export function pairWords(v: PairView): Words {
  const screenOrButton = <T,>(headless: T, screen: T) => (v.headless ? headless : screen);
  switch (v.stage) {
    case "connecting":
      return { title: C.connectingTitle, body: C.connectingBody, secondary: CLOSE, busy: true };
    case "phone":
      return { title: C.phoneTitle, body: C.phoneBody, secondary: CLOSE, busy: true };
    case "ask":
      return { title: C.askTitle, body: screenOrButton(C.askBodyHeadless, C.askBodyScreen), primary: { label: C.ask, run: (c) => c.ask() }, secondary: CLOSE };
    case "waiting":
      return { title: C.waitingTitle, body: screenOrButton(C.waitingHeadless, C.waitingScreen), note: C.countdown(v.secondsLeft), secondary: { label: C.cancel, run: (c) => c.cancel() }, busy: true };
    case "declined":
      return { title: C.declinedTitle, body: C.declinedBody, primary: { label: C.askAgain, run: (c) => c.ask() }, secondary: CLOSE };
    case "timedOut":
      return { title: C.timedOutTitle, body: screenOrButton(C.timedOutBodyHeadless, C.timedOutBodyScreen), primary: { label: C.askAgain, run: (c) => c.ask() }, secondary: CLOSE };
    case "cancelled":
      return { title: C.cancelledTitle, body: C.cancelledBody, primary: { label: C.askAgain, run: (c) => c.ask() }, secondary: CLOSE };
    case "cooldown":
      return { title: C.cooldownTitle, body: C.cooldownBody(v.cooldownS), secondary: CLOSE };
    case "full":
      return { title: C.fullTitle, body: C.fullBody, secondary: CLOSE };
    case "off":
      return { title: C.offTitle, body: screenOrButton(C.offBodyHeadless, C.offBodyScreen), secondary: CLOSE };
    case "dropped":
      return { title: C.droppedTitle, body: C.droppedBody, primary: { label: C.connectAgain, run: (c) => c.reconnect() }, secondary: CLOSE };
  }
}

/** The modal over the connect screen while the dongle decides about this phone. Nothing mounts when there is no stage. */
export function PairingDialog({ controller }: { controller: PairingController }): React.ReactElement | null {
  const view = useStore(controller.view);
  if (!view) return null;
  const w = pairWords(view);
  return (
    <Dialog labelledBy="pairing-title" data-testid="pairing-dialog">
      <h2 id="pairing-title" className="field-section mb-2" data-testid="pairing-title">
        {w.title}
      </h2>
      <p className="field-text" role="status" data-testid="pairing-body">
        {w.body}
      </p>
      {w.note ? (
        <p className="field-text mt-2" role="timer" data-testid="pairing-countdown">
          {w.note}
        </p>
      ) : null}
      {w.busy ? (
        <div className="field-track mt-3.5" aria-hidden="true">
          <div className="field-fill field-fill--indeterminate" />
        </div>
      ) : null}
      <div className="field-actions mt-3.5">
        {w.primary ? (
          <button type="button" className="field-btn field-btn--primary" onClick={() => w.primary!.run(controller)} data-autofocus data-testid="pairing-primary">
            {w.primary.label}
          </button>
        ) : null}
        {w.secondary ? (
          <button type="button" className={w.primary ? "field-btn field-btn--secondary" : "field-btn field-btn--primary"} onClick={() => w.secondary!.run(controller)} data-testid="pairing-secondary" {...(w.primary ? {} : { "data-autofocus": true })}>
            {w.secondary.label}
          </button>
        ) : null}
      </div>
    </Dialog>
  );
}
