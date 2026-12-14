import * as React from "react";
import { Card } from "../../components/ui/Card";
import { Segmented } from "../../components/ui/Segmented";
import type { LibraryDevice } from "../../proto/library";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { LibraryController } from "../../session/library";
import type { RadioController } from "../../session/radio";
import { opErrorText } from "../headphones/devicesCopy";
import { OpError, SAVED, useOp } from "./useOp";

/** Host op 12's values; 4 is Adaptive. */
const OPTIONS = [
  { value: 4, label: "Adaptive", help: "Follows the connection: best quality when the air is clear, steps down instead of skipping." },
  { value: 1, label: "990", help: "Best audio. May skip in busy places." },
  { value: 2, label: "660", help: "Balanced." },
  { value: 3, label: "330", help: "Most reliable." },
];

const KBPS: Record<number, number[]> = { 1: [990, 909], 2: [660, 606], 3: [330, 303] };

/** What the live stream shows, for firmware that does not report the saved choice (or a pair never given one). */
function liveQuality(text: HomeSnapshot): number | null {
  if (text.kbpsAdaptive) return 4;
  const hit = Object.entries(KBPS).find(([, rates]) => text.kbpsIsLive && rates.includes(text.kbps));
  return hit ? Number(hit[0]) : null;
}

export function QualityCard({ device, text, radio, library }: { device: LibraryDevice; text: HomeSnapshot; radio: RadioController; library: LibraryController }) {
  const { pending, error, run } = useOp();
  // Keyed by address: a pick belongs to the pair it was made on.
  const [picked, setPicked] = React.useState<{ addr: string; quality: number } | null>(null);
  const value = (picked?.addr === device.addr ? picked.quality : null) ?? (device.ldacQuality || liveQuality(text));

  const pick = (quality: number) =>
    run(async () => {
      const outcome = await radio.setDeviceQuality(device.addr, quality);
      if (outcome.kind !== "done") return opErrorText(outcome);
      setPicked({ addr: device.addr, quality });
      await library.refreshLibrary();
      return null;
    }, SAVED);

  return (
    <Card title="Quality" data-testid="quality-card">
      <p className="field-text mb-3">{OPTIONS.find((o) => o.value === value)?.help ?? "Pick the LDAC quality in kbps."}</p>
      <Segmented label="LDAC quality in kbps" options={OPTIONS} value={value} onChange={pick} disabled={pending} />
      <OpError error={error} />
    </Card>
  );
}
