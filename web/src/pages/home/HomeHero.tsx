import type * as React from "react";
import type { ClockOffsetEstimator } from "../../session/clock";
import type { OutLevelBallistics } from "../../meter/ballistics";
import { micLive, soundFlowing, type HomeSnapshot, type VolumeSource } from "../../proto/telemetry";
import type { ConnectStep } from "../../proto/radio";
import type { RadioActivity } from "../../app/radioActivity";
import { BatteryGlyph } from "./BatteryGlyph";
import { OutMeter } from "./OutMeter";
import { computeBanner, volumeToPercent } from "./volume";
import { voiceQualityLine } from "./voiceText";

const IDLE_HINT = (
  <>
    If you expected sound, choose <b>Pico Link</b> as this computer's sound output.
  </>
);
export const VOICE_HINT = "The microphone is live. Music plays in mono at lower quality until you turn voice off.";
const RECONNECTS = "Pico Link reconnects by itself when they are on and nearby.";
/** For firmware this page cannot manage headphones on. */
export const NO_LINK_HINT = "Press A on the Pico Link to pick a saved pair, or to put a new one in pairing mode.";

const VOLUME_PLACE: Record<VolumeSource, string> = { host: "on this computer", sink: "on the headphones", device: "on the dongle" };

const STEPS: { step: ConnectStep; name: string }[] = [
  { step: "connecting", name: "Link" },
  { step: "pairing", name: "Pair" },
  { step: "settingUpAudio", name: "Audio" },
  { step: "negotiatingCodec", name: "Codec" },
];


const ATTEMPT_EYEBROW = { connecting: "Connecting", pairing: "Pairing with", switching: "Switching to" } as const;

function searchHint(by: "device" | "host", headless: boolean): string {
  const lead = "Put the new headphones in pairing mode";
  if (by === "host") return `${lead}.`;
  if (headless) return `${lead}, close to the Pico Link. It pairs with the closest pair by itself. Press the button to stop.`;
  return `${lead}, then pick them on the Pico Link's screen.`;
}

interface HomeHeroProps {
  /** Slow-changing fields, re-read on an interval by the caller -- never at 30Hz. */
  text: HomeSnapshot;
  snapshotRef: React.RefObject<HomeSnapshot | null>;
  ballistics: OutLevelBallistics;
  clock: ClockOffsetEstimator;
  /** False over Bluetooth: the poll is too slow to animate a meter, so none is drawn. Default true. */
  showMeter?: boolean;
  controllerDown: boolean;
  /** Searching, pairing or connecting, as `GET_RADIO` reports it. */
  activity?: RadioActivity;
  /** Cancels the attempt in `activity`, when this page may. */
  onCancel?: () => void;
  /** A board without a screen: pairing from it is one button press. */
  headless?: boolean;
  /** This board's radio cannot search while it plays. */
  searchPausesSound?: boolean;
  /** Saved pairs; null while unknown. */
  saved: number | null;
  /** This page can connect and pair (firmware with the radio ops). */
  canManage: boolean;
  onEditSound: () => void;
}

