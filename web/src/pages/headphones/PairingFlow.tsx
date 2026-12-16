import * as React from "react";
import { useApp } from "../../app/appContext";
import { Icon } from "../../components/Icon";
import { Alert } from "../../components/ui/Alert";
import { Button } from "../../components/ui/button";
import { Stepper, type StepStatus } from "../../components/ui/Stepper";
import { connectFailureReasonInfo } from "../../proto/radio";
import type { RadioScanEntry } from "../../proto/radio";
import type { LibraryController } from "../../session/library";
import type { RadioController } from "../../session/radio";
import { useStore } from "../../session/store";
import { SearchWarnDialog } from "./SearchWarnDialog";
import { attemptStatus, audioPlaying, DEVICES_COPY as C, failureText, radioGates, STEP_NAMES } from "./devicesCopy";
import { useRadioRun } from "./useRadioRun";
import "./headphones.css";

/** The hardware button's actions as a sentence reads them, indexed by `core::app::hw_button::ButtonAction`. */
const BUTTON_DOES = ["do nothing", "play or pause", "skip to the next track", "turn voice mode on or off", "pair new headphones", "connect or disconnect", "switch headphones", "change LDAC quality"];
const PAIR_ACTION = 4;

/**
 * The focused pairing flow (design sec 2: prepare, search, four steps, done). Reached through `openPairing()`, or with
 * `firstRun` (no navigation around it) when `useFirstRun` starts it.
 */
export function PairingFlow({ firstRun = false }: { firstRun?: boolean }) {
  const { radio, library, closeFlow } = useApp();
  const unsupported = radio !== null && !radio.opsAvailable();

  // Setup cannot run on firmware without device management, so it must not trap the page.
  React.useEffect(() => {
    if (firstRun && unsupported) closeFlow();
  }, [firstRun, unsupported, closeFlow]);

  return (
    <div className="field pl-flow" data-testid="pairing-flow" data-first-run={firstRun}>
      {radio && library && !unsupported ? <Flow radio={radio} library={library} firstRun={firstRun} /> : null}
      {unsupported ? (
        <>
          <h1 className="field-title mb-4">{C.gateTitle}</h1>
          <p className="field-body mb-4">{C.gateBody}</p>
          <Button variant="outline" onClick={closeFlow}>
            Back
          </Button>
        </>
      ) : null}
    </div>
  );
}

