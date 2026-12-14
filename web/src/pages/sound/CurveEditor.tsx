import * as React from "react";
import type { Band } from "../../proto/library";
import { MAX_BANDS } from "../../proto/library";
import {
  DB_RANGE,
  DEFAULT_PAD,
  bandFreqHz,
  bandGainDb,
  bandQ,
  biquadForBand,
  clamp,
  computeDrag,
  computeNudge,
  computeWheelQ,
  dbToY,
  fmtFreqLabel,
  freqToX,
  hitTestBand,
  magnitudeDb,
  responseDb,
  xToFreq,
  yToDb,
} from "./math";
import type { CurveGeom, NudgeKey } from "./math";

interface CurveEditorProps {
  bands: Band[];
  selected: number;
  bypass: boolean;
  onSelect: (index: number) => void;
  onChangeBand: (index: number, patch: Partial<Pick<Band, "freqHalfHz" | "gainCdb" | "qMilli">>) => void;
  onAddBand: (freqHz: number, gainDb: number) => void;
  onRemoveBand: (index: number) => void;
}

const N_CURVE_STEPS = 160;
/** Pointer distance that still grabs a point; wide enough for a finger. */
const HIT_PX = 20;
const FALLBACK_WIDTH = 640;

const signed = (db: number) => `${db > 0 ? "+" : ""}${db.toFixed(1)} dB`;

/**
 * The frequency response: log 20 Hz to 20 kHz, +-15 dB, the composite line
 * over the selected band's own shape. Each point is a focusable slider
 * (arrows nudge, Shift for big steps, Delete removes); drag moves frequency
 * and gain (Shift: fine), the wheel over a point changes Q, double-click on
 * empty space adds a band.
 */
