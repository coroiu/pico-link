import * as React from "react";
import { Button } from "../../components/ui/button";
import { BRIGHTNESS_PERCENTS } from "../../proto/ops";
import type { LibraryController } from "../../session/library";
import { COPY } from "./backupCopy";

interface ScreenCardProps {
  library: LibraryController;
  /** The dongle's saved brightness percent. */
  brightness: number;
}

/** Screen brightness (bead pico-link-3eic). A pick applies and saves at once. */
export function ScreenCard({ library, brightness }: ScreenCardProps) {
  const [pending, setPending] = React.useState<number | null>(null);
  const [failed, setFailed] = React.useState(false);

  const pick = async (percent: number) => {
    setPending(percent);
    setFailed(false);
    try {
      setFailed((await library.setBrightness(percent)).kind !== "done");
    } catch {
      setFailed(true);
    } finally {
      setPending(null);
    }
  };

  return (
    <section className="field field-card field-sc" data-testid="screen-card" aria-labelledby="screen-card-title">
      <h3 id="screen-card-title" className="field-card-title mb-2">
        {COPY.screenTitle}
      </h3>
      <p className="field-text mb-3">{COPY.brightnessHelp}</p>
      <div className="grid grid-cols-5 gap-2 sm:flex sm:flex-wrap" role="group" aria-label={COPY.brightnessLabel}>
        {BRIGHTNESS_PERCENTS.map((p) => (
          <Button key={p} size="sm" variant={p === brightness ? "default" : "outline"} aria-pressed={p === brightness} disabled={pending !== null} onClick={() => void pick(p)}>
            {p}%
          </Button>
        ))}
      </div>
      {failed ? (
        <p className="field-error mt-2" role="alert">
          {COPY.brightnessFailed}
        </p>
      ) : null}
    </section>
  );
}
