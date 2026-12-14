import { micLive, type HomeSnapshot } from "../../proto/telemetry";
import { BatteryGlyph } from "./BatteryGlyph";
import { chromeVolumeText } from "./volume";

/** Battery, volume (or MUTE) and the live-microphone mark: what the old title bar carried. */
export function HomeStatus({ text }: { text: HomeSnapshot }) {
  const vol = chromeVolumeText(text);
  return (
    <div className="field mx-auto flex max-w-[920px] items-center justify-end gap-3 text-sm font-semibold" data-testid="home-status">
      {micLive(text.voice) ? (
        <span role="status" aria-label="Microphone live" className="field-mic flex items-center gap-1 rounded-full px-2 py-0.5 text-xs font-bold" data-testid="home-mic">
          MIC
        </span>
      ) : null}
      <BatteryGlyph percent={text.extras?.batteryPercent ?? null} compact={false} />
      {vol.text && !vol.warn ? (
        <span className="field-eyebrow" data-testid="home-volume-label">
          VOL
        </span>
      ) : null}
      <span className={`tabular-nums ${vol.warn ? "field-c-warn" : ""}`} data-testid="home-volume">
        {vol.text}
      </span>
    </div>
  );
}