function Heading({ children }: { children: React.ReactNode }) {
  const ref = React.useRef<HTMLHeadingElement>(null);
  React.useEffect(() => ref.current?.focus(), []);
  return (
    <h1 className="field-title" tabIndex={-1} ref={ref}>
      {children}
    </h1>
  );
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

function Flow({ radio, library, firstRun }: { radio: RadioController; library: LibraryController; firstRun: boolean }) {
  const { text, headless, board, closeFlow, navigate } = useApp();
  const state = useStore(radio.store);
  const lib = useStore(library.store);
  const { pending, error, run } = useRadioRun(library);
  const [picked, setPicked] = React.useState<{ addr: string; name: string } | null>(null);
  const [searched, setSearched] = React.useState(false);
  const [asking, setAsking] = React.useState(false);
  const { snapshot, ownScanSeq, scanPending } = state;

  // Leaving the flow ends a search this page started, so it does not compete with audio unseen.
  React.useEffect(
    () => () => {
      const now = radio.store.getSnapshot();
      if (now.scanPending || (now.snapshot.discovering && now.snapshot.scanOwner === "host")) void radio.stopScan();
    },
    [radio],
  );

  const devices = lib.snapshot?.devices ?? [];
  const connected = devices.find((d) => d.connected);
  // In setup, a pair connected by the dongle's own button finishes it too.
  const target = picked ?? (firstRun && connected ? { addr: connected.addr, name: connected.name } : null);
  const gates = radioGates(snapshot);
  const full = snapshot.pairedFull;
  // The dongle claims the scan (`scanOwner`) before the inquiry reports `discovering`, so either means searching.
  const searching = scanPending || snapshot.discovering || snapshot.scanOwner === "host";
  const results = [...snapshot.scan].sort((a, b) => b.bars - a.bars);
  // The custom board keeps streaming while it searches.
  const searchPauses = board !== "custom";
  const playing = searchPauses && audioPlaying(text);

  const attempt = target && snapshot.attempt?.addr === target.addr ? snapshot.attempt : undefined;
  const outcome = target && state.outcome?.addr === target.addr ? state.outcome : undefined;

  type View = "prep" | "none" | "scan" | "pick" | "connect" | "fail" | "done";
  let view: View;
  if (target && outcome?.result !== "cancelled") {
    if (attempt) view = "connect";
    else if (outcome) view = outcome.result === "failed" ? "fail" : "done";
    else view = devices.some((d) => d.addr === target.addr && d.connected) ? "done" : "connect";
  } else if (!searched) view = "prep";
  else if (searching) view = "scan";
  else if (results.length > 0) view = "pick";
  else view = ownScanSeq !== null && ownScanSeq === snapshot.scanSeq ? "none" : "prep";

  const search = () => {
    setPicked(null);
    setSearched(true);
    radio.dismissOutcome();
    void run(() => radio.startScan(), { searching: true });
  };
  const askOrSearch = () => (playing ? setAsking(true) : search());
  const stop = () => {
    if (results.length === 0) setSearched(false);
    void run(() => radio.stopScan(), { searching: true });
  };
  const connect = async (addr: string, name: string) => {
    setPicked({ addr, name });
    const result = await run(() => radio.connect(addr));
    if (result.kind !== "done") setPicked(null);
  };
  const leave = (then: () => void) => {
    radio.dismissOutcome();
    then();
  };
  // Leaving ends a connection this page started: the dongle must not keep dialling unseen. If the cancel is refused
  // the reason shows, and the next try leaves anyway so the page can never trap.
  const cancelFailed = React.useRef(false);
  const exit = async () => {
    if (attempt && attempt.initiator === "host" && radio.cancelAvailable() && !cancelFailed.current) {
      const result = await run(() => radio.cancelConnect(attempt.addr));
      if (result.kind !== "done") {
        cancelFailed.current = true;
        return;
      }
    }
    leave(closeFlow);
  };
  // Escape and the phone's back gesture leave too. The page is state, not a route, so it takes one history entry.
  const exitRef = React.useRef(exit);
  exitRef.current = exit;
  const askingRef = React.useRef(asking);
  askingRef.current = asking;
  React.useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !askingRef.current) void exitRef.current();
    };
    const onPop = () => {
      pushed.current = false;
      void exitRef.current();
    };
    const pushed = { current: false };
    if (window.history.state?.plFlow !== true) {
      window.history.pushState({ ...window.history.state, plFlow: true }, "");
      pushed.current = true;
    } else pushed.current = true;
    window.addEventListener("keydown", onKey);
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("popstate", onPop);
      // StrictMode remounts at once; only step back if the page is really gone.
      if (pushed.current) window.setTimeout(() => {
        if (!document.querySelector('[data-testid="pairing-flow"]') && window.history.state?.plFlow === true) window.history.back();
      }, 0);
    };
  }, []);

  const name = target ? target.name || devices.find((d) => d.addr === target.addr)?.name || target.addr : "";

  const searchButton = (label: string, primary = true) => (
    <Button size={primary ? "lg" : "default"} variant={primary ? "default" : "outline"} disabled={pending || searching || gates.searchBlocked} onClick={askOrSearch}>
      {label}
    </Button>
  );

  const found = (
    <ul className="pl-found" data-testid="scan-results">
      {results.map((entry: RadioScanEntry) => {
        const saved = devices.find((d) => d.addr === entry.addr);
        const label = entry.name || entry.addr;
        return (
          <li key={entry.addr}>
            <button type="button" disabled={pending || gates.connectBlocked || saved?.connected} aria-label={saved?.connected ? `${label}, connected` : `${saved ? "Connect" : "Pair"} ${label}`} onClick={() => void connect(entry.addr, entry.name)}>
              <span className="pl-hp-ico">
                <Icon name="headphones" />
              </span>
              <span className="min-w-0 flex-1">
                <b className="field-sc-name block truncate">{label}</b>
                <span className="field-hint">{saved?.connected ? "Connected" : saved ? "Already saved · reconnects" : "New"}</span>
              </span>
              <SignalBars bars={entry.bars} />
            </button>
          </li>
        );
      })}
    </ul>
  );

  return (
    <>
      {firstRun ? (
        <ol className="pl-crumbs" aria-label="Setup progress">
          <li data-state="done">Connect</li>
          <li data-state={view === "done" ? "done" : "now"} aria-current={view === "done" ? undefined : "step"}>
            Pair headphones
          </li>
          <li data-state={view === "done" ? "now" : "todo"} aria-current={view === "done" ? "step" : undefined}>
            Ready
          </li>
        </ol>
      ) : null}
      {firstRun && view !== "done" && view !== "prep" ? (
        <Button variant="ghost" size="sm" className="-ms-3 mb-3" onClick={() => void exit()}>
          Skip for now
        </Button>
      ) : null}
      {!firstRun && view !== "done" ? (
        <Button variant="ghost" size="sm" className="-ms-3 mb-3" onClick={() => void exit()}>
          Back
        </Button>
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
      {state.phase === "error" ? (
        <p className="field-error mb-3" role="alert">
          {C.readError}
        </p>
      ) : null}

      {view === "prep" || view === "none" ? (
        <div key="prep" data-testid="pair-prep">
          <Heading>{firstRun ? C.firstTitle : C.pair}</Heading>
          {view === "none" ? (
            <div className="mt-4" data-testid="pair-nothing">
              <Alert tone="warn" title="No headphones found">
                They have to be in pairing mode during the search, not just switched on. If they keep joining your phone, turn Bluetooth off on the phone for a minute.
              </Alert>
            </div>
          ) : null}
          {full ? (
            <p className="field-note mt-4" data-testid="pair-full">
              {C.full}
            </p>
          ) : null}
          <ol className="pl-prep">
            <li>
              <b>Put the headphones in pairing mode</b>
              <span>Usually: hold the power or Bluetooth button for several seconds, until a light flashes or a voice says "pairing".</span>
            </li>
            <li>
              <b>Keep them close to the dongle</b>
              <span>Within a metre or so for the first time.</span>
            </li>
            <li>
              <b>Search</b>
              <span>Searches for up to 30 seconds.{connected && searchPauses ? " Sound to your current headphones pauses while it searches." : ""}</span>
            </li>
          </ol>
          <div className="mt-5 flex flex-wrap items-center gap-3">
            {searchButton(view === "none" ? C.searchAgain : C.search)}
            {firstRun ? (
              <Button variant="ghost" onClick={() => void exit()}>
                Skip for now
              </Button>
            ) : null}
          </div>
          {searching ? (
            <p className="field-hint mt-3" role="status" data-testid="pair-searching">
              {C.dongleSearching}
            </p>
          ) : null}
          {headless && lib.snapshot?.buttonMap?.hold === PAIR_ACTION ? (
            <p className="field-hint mt-4">Later you can also pair without this page: put headphones in pairing mode and hold the dongle's button for one second.</p>
          ) : null}
        </div>
      ) : null}

      {view === "scan" || view === "pick" ? (
        <div key="found">
          <Heading>{view === "scan" ? "Searching..." : "Which ones are yours?"}</Heading>
          <p className="field-body mt-2 mb-4" role="status" data-testid="pair-searching">
            {view === "scan" ? `Found so far: ${results.length}. You can pick as soon as yours shows up. This page may pause for up to 30 seconds.` : `${results.length} found, strongest signal first.`}
          </p>
          {view === "scan" ? <div className="pl-searchbar" aria-hidden="true" /> : null}
          {results.length > 0 ? found : <p className="field-card field-body py-7 text-center">Listening for headphones in pairing mode...</p>}
          {snapshot.scanTotalAudio > results.length ? (
            <p className="field-hint mt-2">
              Showing {results.length} of {snapshot.scanTotalAudio}.
            </p>
          ) : null}
          <div className="mt-4">
            {view === "scan" ? (
              <Button variant="outline" disabled={pending} onClick={stop}>
                {C.stop}
              </Button>
            ) : (
              searchButton(C.searchAgain, false)
            )}
          </div>
          <p className="field-hint mt-3">Not listed? It is probably not in pairing mode. Only audio devices are shown.</p>
        </div>
      ) : null}

      {view === "connect" || view === "fail" ? (
        <ConnectSteps
          key="steps"
          name={name}
          failed={view === "fail"}
          step={view === "fail" ? outcome?.step : attempt?.step}
          status={attempt ? attemptStatus(attempt) : "Connecting..."}
        >
          {view === "fail" && outcome ? (
            <>
              <div className="mt-4" data-testid="connect-outcome">
                <Alert tone="error" title={failureText(outcome.reason, outcome.step)[0]}>
                  {failureText(outcome.reason, outcome.step)[1]}
                </Alert>
              </div>
              <div className="mt-4 flex flex-wrap gap-2">
                {outcome.reason !== undefined && connectFailureReasonInfo(outcome.reason).retryable ? (
                  <Button disabled={pending || gates.connectBlocked} onClick={() => void connect(outcome.addr, name)}>
                    Try again
                  </Button>
                ) : null}
                {searchButton(C.searchAgain, false)}
              </div>
            </>
          ) : (
            <div className="mt-4">
              {attempt ? (
                attempt.initiator === "host" && radio.cancelAvailable() ? (
                  <Button variant="outline" disabled={pending} onClick={() => void run(() => radio.cancelConnect(attempt.addr))}>
                    Cancel
                  </Button>
                ) : null
              ) : (
                <Button variant="outline" disabled={pending} onClick={() => setPicked(null)}>
                  Back to the list
                </Button>
              )}
            </div>
          )}
        </ConnectSteps>
      ) : null}

      {view === "done" ? (
        <Done
          key="done"
          name={name}
          codec={text.linkConnected ? (text.codecWord ?? "") : ""}
          degraded={outcome?.result === "okDegraded"}
          headless={headless}
          buttonMap={lib.snapshot?.buttonMap}
          firstRun={firstRun}
          onFinish={() => leave(closeFlow)}
          onTune={() => leave(() => navigate("sound"))}
        />
      ) : null}

      {asking ? (
        <SearchWarnDialog
          name={connected?.name ?? ""}
          onCancel={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            search();
          }}
        />
      ) : null}
    </>
  );
}

