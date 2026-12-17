import { Led } from "../../components/BoardArt";
import type { LedPattern } from "../../components/boardLed";
import { DONGLE_COPY as D } from "./dongleCopy";

/** The base patterns of the firmware's `status_led_logic.h`. */
const PATTERNS: { pattern: LedPattern; text: string }[] = [
  { pattern: "solid", text: D.lightSolid },
  { pattern: "idle", text: D.lightIdle },
  { pattern: "slow", text: D.lightSlow },
  { pattern: "fast", text: D.lightFast },
  { pattern: "voice", text: D.lightVoice },
  { pattern: "phone", text: D.lightPhone },
];

/** The legend for the board's one light. */
export function LightCard({ hasVoice, hasPhone = false }: { hasVoice: boolean; /** The board has BLE phone control: the button answers a phone that asks to pair. */ hasPhone?: boolean }) {
  return (
    <section className="field field-card field-sc" data-testid="light-card" aria-labelledby="light-card-title">
      <h3 id="light-card-title" className="field-card-title mb-2">
        {D.lightTitle}
      </h3>
      <p className="field-text">{D.lightIntro}</p>
      <ul className="field-text mt-2 flex flex-col gap-2">
        {PATTERNS.filter((p) => hasVoice || p.pattern !== "voice")
          .filter((p) => hasPhone || p.pattern !== "phone").map(({ pattern, text }) => (
          <li key={pattern} className="flex items-center gap-3">
            <Led pattern={pattern} />
            {text}
          </li>
        ))}
      </ul>
      <p className="field-hint mt-3">{D.lightCue}</p>
    </section>
  );
}
