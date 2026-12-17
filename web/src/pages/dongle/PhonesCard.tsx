import * as React from "react";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/Dialog";
import { Switch } from "../../components/ui/Switch";
import { useToast } from "../../components/ui/toastContext";
import type { DeviceInfo } from "../../proto/info";
import { OpError } from "../../proto/ops";
import type { LibraryController, OpOutcome } from "../../session/library";
import { useStore } from "../../session/store";
import { TRY_LATER } from "../tryLater";
import { DONGLE_COPY as D } from "./dongleCopy";
import { PHONES_COPY as P } from "./phonesCopy";

/** How often a cable page re-reads GET_INFO while Phone control is On, so "a phone is asking to pair" shows up. */
const PENDING_POLL_MS = 2000;

function OffDialog({ headless, onCancel, onConfirm }: { headless: boolean; onCancel: () => void; onConfirm: () => void }) {
  return (
    <Dialog onClose={onCancel} labelledBy="phone-off-title" data-testid="phone-off-confirm">
      <h2 id="phone-off-title" className="field-card-title mb-2">
        {P.offTitle}
      </h2>
      <p className="field-text mb-4">{headless ? P.offBodyHeadless : P.offBodyScreen}</p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" data-autofocus onClick={onCancel} data-testid="phone-off-cancel">
          {P.offCancel}
        </Button>
        <Button onClick={onConfirm} data-testid="phone-off-go">
          {P.offGo}
        </Button>
      </div>
    </Dialog>
  );
}

interface PhonesCardProps {
  library: LibraryController;
  /** GET_INFO; the card exists only when it carries the Phone control byte (info_ver 11). */
  info: DeviceInfo | null | undefined;
  /** The board has no screen: the confirm is a press of its button. */
  headless: boolean;
  /** This page is on a Bluetooth link: only Off is possible, and it ends the link. */
  viaBle: boolean;
  /** GET_INFO re-read (cable pages poll it while a phone may be asking). */
  refreshInfo?: () => Promise<void>;
  /** This phone switched Phone control off over Bluetooth: the link is about to end. */
  onPhoneControlOff?: (headless: boolean) => void;
}