function ConnectSteps({ name, failed, step, status, children }: { name: string; failed: boolean; step: string | undefined; status: string; children: React.ReactNode }) {
  // "disconnecting" precedes the four steps, so none of them is under way yet; a failure with no step seen is the link's.
  const found = STEP_NAMES.findIndex((s) => s.step === step);
  const at = failed ? Math.max(found, 0) : found;
  const statusOf = (i: number): StepStatus => (i < at ? "done" : i === at ? (failed ? "failed" : "current") : "pending");
  return (
    <div data-testid={failed ? "connect-failed" : "connect-progress"}>
      <Heading key={String(failed)}>
        {failed ? "Couldn't connect to " : "Connecting to "}
        {name}
      </Heading>
      <div className="mt-5">
        <Stepper label="Connection progress" steps={STEP_NAMES.map((s, i) => ({ id: s.step, label: s.name, note: s.note, status: statusOf(i) }))} />
      </div>
      {failed ? null : (
        <p className="field-hint mt-3" role="status">
          {status}
        </p>
      )}
      {children}
    </div>
  );
}

interface DoneProps {
  name: string;
  codec: string;
  degraded: boolean;
  headless: boolean;
  buttonMap: { single: number; double: number; hold: number } | undefined;
  firstRun: boolean;
  onFinish: () => void;
  onTune: () => void;
}

