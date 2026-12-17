import { Led } from "../../components/BoardArt";
import type { LedPattern } from "../../components/boardLed";
import { Card } from "../../components/ui/Card";
import type { ButtonMap } from "../../proto/library";

const LIGHT: Record<LedPattern, string> = {
  solid: "Solid: playing.",
  idle: "On with a brief blink: connected, nothing playing.",
  slow: "Slow blink: no headphones connected.",
  fast: "Fast blink: pairing or connecting.",
  voice: "Double blink: microphone is live.",
  phone: "Very fast blink: a phone is asking for access. Press the button to give it access.",
  off: "Off.",
};

/** Indexed by action id (`core::app::hw_button::ButtonAction`), in the Dongle page's words. */
const ACTIONS = ["Nothing", "Play / pause", "Next track", "Voice mode on / off", "Pair new headphones", "Connect / disconnect", "Next paired headphones", "Change LDAC quality"];

/** For a board without a screen: what its light is saying and what its button does. */
export function DongleCard({ led, buttons, onChange }: { led: LedPattern; buttons: ButtonMap | undefined; onChange: () => void }) {
  return (
    <Card data-testid="dongle-home-card" aria-labelledby="home-dongle-title">
      <div className="pl-home-card-head flex items-center justify-between gap-3">
        <h2 id="home-dongle-title" className="field-card-title">
          On the dongle
        </h2>
        {buttons ? (
          <button type="button" className="pl-home-link" onClick={onChange}>
            Change
          </button>
        ) : null}
      </div>
      <p className="field-text mt-2.5 flex items-center gap-3">
        <span aria-hidden="true" className="flex">
          <Led pattern={led} />
        </span>
        <span>
          <b>Light</b> · {LIGHT[led]}
        </span>
      </p>
      {buttons ? (
        <dl className="pl-home-kv">
          {(
            [
              ["Press", buttons.single],
              ["Double press", buttons.double],
              ["Hold", buttons.hold],
            ] as const
          ).map(([label, action]) => (
            <div key={label} className="contents">
              <dt>{label}</dt>
              <dd>{ACTIONS[action] ?? "Unknown action"}</dd>
            </div>
          ))}
        </dl>
      ) : null}
    </Card>
  );
}
