import * as React from "react";
import { Button } from "../../components/ui/button";
import type { LibraryDevice } from "../../proto/library";
import type { RadioController, RadioState } from "../../session/radio";
import type { RunOp } from "./DevicesTab";
import { SearchWarnDialog } from "./SearchWarnDialog";
import { DEVICES_COPY as C } from "./devicesCopy";
import type { radioGates } from "./devicesCopy";

interface PairCardProps {
  radio: RadioController;
  state: RadioState;
  devices: LibraryDevice[];
  gates: ReturnType<typeof radioGates>;
  pending: boolean;
  run: RunOp;
  /** Nothing is saved yet: this is first-time setup. */
  first: boolean;
  /** Audio is being sent to the headphones: ask before a search stops it. */
  playing: boolean;
}

function SignalBars({ bars }: { bars: number }) {
  return (
    <span className="field-dev-bars" role="img" aria-label={`Signal ${bars} of 4`}>
      {[1, 2, 3, 4].map((n) => (
        <span key={n} data-on={n <= bars ? "" : undefined} style={{ height: 3 + n * 3 }} />
      ))}
    </span>
  );
}

/** Search for headphones and pair one. The search is never restarted by itself. */
export function PairCard({ radio, state, devices, gates, pending, run, first, playing }: PairCardProps) {
  const { snapshot, ownScanSeq, scanPending } = state;
  const [asking, setAsking] = React.useState(false);
  // The dongle claims the scan (`scanOwner`) before the inquiry reports `discovering`, so either means searching.
  const searching = scanPending || snapshot.discovering || snapshot.scanOwner === "host";
  const hostSearch = scanPending || snapshot.scanOwner === "host";
  const search = () => run(() => radio.startScan(), { searching: true });
  const searched = ownScanSeq !== null && ownScanSeq === snapshot.scanSeq;
  // The dongle's list stays on it after a search ends, so results remain pickable.
  const results = snapshot.scan;

  return (
    <section className="field-card" data-testid="pair-card" aria-labelledby="pair-card-title">
      <h2 id="pair-card-title" className="field-card-title mb-2">
        {first ? C.firstTitle : C.pairTitle}
      </h2>
      {snapshot.pairedFull ? (
        <p className="field-note" data-testid="pair-full">
          {C.full}
        </p>
      ) : (
        <>
          <p className="field-text mb-3">{C.pairHelp}</p>
          <div className="flex flex-wrap items-center gap-3">
            {hostSearch ? (
              <Button variant="outline" disabled={pending} onClick={() => run(() => radio.stopScan(), { searching: true })}>
                {C.stop}
              </Button>
            ) : (
              <Button disabled={pending || searching || gates.searchBlocked} onClick={() => (playing ? setAsking(true) : search())}>
                {searched || results.length > 0 ? C.searchAgain : C.search}
              </Button>
            )}
            {searching ? (
              <span className="field-hint" role="status" data-testid="pair-searching">
                {hostSearch ? C.searching : C.dongleSearching}
              </span>
            ) : null}
          </div>
        </>
      )}
      {asking ? (
        <SearchWarnDialog
          onCancel={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            search();
          }}
        />
      ) : null}
      {!snapshot.pairedFull && results.length > 0 ? (
        <ul className="mt-3 flex flex-col" data-testid="scan-results">
          {results.map((entry) => {
            const connected = devices.some((d) => d.addr === entry.addr && d.connected);
            const saved = devices.some((d) => d.addr === entry.addr);
            const name = entry.name || entry.addr;
            return (
              <li key={entry.addr} className="field-dev-row flex items-center gap-3">
                <SignalBars bars={entry.bars} />
                <span className="min-w-0 flex-1">
                  <span className="field-sc-name block truncate">{name}</span>
                  {saved ? <span className="field-hint">{connected ? "Connected" : "Saved"}</span> : null}
                </span>
                {connected ? null : (
                  <Button size="sm" disabled={pending || gates.connectBlocked} aria-label={`${saved ? "Connect" : "Pair"} ${name}`} onClick={() => run(() => radio.connect(entry.addr))}>
                    {saved ? "Connect" : "Pair"}
                  </Button>
                )}
              </li>
            );
          })}
        </ul>
      ) : null}
      {snapshot.scanTotalAudio > results.length ? (
        <p className="field-hint mt-2">
          Showing {results.length} of {snapshot.scanTotalAudio}.
        </p>
      ) : null}
      {!snapshot.pairedFull && searched && !searching && results.length === 0 ? (
        <p className="field-text mt-3" role="status" data-testid="pair-nothing">
          {C.nothingFound}
        </p>
      ) : null}
    </section>
  );
}
