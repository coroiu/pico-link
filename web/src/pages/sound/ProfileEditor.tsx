// The open profile: name and live preview over the curve, the band values,
// then preamp, crossfeed, mic boost and who uses it. Presentational: every
// change goes up to `SoundProfiles`, which owns the draft.
import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/Card";
import { Segmented } from "../../components/ui/Segmented";
import { Switch } from "../../components/ui/Switch";
import type { Band, CrossfeedLevel, LibraryDevice, LibraryEffect, MicBoost, Preamp, Preset } from "../../proto/library";
import { BandTable } from "./BandTable";
import { checkName } from "./bandOps";
import { CurveEditor } from "./CurveEditor";
import { effectivePreampDb, peakBoostDb } from "./math";
import { NumberField } from "./NumberField";

const XFEED_OPTIONS: { value: CrossfeedLevel; label: string }[] = [
  { value: "off", label: "Off" },
  { value: "weak", label: "Weak" },
  { value: "medium", label: "Medium" },
  { value: "strong", label: "Strong" },
];

const micBoostLabel = (step: number) => (step ? `+${step * 3} dB` : "Off");

interface ProfileEditorProps {
  draft: Preset;
  nameCheck: ReturnType<typeof checkName>;
  nameRef: React.Ref<HTMLInputElement>;
  selectedBand: number;
  /** The saved profile being edited; null for a new one. */
  savedId: number | null;
  profiles: LibraryEffect[];
  devices: LibraryDevice[];
  /** The headphone a preview plays on. */
  connectedName: string | null;
  live: boolean;
  bypass: boolean;
  micBoost: boolean;
  onLive: (live: boolean) => void;
  onBypass: () => void;
  onPatch: (patch: Partial<Preset>) => void;
  onSelectBand: (index: number) => void;
  onPatchBand: (index: number, patch: Partial<Band>) => void;
  onAddBand: (freqHz: number, gainDb: number) => void;
  onRemoveBand: (index: number) => void;
  onAssign: (addr: string, on: boolean) => void;
}

