import * as React from "react";
import { useApp } from "../../app/appContext";
import { useRadioActivity } from "../../app/radioActivity";
import { ControllerDownBanner } from "../../app/ControllerDownBanner";
import { Alert } from "../../components/ui/Alert";
import { PageHead } from "../../components/ui/PageHead";
import type { RadioState } from "../../session/radio";
import type { LibraryState } from "../../session/library";
import { createStore, useStore } from "../../session/store";
import { failureText, radioGates } from "../headphones/devicesCopy";
import { ConnectionCard } from "./ConnectionCard";
import { DongleCard } from "./DongleCard";
import { HomeHero } from "./HomeHero";
import { QualityCard } from "./QualityCard";
import { SoundCard } from "./SoundCard";
import { SwitchCard } from "./SwitchCard";
import { VoiceCard } from "./VoiceCard";
import "./home.css";

/** Home: "is it working, and how well?", and the few things a person changes while listening. */
export function HomePage() {
  const { session, text, library, radio, board, headless, led, navigate, openPairing, controllerDown, openWizard } = useApp();
  const none = React.useMemo(() => ({ radio: createStore<RadioState | null>(null), library: createStore<LibraryState | null>(null) }), []);
  const radioState = useStore<RadioState | null>(radio?.store ?? none.radio);
  const lib = useStore<LibraryState | null>(library?.store ?? none.library)?.snapshot ?? null;

  const canManage = !!radio?.opsAvailable();
  const radioSnap = canManage ? radioState?.snapshot : undefined;
  const gates = radioSnap ? radioGates(radioSnap) : undefined;
  const linked = !controllerDown && text.linkConnected;
  const devices = lib?.devices ?? [];
  // Telemetry says whether there is a link; the library says whose.
  const current = linked ? devices.find((d) => d.connected) : undefined;
  const activity = useRadioActivity(radio, library, text);
  const running = activity?.kind === "attempt" ? activity.attempt : undefined;
  const onCancel = radio && running?.initiator === "host" && radio.cancelAvailable() ? () => void radio.cancelConnect(running.addr) : undefined;
  const outcome = canManage ? radioState?.outcome : undefined;
  const failure = outcome?.result === "failed" ? failureText(outcome.reason, outcome.step) : undefined;

  const onSetVoice = library?.voiceSwitchAvailable()
    ? (on: boolean) =>
        library.setVoiceMode(on).then(
          (result) => result.kind === "done",
          () => false,
        )
    : undefined;

  const settled = linked && !running;
  const ldac = linked && text.codecWord === "LDAC";

  return (
    <div className="field" data-testid="home-page">
      <PageHead title="Home" hidden />
      {controllerDown ? <ControllerDownBanner onRepair={() => openWizard("banner")} /> : null}
      {/* Only while the hero has nothing to say: it names a search or a connect itself. */}
      {gates?.dongleOwns && !activity && !controllerDown ? (
        <div className="mb-5" data-testid="home-dongle-busy">
          <Alert tone="warn" title="The dongle is in use from its own buttons">
            Connecting and searching from this page wait until that is done.
          </Alert>
        </div>
      ) : null}
      {failure && radio && !running ? (
        <div className="mb-5">
          <Alert
            tone="error"
            title={failure[0]}
            actions={
              <button type="button" className="pl-home-link" onClick={() => radio.dismissOutcome()}>
                Dismiss
              </button>
            }
          >
            {failure[1]}
          </Alert>
        </div>
      ) : null}

      <HomeHero
        text={text}
        snapshotRef={session.snapshotRef}
        ballistics={session.ballistics}
        clock={session.clock}
        // The level meter needs the fast poll; over Bluetooth the page polls about once a second and shows none.
        showMeter={session.transport.kind !== "ble"}
        controllerDown={controllerDown}
        activity={activity}
        onCancel={onCancel}
        headless={headless}
        // Only the CYW43 boards suspend the stream to search; the custom board's ESP32 does not.
        searchPausesSound={board !== "custom"}
        saved={lib ? devices.length : null}
        canManage={canManage}
        onEditSound={() => navigate("sound")}
      />

      <div className="pl-home-grid">
        {settled && ldac && current && radio && library && canManage ? <QualityCard device={current} text={text} radio={radio} library={library} /> : null}
        {settled && current && library?.opsAvailable() ? <SoundCard device={current} effects={lib?.effects ?? []} library={library} onEdit={() => navigate("sound")} /> : null}
        {settled && text.voice ? <VoiceCard voice={text.voice} onSetVoice={onSetVoice} /> : null}
        {!controllerDown && radio && gates && lib ? (
          <SwitchCard others={devices.filter((d) => d !== current)} saved={devices.length} linked={linked} radio={radio} gates={gates} onManage={() => navigate("headphones")} onPair={openPairing} />
        ) : null}
        {!controllerDown ? <ConnectionCard faults={text.faults} nowMs={text.uptimeMs} linked={linked} context={{ ldac, adaptive: text.kbpsAdaptive }} /> : null}
        {headless ? <DongleCard led={led} buttons={library?.buttonAvailable() ? lib?.buttonMap : undefined} onChange={() => navigate("dongle")} /> : null}
      </div>
    </div>
  );
}
