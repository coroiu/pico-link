import { Card } from "../../components/ui/Card";
import type { LibraryDevice, LibraryEffect } from "../../proto/library";
import type { LibraryController } from "../../session/library";
import { libraryOpError, OpError, SAVED, useOp } from "./useOp";

/** The sound profile the connected pair uses. */
export function SoundCard({ device, effects, library, onEdit }: { device: LibraryDevice; effects: LibraryEffect[]; library: LibraryController; onEdit: () => void }) {
  const { pending, error, run } = useOp();
  const value = effects.some((e) => e.id === device.presetId) ? device.presetId : 0;

  const pick = (effectId: number) =>
    run(async () => {
      const outcome = await library.assign(device.addr, effectId);
      if (outcome.kind === "done") await library.refreshLibrary();
      return libraryOpError(outcome);
    }, SAVED);

  return (
    <Card title="Sound" data-testid="sound-card">
      <p className="field-text mb-3">The sound profile these headphones use. It follows them, not this computer.</p>
      <div className="flex flex-wrap items-center gap-3">
        <select className="field-input min-w-0 flex-1 basis-40" aria-label="Sound profile" value={value} disabled={pending} onChange={(e) => pick(Number(e.target.value))}>
          <option value={0}>None (flat)</option>
          {effects.map((e) => (
            <option key={e.id} value={e.id}>
              {e.preset.name}
            </option>
          ))}
        </select>
        <button type="button" className="pl-home-link" onClick={onEdit}>
          Edit profiles
        </button>
      </div>
      <OpError error={error} />
    </Card>
  );
}