/** Who is connected, in which codec, how fast, and whether sound is flowing. */
export function HomeHero({ text, snapshotRef, ballistics, clock, showMeter = true, controllerDown, activity, onCancel, headless, searchPausesSound, saved, canManage, onEditSound }: HomeHeroProps) {
  if (controllerDown) {
    return (
      <Words eyebrow="Bluetooth is off" words="Chip not responding">
        The board cannot bring Bluetooth up, so no headphones can connect until it is repaired.
      </Words>
    );
  }
  if (activity?.kind === "searching") {
    return (
      <Words eyebrow="Pairing" words="Searching for headphones">
        {searchHint(activity.by, !!headless)}
        {searchPausesSound && text.linkConnected ? " Sound is paused while it searches, for up to 30 seconds." : null}
      </Words>
    );
  }
  if (activity?.kind === "choosing") {
    return (
      <Words eyebrow="Pairing" words="Pairing on the Pico Link">
        Finish on the Pico Link's screen.
      </Words>
    );
  }
  if (activity?.kind === "attempt") {
    const { mode, name, attempt } = activity;
    const at = STEPS.findIndex((s) => s.step === attempt.step);
    return (
      <section className="pl-home-hero" aria-live="polite" data-testid="home-hero-section">
        <p className="field-eyebrow" data-testid="home-eyebrow-label">
          {ATTEMPT_EYEBROW[mode]}
        </p>
        <h2 className="pl-home-words" data-testid="home-hero">
          {name}
        </h2>
        <div className="mt-3.5 flex flex-wrap items-center gap-x-4 gap-y-2">
          <ol className="pl-home-steps field-mono" aria-label="Connection steps">
            {STEPS.map((s, i) => (
              <li key={s.step} className={i < at ? "pl-home-step--done" : i === at ? "field-c-accent" : ""} aria-current={i === at ? "step" : undefined}>
                {s.name}
              </li>
            ))}
          </ol>
          {onCancel ? (
            <button type="button" className="pl-home-link" onClick={onCancel}>
              Cancel
            </button>
          ) : null}
        </div>
        {mode === "pairing" ? (
          <p className="pl-home-foot max-w-[52ch]" data-testid="home-hint">
            Keep the headphones in pairing mode until they are connected.
          </p>
        ) : null}
      </section>
    );
  }
  if (!text.linkConnected) {
    if (saved === 0) {
      return (
        <Words eyebrow="Not connected" words="Pair headphones">
          No headphones are saved on this dongle yet.
        </Words>
      );
    }
    return (
      <Words eyebrow="Not connected" words="Headphones not connected">
        {canManage ? `${RECONNECTS}${saved ? " Or pick a saved pair below." : ""}` : NO_LINK_HINT}
      </Words>
    );
  }

  const silenced = computeBanner(text);
  const voice = text.voice?.state === "on" || text.voice?.state === "starting" ? text.voice : null;
  // Not `kbpsIsLive`: only LDAC reports a live rate, the other codecs carry their nominal one.
  const idle = !voice && !soundFlowing(text);
  // The device's order: a silencing condition takes the eyebrow over the codec.
  const codec = voice ? (voice.state === "on" ? voice.codec : "") : text.codecWord || "–";
  const eyebrow = silenced?.text ?? codec;
  const qualifier = silenced ? "" : voice ? "Voice" : text.kbpsAdaptive ? "Adaptive" : "";
  const battery = text.extras?.batteryPercent ?? null;

  let foot: React.ReactNode;
  if (silenced) foot = silenced.help;
  else if (voice) foot = VOICE_HINT;
  else if (idle) foot = IDLE_HINT;
  else
    foot = (
      <>
        {text.volumePresent ? `Volume ${volumeToPercent(text.volumeLevel)}%, set ${VOLUME_PLACE[text.volumeSource]}` : null}
        {text.fxPresetName ? (
          <>
            {text.volumePresent ? " · " : null}
            <span data-testid="home-fx">
              Sound:{" "}
              <button type="button" className="pl-home-link pl-home-link--inline" onClick={onEditSound}>
                {text.fxPresetName}
              </button>
            </span>
          </>
        ) : null}
      </>
    );

  return (
    <section className="pl-home-hero" data-testid="home-hero-section">
      <div className="flex flex-wrap items-center gap-x-3.5 gap-y-1.5">
        <h2 className="pl-home-name" data-testid="home-device-name">
          {text.deviceName}
        </h2>
        {battery !== null ? (
          <span className="field-mono flex items-center gap-1.5 text-[13px]">
            <BatteryGlyph percent={battery} compact={false} />
            <span aria-hidden="true">{battery}%</span>
          </span>
        ) : null}
        {micLive(text.voice) ? (
          <span role="status" aria-label="Microphone live" className="field-mic rounded-full px-2 py-0.5 text-xs font-bold" data-testid="home-mic">
            MIC
          </span>
        ) : null}
      </div>
      <p className="mt-3.5 flex min-h-[1.4em] flex-wrap items-baseline gap-x-2" data-testid="home-eyebrow">
        <span className={`field-eyebrow !normal-case ${silenced ? "field-c-warn" : "field-c-accent"}`} data-testid="home-eyebrow-label">
          {eyebrow}
        </span>
        {qualifier ? (
          <span className="field-eyebrow" data-testid="home-eyebrow-qualifier">
            {eyebrow ? "· " : null}
            {qualifier}
          </span>
        ) : null}
      </p>
      {voice ? (
        <div className={`pl-home-words ${silenced ? "field-c-ink4" : ""}`} data-testid="home-hero">
          {voice.state === "on" ? voiceQualityLine(voice.codec) : "Starting mic…"}
        </div>
      ) : idle ? (
        // As tall as the number, so nothing below moves when music starts or stops.
        <div className="pl-home-idle">
          <span className="pl-home-idle-words" data-testid="home-hero">
            Nothing playing
          </span>
        </div>
      ) : (
        <div className="pl-home-num">
          <span className={`pl-home-kbps ${silenced ? "field-c-ink4" : ""}`} data-testid="home-hero">
            {text.kbps}
          </span>
          <span className="pl-home-unit" data-testid="home-unit">
            kbps
          </span>
        </div>
      )}
      {showMeter ? <OutMeter snapshotRef={snapshotRef} ballistics={ballistics} clock={clock} resting={idle} /> : null}
      <p className={`pl-home-foot ${silenced ? "field-c-warn" : ""}`} data-testid="home-hint">
        {foot}
      </p>
    </section>
  );
}

function Words({ eyebrow, words, children }: { eyebrow: string; words: string; children: React.ReactNode }) {
  return (
    <section className="pl-home-hero" data-testid="home-hero-section">
      <p className="field-eyebrow" data-testid="home-eyebrow-label">
        {eyebrow}
      </p>
      <h2 className="pl-home-words" data-testid="home-hero">
        {words}
      </h2>
      <p className="pl-home-foot max-w-[52ch]" data-testid="home-hint">
        {children}
      </p>
    </section>
  );
}