export function ProfileEditor(props: ProfileEditorProps) {
  const { draft, nameCheck, nameRef, selectedBand, savedId, profiles, devices, connectedName, live, bypass, micBoost, onLive, onBypass, onPatch, onSelectBand, onPatchBand, onAddBand, onRemoveBand, onAssign } = props;
  return (
    <>
      <Card aria-label="Profile and frequency response">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-40 flex-1 items-center gap-2">
            <input ref={nameRef} className="field-input pl-fx-name" maxLength={32} spellCheck={false} aria-label="Profile name" value={draft.name} onChange={(e) => onPatch({ name: e.target.value })} data-testid="profile-name-input" />
            <span className={`pl-fx-count ${nameCheck.invalid ? "field-c-err" : ""}`} data-testid="profile-name-counter">
              {nameCheck.reason === "taken" ? "name taken" : nameCheck.reason === "empty" ? "name required" : `${nameCheck.byteLength} / 16`}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <span className="field-text" data-testid="live-label">
              Hear it live{connectedName ? ` on ${connectedName}` : ""}
            </span>
            <Switch label={`Hear it live${connectedName ? ` on ${connectedName}` : ""}`} checked={live && connectedName !== null} disabled={connectedName === null} onChange={onLive} />
            {live && connectedName ? (
              <Button type="button" variant="outline" size="sm" aria-pressed={bypass} onClick={onBypass} title="Compare: hear the stream without this profile">
                Bypass
              </Button>
            ) : null}
          </div>
        </div>
        {connectedName === null ? <p className="field-hint mb-2">No headphones connected: you are editing silently.</p> : null}
        {bypass ? <p className="field-note mb-2">Bypassed: hearing the stream without this profile.</p> : null}
        <CurveEditor bands={draft.bands} selected={selectedBand} bypass={bypass} onSelect={onSelectBand} onChangeBand={onPatchBand} onAddBand={onAddBand} onRemoveBand={onRemoveBand} />
        <p className="field-hint mt-2">Drag a point: sideways for frequency, up and down for gain (Shift: fine). Scroll on it for Q, double-click empty space to add a band. Or type exact values below.</p>
      </Card>

      <BandTable bands={draft.bands} selected={selectedBand} onSelect={onSelectBand} onChange={onPatchBand} onRemove={onRemoveBand} onAdd={() => onAddBand(1000, 0)} />

      <div className="pl-fx-grid2">
        <PreampCard draft={draft} onChange={(preamp) => onPatch({ preamp })} />

        <Card title="Crossfeed">
          <p className="field-text mb-3">Blends a little of each side into the other, like speakers in a room.</p>
          <Segmented label="Crossfeed" options={XFEED_OPTIONS} value={draft.crossfeed} onChange={(crossfeed) => onPatch({ crossfeed })} />
        </Card>

        {micBoost ? (
          <Card title="Mic boost" data-testid="mic-boost">
            <p className="field-text mb-3">Raises your headset microphone in voice mode. A limiter prevents clipping.</p>
            <div className="flex items-center gap-3">
              <input type="range" className="pl-fx-range" min={0} max={6} step={1} value={draft.micBoost ?? 0} aria-label="Mic boost" aria-valuetext={micBoostLabel(draft.micBoost ?? 0)} onChange={(e) => onPatch({ micBoost: Number(e.target.value) as MicBoost })} />
              <span className="field-mono pl-fx-value">{micBoostLabel(draft.micBoost ?? 0)}</span>
            </div>
          </Card>
        ) : null}

        <Card title="Used by">
          <p className="field-text mb-2">{savedId === null ? "Save the profile first, then choose who uses it." : "Forgetting headphones never deletes a profile."}</p>
          <ul className="flex flex-col gap-1.5" data-testid="used-by-list">
            {devices.map((d) => {
              const other = d.presetId && d.presetId !== savedId ? profiles.find((p) => p.id === d.presetId) : undefined;
              return (
                <li key={d.addr}>
                  <label className="pl-fx-check">
                    <input type="checkbox" disabled={savedId === null} checked={savedId !== null && d.presetId === savedId} onChange={(e) => onAssign(d.addr, e.target.checked)} aria-label={`Use on ${d.name}`} />
                    <span>
                      {d.name}
                      {other ? <span className="field-hint"> (now {other.preset.name})</span> : null}
                    </span>
                  </label>
                </li>
              );
            })}
            {devices.length === 0 ? <li className="field-hint">No headphones saved yet.</li> : null}
          </ul>
        </Card>
      </div>
    </>
  );
}

function PreampCard({ draft, onChange }: { draft: Preset; onChange: (preamp: Preamp) => void }) {
  const peak = peakBoostDb(draft.bands);
  const effective = effectivePreampDb(draft.preamp, draft.bands);
  const over = peak + effective;
  return (
    <Card title="Preamp">
      <p className="field-text mb-3">Lowers the level so boosted bands cannot clip.</p>
      <div className="flex flex-wrap items-center gap-3">
        <Segmented
          label="Preamp mode"
          options={[
            { value: "auto", label: "Auto" },
            { value: "explicit", label: "Manual" },
          ]}
          value={draft.preamp.kind}
          onChange={(kind) => {
            if (kind !== draft.preamp.kind) onChange(kind === "auto" ? { kind } : { kind, cdb: Math.round(effective * 100) });
          }}
        />
        {draft.preamp.kind === "auto" ? (
          <span className="field-mono">{effective.toFixed(1)} dB</span>
        ) : (
          <span className="flex items-center gap-2">
            <NumberField className="pl-fx-preamp" label="Preamp dB" value={effective} format={(v) => v.toFixed(1)} min={-24} max={0} step={0.1} onCommit={(v) => onChange({ kind: "explicit", cdb: Math.round(v * 100) })} />
            <span className="field-hint">dB</span>
          </span>
        )}
      </div>
      <p className="field-hint mt-2" data-testid="preamp-line">
        Peak boost +{peak.toFixed(1)} dB · preamp {effective.toFixed(1)} dB
      </p>
      {over > 0.05 ? <p className="field-note mt-1">+{over.toFixed(1)} dB over 0: may clip on loud tracks.</p> : null}
    </Card>
  );
}
