import * as React from "react";
import { Button } from "../../components/ui/button";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { LibraryController } from "../../session/library";
import type { RadioController, RadioOpOutcome } from "../../session/radio";
import { useStore } from "../../session/store";
import { ConnectCard } from "./ConnectCard";
import { PairCard } from "./PairCard";
import { PairedList } from "./PairedList";
import { DEVICES_COPY as C, opErrorText, radioGates } from "./devicesCopy";

interface DevicesTabProps {
  radio: RadioController;
  library: LibraryController;
  /** Live telemetry: the connected headphones' codec and bitrate. */
  text: HomeSnapshot;
  onUpdate: () => void;
}

/** Levels arrive only while audio is sent; one this fresh means something is playing. */
const LEVEL_FRESH_MS = 2000;

function audioPlaying(text: HomeSnapshot): boolean {
  if (text.voice?.state === "on") return true;
  return text.linkConnected && text.levelPresent && text.uptimeMs - text.receivedMs < LEVEL_FRESH_MS;
}

/** Runs one radio action, then re-reads what it can change; its refusal, if any, is shown on the page. */
export type RunOp = (op: () => Promise<RadioOpOutcome>, options?: { searching: boolean }) => void;

/**
 * Headphone management: connect progress, the saved headphones and pairing a
 * new pair. On a Pico Link without a screen this is the only place any of it
 * happens. Design of record: section 13 of
 * `.planning/design/2026-09-27-iface6-eq-management-protocol.md`.
 */
export function DevicesTab({ radio, library, text, onUpdate }: DevicesTabProps) {
  const state = useStore(radio.store);
  const lib = useStore(library.store);
  const [pending, setPending] = React.useState(false);
  const [error, setError] = React.useState<string | null>(null);

  // Leaving the tab ends a search this page started, so it does not compete with audio unseen.
  React.useEffect(
    () => () => {
      const { snapshot, scanPending } = radio.store.getSnapshot();
      if (scanPending || (snapshot.discovering && snapshot.scanOwner === "host")) void radio.stopScan();
    },
    [radio],
  );

  const run: RunOp = (op, options) => {
    setPending(true);
    setError(null);
    void (async () => {
      try {
        const outcome = await op();
        setError(opErrorText(outcome));
        // A search changes nothing saved, and the dongle stalls reads while it runs.
        if (!options?.searching) await library.refreshLibrary();
      } finally {
        setPending(false);
      }
    })();
  };

  if (!radio.opsAvailable()) {
    return (
      <div className="field mx-auto mt-16 max-w-[520px] text-center" data-testid="devices-firmware-gate">
        <h2 className="field-section mb-2">{C.gateTitle}</h2>
        <p className="field-body mb-4">{C.gateBody}</p>
        <Button variant="outline" onClick={onUpdate}>
          {C.gateButton}
        </Button>
      </div>
    );
  }

  const snap = lib.snapshot;
  if (!snap || (state.phase !== "ready" && state.phase !== "error")) {
    return (
      <div className="field field-body mt-16 text-center" data-testid="devices-loading">
        {C.loading}
      </div>
    );
  }

  const gates = radioGates(state.snapshot);
  const nameOf = (addr: string) => snap.devices.find((d) => d.addr === addr)?.name || state.snapshot.scan.find((e) => e.addr === addr)?.name || addr;
  const first = snap.devices.length === 0;

  const paired = <PairedList key="paired" radio={radio} library={library} devices={snap.devices} gates={gates} radioState={state.snapshot} text={text} pending={pending} run={run} />;
  const pair = <PairCard key="pair" radio={radio} state={state} devices={snap.devices} gates={gates} pending={pending} run={run} first={first} playing={audioPlaying(text)} />;

  return (
    <div className="field" data-testid="devices-tab">
      <h1 className="field-title mb-4">{C.title}</h1>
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
      <div className="grid grid-cols-1 items-start gap-4 lg:grid-cols-2">{first ? [pair, paired] : [paired, pair]}</div>
    </div>
  );
}