export function CurveEditor({ bands, selected, bypass, onSelect, onChangeBand, onAddBand, onRemoveBand }: CurveEditorProps) {
  const svgRef = React.useRef<SVGSVGElement>(null);
  const [width, setWidth] = React.useState(FALLBACK_WIDTH);
  const [readout, setReadout] = React.useState<{ x: number; y: number; text: string } | null>(null);
  const dragRef = React.useRef<{ index: number; startFreqHz: number; startGainDb: number; x0: number; y0: number } | null>(null);

  React.useLayoutEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const measure = () => {
      const w = svg.getBoundingClientRect().width;
      if (w > 0) setWidth(Math.round(w));
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(svg);
    return () => observer.disconnect();
  }, []);

  const height = width < 400 ? 220 : 240;
  const g: CurveGeom = { width, height, ...DEFAULT_PAD };

  const localXY = (e: { clientX: number; clientY: number }): [number, number] => {
    const rect = svgRef.current!.getBoundingClientRect();
    return [e.clientX - rect.left, e.clientY - rect.top];
  };

  // A native listener: React's `onWheel` is passive, so it could not stop the page from scrolling.
  const wheelRef = React.useRef<(e: WheelEvent) => void>(() => undefined);
  const onWheelEvent = (e: WheelEvent) => {
    const [x, y] = localXY(e);
    const i = hitTestBand(bands, x, y, g, DB_RANGE, HIT_PX);
    const b = bands[i];
    if (!b) return;
    e.preventDefault();
    onSelect(i);
    onChangeBand(i, { qMilli: Math.round(computeWheelQ(bandQ(b), e.deltaY < 0, e.shiftKey) * 1000) });
  };
  React.useEffect(() => {
    wheelRef.current = onWheelEvent;
  });
  React.useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const onWheel = (e: WheelEvent) => wheelRef.current(e);
    svg.addEventListener("wheel", onWheel, { passive: false });
    return () => svg.removeEventListener("wheel", onWheel);
  }, []);

  const onPointerDown: React.PointerEventHandler<SVGSVGElement> = (e) => {
    const [x, y] = localXY(e);
    const i = hitTestBand(bands, x, y, g, DB_RANGE, HIT_PX);
    if (i < 0) return;
    e.preventDefault();
    onSelect(i);
    svgRef.current?.querySelector<SVGGElement>(`[data-band="${i}"]`)?.focus();
    dragRef.current = { index: i, startFreqHz: bandFreqHz(bands[i]), startGainDb: bandGainDb(bands[i]), x0: x, y0: y };
    svgRef.current?.setPointerCapture?.(e.pointerId);
  };

  const onPointerMove: React.PointerEventHandler<SVGSVGElement> = (e) => {
    const [x, y] = localXY(e);
    const drag = dragRef.current;
    if (drag) {
      const result = computeDrag({ freqHz: drag.startFreqHz, gainDb: drag.startGainDb, x0: drag.x0, y0: drag.y0 }, x, y, g, e.shiftKey);
      onChangeBand(drag.index, { freqHalfHz: Math.round(result.freqHz * 2), gainCdb: Math.round(result.gainDb * 100) });
    }
    const i = drag ? drag.index : hitTestBand(bands, x, y, g, DB_RANGE, HIT_PX);
    e.currentTarget.style.cursor = i >= 0 ? (drag ? "grabbing" : "grab") : "crosshair";
    const freqHz = i >= 0 ? bandFreqHz(bands[i]) : xToFreq(x, g);
    const db = i >= 0 ? bandGainDb(bands[i]) : responseDb(bands, freqHz);
    setReadout({ x, y, text: `${i >= 0 ? `${i + 1} · ` : ""}${fmtFreqLabel(freqHz)} · ${signed(db)}${i >= 0 ? ` · Q ${bandQ(bands[i]).toFixed(2)}` : ""}` });
  };

  const endDrag = () => {
    dragRef.current = null;
  };

  const onDoubleClick: React.MouseEventHandler<SVGSVGElement> = (e) => {
    const [x, y] = localXY(e);
    if (hitTestBand(bands, x, y, g, DB_RANGE, HIT_PX) >= 0 || bands.length >= MAX_BANDS) return;
    onAddBand(Math.round(xToFreq(x, g)), Math.round(clamp(yToDb(y, g), -DB_RANGE, DB_RANGE) * 10) / 10);
  };

  const onPointKeyDown = (i: number) => (e: React.KeyboardEvent) => {
    if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      onRemoveBand(i);
      return;
    }
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight" && e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    e.preventDefault();
    const result = computeNudge(e.key as NudgeKey, bandFreqHz(bands[i]), bandGainDb(bands[i]), e.shiftKey);
    onChangeBand(i, { freqHalfHz: Math.round(result.freqHz * 2), gainCdb: Math.round(result.gainDb * 100) });
  };

  const plotX = (f: number) => freqToX(f, g);
  const plotY = (db: number) => dbToY(clamp(db, -DB_RANGE, DB_RANGE), g);
  const path = (fn: (f: number) => number) => Array.from({ length: N_CURVE_STEPS + 1 }, (_, i) => 20 * 1000 ** (i / N_CURVE_STEPS)).map((f, i) => `${i ? "L" : "M"}${plotX(f).toFixed(1)} ${plotY(fn(f)).toFixed(1)}`).join("");

  const sel = bands[selected];
  const selShape = sel ? biquadForBand(sel) : null;
  const freqLines = width < 420 ? [100, 1000, 10000] : [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000];

  return (
    <div className="relative" data-testid="curve-editor">
      <svg
        ref={svgRef}
        className="pl-fx-curve"
        style={{ height }}
        viewBox={`0 0 ${width} ${height}`}
        role="group"
        aria-label="Frequency response. Drag a point, or focus it and use the arrow keys."
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onPointerLeave={() => setReadout(null)}
        onDoubleClick={onDoubleClick}
        data-testid="curve-svg"
      >
        {freqLines.map((f) => (
          <g key={f}>
            <line className="pl-fx-grid" x1={plotX(f)} x2={plotX(f)} y1={g.padTop} y2={height - g.padBottom} />
            <text x={plotX(f)} y={height - 8} textAnchor="middle">
              {f >= 1000 ? `${f / 1000}k` : f}
            </text>
          </g>
        ))}
        {[-15, -10, -5, 0, 5, 10, 15].map((db) => (
          <g key={db}>
            <line className={db === 0 ? "pl-fx-zero" : "pl-fx-grid"} x1={g.padLeft} x2={width - g.padRight} y1={plotY(db)} y2={plotY(db)} />
            <text x={g.padLeft - 8} y={plotY(db) + 3} textAnchor="end">
              {db > 0 ? `+${db}` : db}
            </text>
          </g>
        ))}
        {selShape ? <path className="pl-fx-area" d={`${path((f) => magnitudeDb(selShape, f))}L${plotX(20000)} ${plotY(0)}L${plotX(20)} ${plotY(0)}Z`} /> : null}
        <path className={`pl-fx-line ${bypass ? "pl-fx-line--off" : ""}`} d={path((f) => responseDb(bands, f))} />
        {bands.map((b, i) => (
          <g
            key={i}
            className="pl-fx-point"
            data-band={i}
            data-selected={i === selected ? "" : undefined}
            data-testid={`curve-point-${i}`}
            tabIndex={0}
            role="slider"
            aria-label={`Band ${i + 1}`}
            aria-valuemin={-DB_RANGE}
            aria-valuemax={DB_RANGE}
            aria-valuenow={bandGainDb(b)}
            aria-valuetext={`${Math.round(bandFreqHz(b))} hertz, ${bandGainDb(b).toFixed(1)} decibels`}
            transform={`translate(${plotX(bandFreqHz(b))} ${plotY(bandGainDb(b))})`}
            onFocus={() => onSelect(i)}
            onKeyDown={onPointKeyDown(i)}
          >
            <circle r={i === selected ? 11 : 9} />
            <text textAnchor="middle" dominantBaseline="central">
              {i + 1}
            </text>
          </g>
        ))}
      </svg>
      {readout ? (
        <div className="field-dialog field-mono pointer-events-none absolute px-2 py-1 text-xs whitespace-nowrap" style={{ left: clamp(readout.x + 14, 0, Math.max(0, width - 200)), top: Math.max(4, readout.y - 30) }}>
          {readout.text}
        </div>
      ) : null}
    </div>
  );
}
