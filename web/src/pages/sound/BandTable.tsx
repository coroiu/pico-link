import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/Card";
import type { Band, BandKind } from "../../proto/library";
import { MAX_BANDS } from "../../proto/library";
import { BAND_FREQ_MAX, BAND_FREQ_MIN, BAND_GAIN_MAX, BAND_GAIN_MIN, BAND_Q_MAX, BAND_Q_MIN } from "./bandOps";
import { bandFreqHz, bandGainDb, bandQ, fmtFreq, freqHzToWire, gainDbToWire, qToWire } from "./math";
import { NumberField } from "./NumberField";

interface BandTableProps {
  bands: Band[];
  selected: number;
  onSelect: (index: number) => void;
  onChange: (index: number, patch: Partial<Band>) => void;
  onRemove: (index: number) => void;
  onAdd: () => void;
}

const KIND_LABEL: Record<BandKind, string> = { peak: "Peak", lowShelf: "Low shelf", highShelf: "High shelf" };

/** Exact values for every band: the precise alternative to dragging the curve. */
export function BandTable({ bands, selected, onSelect, onChange, onRemove, onAdd }: BandTableProps) {
  return (
    <Card>
      <div className="mb-2 flex items-center justify-between">
        <h2 className="field-card-title">Bands</h2>
        <span className="pl-fx-count" data-testid="band-count">
          {bands.length} of {MAX_BANDS}
        </span>
      </div>
      <div className="pl-fx-bands" data-testid="band-rows">
        <div className="pl-fx-band pl-fx-band--head" aria-hidden="true">
          <span />
          <span className="pl-fx-btype">Type</span>
          <span>Hz</span>
          <span>dB</span>
          <span>Q</span>
          <span />
        </div>
        {bands.map((b, i) => (
          // Focusing or clicking anything in a row selects the band on the curve.
          <div key={i} className="pl-fx-band" data-selected={i === selected ? "" : undefined} data-testid={`band-row-${i}`} onClick={() => onSelect(i)} onFocus={() => onSelect(i)}>
            <span className="pl-fx-count">{i + 1}</span>
            <select className="field-input pl-fx-btype" value={b.kind} onChange={(e) => onChange(i, { kind: e.target.value as BandKind })} aria-label={`Band ${i + 1} type`}>
              <option value="peak">{KIND_LABEL.peak}</option>
              <option value="lowShelf">{KIND_LABEL.lowShelf}</option>
              <option value="highShelf">{KIND_LABEL.highShelf}</option>
            </select>
            <NumberField className="pl-fx-bfreq" label={`Band ${i + 1} frequency`} value={bandFreqHz(b)} format={fmtFreq} min={BAND_FREQ_MIN} max={BAND_FREQ_MAX} step={1} onCommit={(v) => onChange(i, { freqHalfHz: freqHzToWire(v) })} />
            <NumberField className="pl-fx-bgain" label={`Band ${i + 1} gain`} value={bandGainDb(b)} format={(v) => v.toFixed(1)} min={BAND_GAIN_MIN} max={BAND_GAIN_MAX} step={0.1} onCommit={(v) => onChange(i, { gainCdb: gainDbToWire(v) })} />
            <NumberField className="pl-fx-bq" label={`Band ${i + 1} Q`} value={bandQ(b)} format={(v) => v.toFixed(2)} min={BAND_Q_MIN} max={BAND_Q_MAX} step={0.05} onCommit={(v) => onChange(i, { qMilli: qToWire(v) })} />
            <button
              type="button"
              className="pl-fx-remove"
              title="Remove band"
              aria-label={`Remove band ${i + 1}`}
              onClick={(e) => {
                e.stopPropagation();
                onRemove(i);
              }}
              onFocus={(e) => e.stopPropagation()}
            >
              ×
            </button>
          </div>
        ))}
      </div>
      <Button type="button" variant="outline" size="sm" className="mt-3" disabled={bands.length >= MAX_BANDS} onClick={onAdd}>
        Add band
      </Button>
    </Card>
  );
}
