import * as React from "react";
import type { ButtonMap } from "../../proto/library";
import type { LibraryController } from "../../session/library";
import { COPY } from "./backupCopy";

/** Indexed by action id (`core::app::hw_button::ButtonAction`). */
const ACTIONS = ["Nothing", "Play / pause", "Next track", "Voice mode on / off", "Pair new headphones", "Connect / disconnect", "Next paired headphones", "Change LDAC quality", "Allow a phone"];
const VOICE_ACTION = 3;
const ALLOW_PHONE_ACTION = 8;

const ROWS = [
  { key: "single", label: COPY.buttonPress },
  { key: "double", label: COPY.buttonDouble },
  { key: "hold", label: COPY.buttonHold },
] as const;

interface ButtonCardProps {
  library: LibraryController;
  /** The dongle's saved actions. */
  map: ButtonMap;
  /** Voice mode needs a headset mic; without one it is not offered. */
  hasVoice: boolean;
  /** "Allow a phone" needs BLE control; without it the action is not offered. */
  hasPhones?: boolean;
}

/** The hardware button's actions (bead pico-link-g40i.4). A pick applies and saves at once. */
export function ButtonCard({ library, map, hasVoice, hasPhones = false }: ButtonCardProps) {
  const [pending, setPending] = React.useState<ButtonMap | null>(null);
  const [failed, setFailed] = React.useState(false);
  const shown = pending ?? map;

  const pick = async (next: ButtonMap) => {
    setPending(next);
    setFailed(false);
    try {
      setFailed((await library.setButtonMap(next)).kind !== "done");
    } catch {
      setFailed(true);
    } finally {
      setPending(null);
    }
  };

  return (
    <section className="field field-card field-sc" data-testid="button-card" aria-labelledby="button-card-title">
      <h3 id="button-card-title" className="field-card-title mb-2">
        {COPY.buttonTitle}
      </h3>
      <p className="field-text mb-3">{COPY.buttonHelp}</p>
      <div className="grid max-w-[520px] grid-cols-1 gap-3">
        {ROWS.map(({ key, label }) => {
          const value = shown[key];
          return (
            <label key={key} className="field-text flex flex-wrap items-center justify-between gap-2">
              {label}
              <select className="field-input w-full sm:w-[320px]" data-testid={`button-${key}`} value={value} disabled={pending !== null} onChange={(e) => void pick({ ...map, [key]: Number(e.target.value) })}>
                {ACTIONS.map((name, id) =>
                  id === VOICE_ACTION && !hasVoice ? (
                    value === id ? (
                      <option key={id} value={id}>
                        Voice mode (not on this board)
                      </option>
                    ) : null
                  ) : id === ALLOW_PHONE_ACTION && !hasPhones && value !== id ? null : (
                    <option key={id} value={id}>
                      {name}
                    </option>
                  ),
                )}
                {value >= ACTIONS.length ? <option value={value}>Unknown action</option> : null}
              </select>
            </label>
          );
        })}
      </div>
      {hasPhones ? <p className="field-hint mt-3">{COPY.buttonAllowPhoneHelp}</p> : null}
      <p className="field-hint mt-3">{COPY.buttonBootNote}</p>
      {failed ? (
        <p className="field-error mt-2" role="alert">
          {COPY.buttonFailed}
        </p>
      ) : null}
    </section>
  );
}
