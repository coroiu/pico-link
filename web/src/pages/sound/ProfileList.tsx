import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/Card";
import type { LibraryDevice, LibraryEffect } from "../../proto/library";

interface ProfileListProps {
  profiles: LibraryEffect[];
  devices: LibraryDevice[];
  max: number;
  /** The open profile; null when the open one is the unsaved draft, or none. */
  selectedId: number | null;
  /** The name of a new profile that is not on the dongle yet. */
  draftName: string | null;
  dirty: boolean;
  onSelect: (id: number) => void;
  onOpenDraft: () => void;
  onNew: () => void;
}

function usedBy(id: number, devices: LibraryDevice[]): string {
  const names = devices.filter((d) => d.presetId === id).map((d) => d.name);
  return names.length ? `Used by ${names.join(", ")}` : "Not in use";
}

/** The sound profiles on the dongle (at most 8), each with the headphones that use it. */
export function ProfileList({ profiles, devices, max, selectedId, draftName, dirty, onSelect, onOpenDraft, onNew }: ProfileListProps) {
  const full = profiles.length >= max;
  return (
    <Card className="pl-fx-side" data-testid="profile-library">
      <h2 className="field-eyebrow pl-fx-side-head">
        Profiles · <span data-testid="profile-slots">{`${profiles.length} of ${max}`}</span>
      </h2>
      <ul className="pl-fx-list" data-testid="profile-list">
        {profiles.map((p) => (
          <li key={p.id}>
            <button type="button" className="field-row pl-fx-item" aria-current={p.id === selectedId ? "true" : undefined} onClick={() => onSelect(p.id)} data-testid={`profile-item-${p.id}`}>
              <b>
                {p.preset.name}
                {p.id === selectedId && dirty ? <span className="field-c-warn"> • unsaved</span> : null}
              </b>
              <span>{usedBy(p.id, devices)}</span>
            </button>
          </li>
        ))}
        {draftName !== null ? (
          <li>
            <button type="button" className="field-row pl-fx-item" aria-current="true" onClick={onOpenDraft} data-testid="profile-item-new">
              <b>{draftName}</b>
              <span className="field-c-warn">Not saved yet</span>
            </button>
          </li>
        ) : null}
      </ul>
      <div className="p-2">
        <Button type="button" variant="outline" className="w-full" disabled={full} onClick={onNew}>
          New or import…
        </Button>
        {full ? <p className="field-hint mt-1.5">{max} profiles is the most the dongle holds.</p> : null}
      </div>
    </Card>
  );
}