/** Dongle > Phones: the Phone control switch, the bonded phones, and the pre-approval for a phone the dongle cannot be pressed for. */
export function PhonesCard({ library, info, headless, viaBle, refreshInfo, onPhoneControlOff }: PhonesCardProps) {
  const toast = useToast();
  const lib = useStore(library.store);
  const phones = lib.snapshot?.phones;
  const control = info?.phoneControl;
  const [asking, setAsking] = React.useState(false);
  const [busy, setBusy] = React.useState<string | null>(null);
  const [error, setError] = React.useState<string | null>(null);

  const enabled = control?.enabled ?? false;
  const pollInfo = !viaBle && enabled && refreshInfo !== undefined;
  React.useEffect(() => {
    if (!pollInfo) return;
    const timer = setInterval(() => void refreshInfo?.().catch(() => undefined), PENDING_POLL_MS);
    return () => clearInterval(timer);
  }, [pollInfo, refreshInfo]);

  if (!control) return null;

  const pending = enabled && (control.confirmPending || phones?.pending === true);

  const run = async (key: string, op: () => Promise<OpOutcome>, onDone?: () => void) => {
    setBusy(key);
    setError(null);
    try {
      const outcome = await op();
      if (outcome.kind === "done") onDone?.();
      else if (outcome.kind === "tryLater") setError(TRY_LATER);
      else if (outcome.kind === "rejected" && outcome.error === OpError.NotReady) setError(P.letInOff);
      else setError(D.failed);
    } catch {
      setError(D.failed);
    } finally {
      setBusy(null);
    }
  };

  const turnOff = async () => {
    setBusy("control");
    setError(null);
    try {
      const outcome = await library.setPhoneControl(false);
      // Over Bluetooth the dongle drops this link as it answers, so the answer may never arrive: a timeout is the expected end.
      if (viaBle && (outcome.kind === "done" || outcome.kind === "timeout")) onPhoneControlOff?.(headless);
      else if (outcome.kind === "done") toast(P.saved);
      else setError(outcome.kind === "tryLater" ? TRY_LATER : D.failed);
    } catch {
      if (viaBle) onPhoneControlOff?.(headless);
      else setError(D.failed);
    } finally {
      setBusy(null);
    }
  };

  const toggle = (on: boolean) => {
    if (on) {
      // Only a cable switches it On; a Bluetooth link can only exist while it is On.
      if (!viaBle) void run("control", () => library.setPhoneControl(true), () => toast(P.saved));
    } else if (viaBle) {
      setAsking(true);
    } else {
      void turnOff();
    }
  };

  const windowOpen = enabled && phones?.windowOpen === true;
  const showLetIn = phones !== undefined && library.phoneAllowAvailable();

  return (
    <section className="field field-card field-sc" data-testid="phones-card" aria-labelledby="phones-title">
      <div className="flex items-center justify-between gap-3">
        <h3 id="phones-title" className="field-card-title">
          {P.toggleLabel}
        </h3>
        <Switch label={P.toggleLabel} checked={enabled} disabled={busy === "control" || (viaBle && !enabled)} onChange={toggle} />
      </div>
      {enabled ? <p className="field-text mt-2">{P.toggleHelp}</p> : <p className="field-hint mt-2" data-testid="phones-off-status">{P.statusOff}</p>}
      {pending ? (
        <p className="field-hint mt-2" role="status" data-testid="phones-pending">
          {headless ? P.pendingHeadless : P.pendingScreen}
        </p>
      ) : null}

      {phones ? (
        <div className="mt-4" data-testid="phones-list">
          {phones.phones.length === 0 ? (
            <p className="field-text" data-testid="phones-empty">
              {P.empty}
            </p>
          ) : (
            <ul className="flex flex-col gap-2">
              {phones.phones.map((ph) => (
                <li key={ph.slot} className="flex items-center justify-between gap-3" data-testid={`phone-row-${ph.slot}`}>
                  <span className="field-text">
                    {viaBle && ph.connected ? P.thisPhone : P.phone(ph.idTail)}
                    {ph.connected ? <span className="field-hint ml-2">{P.connected}</span> : null}
                  </span>
                  <Button variant="outline" size="sm" disabled={busy !== null} aria-label={P.forgetPhone(ph.idTail)} onClick={() => void run(`forget-${ph.slot}`, () => library.forgetPhone(ph.slot))} data-testid={`phone-forget-${ph.slot}`}>
                    {P.forget}
                  </Button>
                </li>
              ))}
            </ul>
          )}
          {phones.phones.length > 0 ? (
            <div className="mt-3 flex justify-end">
              <Button variant="outline" size="sm" disabled={busy !== null} onClick={() => void run("forget-all", () => library.forgetAllPhones())} data-testid="phone-forget-all">
                {P.forgetAll}
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}

      {showLetIn ? (
        <div className="mt-4" data-testid="phone-allow-next">
          <div className="flex items-center justify-between gap-3">
            <h4 className="field-card-title">{P.letInLabel}</h4>
            <Button variant="outline" size="sm" disabled={busy !== null || !enabled || windowOpen} onClick={() => void run("let-in", () => library.allowNextPhone())} data-testid="phone-allow-next-button">
              {P.letInButton}
            </Button>
          </div>
          <p className="field-text mt-2">{headless ? P.letInHelpHeadless : P.letInHelpScreen}</p>
          {windowOpen ? (
            <p className="field-hint mt-2" role="status" data-testid="phone-allow-next-open">
              {P.letInOpen}
            </p>
          ) : null}
          {enabled && phones && phones.phones.length >= 4 ? (
            <p className="field-hint mt-2" data-testid="phone-allow-next-replaces">
              {P.letInReplaces}
            </p>
          ) : null}
          {!enabled ? (
            <p className="field-hint mt-2" data-testid="phone-allow-next-off">
              {P.letInOff}
            </p>
          ) : null}
        </div>
      ) : null}

      {error ? (
        <p className="field-error mt-2" role="alert" data-testid="phones-error">
          {error}
        </p>
      ) : null}
      {asking ? (
        <OffDialog
          headless={headless}
          onCancel={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            void turnOff();
          }}
        />
      ) : null}
    </section>
  );
}
