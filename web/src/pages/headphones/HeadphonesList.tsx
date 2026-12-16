import * as React from "react";
import { useApp } from "../../app/appContext";
import { Button } from "../../components/ui/button";
import { useToast } from "../../components/ui/toastContext";
import type { LibraryController } from "../../session/library";
import type { RadioController } from "../../session/radio";
import { useStore } from "../../session/store";
import { ConnectCard } from "./ConnectCard";
import { ForgetDialog } from "./ForgetDialog";
import { USB_CLASS_HIRES } from "../../session/usbMode";
import { HeadphoneRow } from "./HeadphoneRow";
import { DEVICES_COPY as C, radioGates } from "./devicesCopy";
import { useRadioRun } from "./useRadioRun";

/**
 * The saved headphones: connect, disconnect, forget, and each one's codec, LDAC quality and sound profile. On a Pico
 * Link without a screen this is the only place any of it happens. Protocol of record: section 13 of
 * `.planning/design/2026-09-27-iface6-eq-management-protocol.md`.
 */
export function HeadphonesList({ radio, library }: { radio: RadioController; library: LibraryController }) {
  const { text, headless, controllerDown, openPairing, openWizard, usbMode } = useApp();
  const hiresOffered = useStore(usbMode.store).offered.includes(USB_CLASS_HIRES);
  const state = useStore(radio.store);
  const lib = useStore(library.store);
  const toast = useToast();
  const { pending, error, run } = useRadioRun(library);
  const [open, setOpen] = React.useState<string | null>(null);
  const [forgetting, setForgetting] = React.useState<string | null>(null);

  if (!radio.opsAvailable()) {
    return (
      <div className="field field-card mx-auto max-w-[520px] text-center" data-testid="devices-firmware-gate">
        <h2 className="field-section mb-2">{C.gateTitle}</h2>
        <p className="field-body mb-4">{C.gateBody}</p>
        <Button variant="outline" onClick={() => openWizard("connect")}>
          {C.gateButton}
        </Button>
      </div>
    );
  }

  const snap = lib.snapshot;
  if (!snap || (state.phase !== "ready" && state.phase !== "error")) {
    return (
      <p className="field field-body text-center" data-testid="devices-loading">
        {C.loading}
      </p>
    );
  }

  const gates = radioGates(state.snapshot);
  const nameOf = (addr: string) => snap.devices.find((d) => d.addr === addr)?.name || state.snapshot.scan.find((e) => e.addr === addr)?.name || addr;
  const full = state.snapshot.pairedFull || snap.devices.length >= snap.maxDevices;
  const forget = snap.devices.find((d) => d.addr === forgetting);
  const sorted = [...snap.devices].sort((a, b) => Number(b.connected) - Number(a.connected));

  /** A setting that applies at once: confirm it once the dongle has taken it. */
  const save: typeof run = async (op, options) => {
    const outcome = await run(op, options);
    if (outcome.kind === "done") toast(C.saved);
    return outcome;
  };

  return (
    <div className="field" data-testid="devices-tab">
      {state.phase === "error" ? (
        <p className="field-error mb-3" role="alert">
          {C.readError}
        </p>
      ) : null}
      {gates.dongleOwns ? (
        <p className="field-note mb-3" role="status" data-testid="devices-in-use">
          {C.inUse}
        </p>
      ) : null}
      {error ? (
        <p className="field-error mb-3" role="alert" data-testid="devices-error">
          {error}
        </p>
      ) : null}
      <ConnectCard radio={radio} state={state} nameOf={nameOf} connectBlocked={gates.connectBlocked} pending={pending} run={run} />

      <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
        <span className="pl-hp-slots">
          {snap.devices.length} of {snap.maxDevices} saved on the dongle
        </span>
        <Button disabled={full || gates.searchBlocked || controllerDown} onClick={openPairing}>
          {C.pair}
        </Button>
      </div>
      {full ? (
        <p className="field-note mb-3" data-testid="pair-full">
          {C.full}
        </p>
      ) : null}

      {snap.devices.length === 0 ? (
        <div className="field-card py-10 text-center" data-testid="devices-empty">
          <h2 className="field-section mb-2">{C.noneTitle}</h2>
          <p className="field-body">{C.noneBody}</p>
        </div>
      ) : (
        <>
          <ul className="flex flex-col gap-2.5">
            {sorted.map((d) => (
              <HeadphoneRow
                key={d.addr}
                device={d}
                effects={snap.effects}
                radio={radio}
                library={library}
                text={text}
                hiresOffered={hiresOffered}
                attempting={state.snapshot.attempt?.addr === d.addr}
                gates={gates}
                chipDown={controllerDown}
                pending={pending}
                run={run}
                save={save}
                expanded={open === d.addr}
                onToggle={() => setOpen(open === d.addr ? null : d.addr)}
                onForget={() => setForgetting(d.addr)}
              />
            ))}
          </ul>
          <p className="field-hint mt-4">
            {C.reconnects}
            {headless ? " Its button can also switch between saved pairs: see Dongle." : ""}
          </p>
        </>
      )}

      {forget ? (
        <ForgetDialog
          name={forget.name || forget.addr}
          onCancel={() => setForgetting(null)}
          onConfirm={() => {
            setForgetting(null);
            void run(() => radio.forget(forget.addr));
          }}
        />
      ) : null}
    </div>
  );
}