function Done({ name, codec, degraded, headless, buttonMap, firstRun, onFinish, onTune }: DoneProps) {
  // Action 0 is "nothing": not worth a sentence.
  const press = buttonMap?.single ? BUTTON_DOES[buttonMap.single] : undefined;
  return (
    <div data-testid="pair-done">
      <div className="flex items-start gap-3">
        <span className="pl-badge pl-badge--ok mt-1.5" aria-hidden="true">
          ✓
        </span>
        <Heading>{name} is connected</Heading>
      </div>
      <p className="field-body mt-3 mb-4">
        {codec ? (
          <>
            Connected over <b>{codec}</b>.{" "}
          </>
        ) : null}
        The pairing is saved on the dongle, so it survives unplugging.
      </p>
      {degraded ? <p className="field-note mb-4">Using a fallback codec.</p> : null}
      <section className="field-card">
        <h2 className="field-card-title mb-2">Send this computer's sound to it</h2>
        <p className="field-text">
          In your sound settings, choose <b>Pico Link</b> as the output. Volume and mute stay on the computer.
        </p>
      </section>
      {firstRun ? (
        <section className="field-card mt-3">
          <h2 className="field-card-title mb-2">You can close this page now</h2>
          <p className="field-text">
            {headless
              ? `The dongle reconnects by itself.${press ? ` Its button: press to ${press}${buttonMap?.hold === PAIR_ACTION ? ", hold one second to pair another pair" : ""}.` : ""} Its light is solid while playing.`
              : "The dongle reconnects by itself, and its screen shows the codec and bitrate. You can also pair and switch with its buttons."}
          </p>
        </section>
      ) : null}
      <div className="mt-5 flex flex-wrap items-center gap-3">
        <Button size="lg" onClick={onFinish}>
          {firstRun ? "Open Pico Link" : "Done"}
        </Button>
        <Button variant="ghost" onClick={onTune}>
          Tune the sound
        </Button>
      </div>
    </div>
  );
}
