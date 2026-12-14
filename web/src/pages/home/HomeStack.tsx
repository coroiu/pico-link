import * as React from "react";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { OutLevelBallistics } from "../../meter/ballistics";
import type { ClockOffsetEstimator } from "../../session/clock";
import { computeBanner } from "./volume";
import { OutMeter } from "./OutMeter";
import { FaultStrip } from "./FaultStrip";
import { VoiceRow } from "./VoiceRow";
import { voiceQualityLine } from "./voiceText";
import { useIsCompact } from "../../lib/useIsCompact";

interface HomeStackProps {
  snapshotRef: React.RefObject<HomeSnapshot | null>;
  ballistics: OutLevelBallistics;
  clock: ClockOffsetEstimator;
  /** Slow-changing text fields, re-read from `snapshotRef` on an interval by the caller -- never at 30Hz. */
  text: HomeSnapshot;
  onEditFx: () => void;
  /** Sends the microphone switch; resolves `false` if the dongle refused. Omitted when the firmware can't take it. */
  onSetVoice?: (on: boolean) => Promise<boolean>;
  /** Opens the Devices tab. Omitted when the firmware can't manage headphones from the page. */
  onOpenDevices?: () => void;
}

/** `NO_LINK_HELP` (core/src/render/hero.rs:111), with the board named because the page is not on it. */
export const NO_LINK_HINT = "Press A on the Pico Link to pick a saved pair, or to put a new one in pairing mode.";
/** The same hint when this page can do it, which is the only way on a Pico Link without a screen. */
export const NO_LINK_PAGE_HINT = "Connect a saved pair, or pair a new one, from this page.";

/**
 * The device Home hierarchy at browser resolution (device truth:
 * `core/src/render/hero.rs` `Hero::top`, 585-640; draw 735-815): device name,
 * an eyebrow (codec word in accent + qualifier, or the NOT CONNECTED / MUTED
 * label), the hero (the bitrate number with a small unit; "Pair headphones"
 * when there is no link; the voice quality words in voice mode), one hint
 * line (the remedy when silenced, the pairing help with no link), the FX
 * line, the OUT meter, and the fault strip below a rule. Every text slot
 * reserves its height so nothing shifts when it goes empty <-> non-empty.
 */
export function HomeStack({ snapshotRef, ballistics, clock, text, onEditFx, onSetVoice, onOpenDevices }: HomeStackProps) {
  const compact = useIsCompact();
  const silenced = computeBanner(text);
  const linked = text.linkConnected;
  const voice = linked ? text.voice : undefined;
  // In voice mode the card follows the device: the voice codec, no bitrate.
  const voiceCodec = voice?.state === "on" ? voice.codec : null;
  const dim = silenced !== null || (linked && !voiceCodec && !text.kbpsIsLive);
  // Eyebrow: hero.rs:608 (no link), 645-652 (silenced), 654-678 (word + qualifier). Qualifier VOICE or ADAPTIVE.
  const eyebrow = !linked ? "NOT CONNECTED" : (silenced?.text ?? (voiceCodec ?? (text.codecWord || "–")));
  const eyebrowTone = !linked ? "" : silenced ? "field-c-warn" : "field-c-accent";
  const qualifier = !linked || silenced ? "" : voiceCodec ? "VOICE" : text.kbpsAdaptive ? "ADAPTIVE" : "";
  const heroBig = "text-[clamp(48px,10vw,140px)] font-extrabold leading-[0.92] tracking-[-0.02em]";
  const heroWords = "text-[clamp(32px,6vw,72px)] font-extrabold leading-[1] tracking-[-0.02em]";
  const hint = !linked ? (onOpenDevices ? NO_LINK_PAGE_HINT : NO_LINK_HINT) : (silenced?.help ?? "");

  let hero: React.ReactNode;
  if (!linked) {
    hero = <div className={`mt-2 whitespace-nowrap ${heroWords}`} data-testid="home-hero">Pair headphones</div>;
  } else if (voiceCodec) {
    hero = <div className={`mt-2 whitespace-nowrap ${heroWords} ${dim ? "field-c-ink4" : ""}`} data-testid="home-hero">{voiceQualityLine(voiceCodec)}</div>;
  } else {
    hero = (
      <div className="mt-2 flex items-baseline gap-3.5 whitespace-nowrap">
        <span className={`tabular-nums ${heroBig} ${dim ? "field-c-ink4" : ""}`} data-testid="home-hero">
          {text.kbpsIsLive ? text.kbps : "–"}
        </span>
        <span className="field-home-unit text-[clamp(22px,3vw,36px)]" data-testid="home-unit">
          {text.kbpsIsLive ? "kbps" : "idle"}
        </span>
      </div>
    );
  }

  return (
    <div
      className="field mx-auto grid max-w-[920px]"
      style={{ gridTemplateColumns: "minmax(0,1fr) auto", columnGap: compact ? 20 : 40 }}
      data-testid="home-stack"
    >
      <div className="min-w-0">
        <div className="mt-1 min-h-[1.2em] overflow-hidden text-ellipsis whitespace-nowrap text-[clamp(18px,2.2vw,26px)] font-semibold" data-testid="home-device-name">
          {linked ? text.deviceName : "No headphones"}
        </div>
        <div className="mt-2.5 flex min-h-[1.4em] items-baseline gap-3.5" data-testid="home-eyebrow">
          <span className={`field-eyebrow !text-[clamp(13px,1.4vw,16px)] ${eyebrowTone}`} style={{ textTransform: "none" }} data-testid="home-eyebrow-label">{eyebrow}</span>
          <span className="field-eyebrow" data-testid="home-eyebrow-qualifier">{qualifier}</span>
        </div>
        {hero}
        <div className={`mt-2.5 min-h-[1.6em] max-w-[34em] text-[clamp(14px,1.4vw,17px)] ${silenced ? "field-c-warn" : "field-home-fx"}`} data-testid="home-hint">
          {hint}
        </div>
        {!linked && onOpenDevices ? (
          <button type="button" className="field-btn field-btn--primary mt-2 cursor-pointer" onClick={onOpenDevices} data-testid="home-open-devices">
            Open Headphones
          </button>
        ) : null}
        <div className="min-h-[1.6em] text-[clamp(15px,1.5vw,19px)] field-home-fx" data-testid="home-fx">
          {text.linkConnected && text.fxPresetName ? (
            <>
              FX{" "}
              <button type="button" className="field-home-fxlink cursor-pointer" onClick={onEditFx}>
                {text.fxPresetName}
              </button>
            </>
          ) : null}
        </div>
        {voice ? <VoiceRow voice={voice} onSetVoice={onSetVoice} /> : null}
      </div>

      <div style={{ gridColumn: 2, gridRow: compact ? "1" : "1 / span 2" }}>
        <OutMeter snapshotRef={snapshotRef} ballistics={ballistics} clock={clock} compact={compact} />
      </div>

      <div style={{ gridColumn: compact ? "1 / -1" : "1" }}>
        <FaultStrip faults={text.faults} nowMs={text.uptimeMs} />
      </div>
    </div>
  );
}
