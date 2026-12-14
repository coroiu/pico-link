import * as React from "react";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { OutLevelBallistics } from "../../meter/ballistics";
import type { ClockOffsetEstimator } from "../../session/clock";
import { computeChannelView, METER_SEGMENT_COUNT, segmentZone } from "./meterView";

interface OutMeterProps {
  snapshotRef: React.RefObject<HomeSnapshot | null>;
  ballistics: OutLevelBallistics;
  clock: ClockOffsetEstimator;
}

interface Colors {
  divider: string;
  safe: string;
  warn: string;
  err: string;
  brandBright: string;
}

const FALLBACK: Colors = { divider: "#2b2a35", safe: "#f4f1ea", warn: "#ffba40", err: "#ff6054", brandBright: "#ac9fff" };

function readColors(): Colors {
  if (typeof document === "undefined") return FALLBACK;
  const style = getComputedStyle(document.documentElement);
  const read = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  return {
    divider: read("--field-meter-unlit", FALLBACK.divider),
    safe: read("--field-meter-safe", FALLBACK.safe),
    warn: read("--field-warn", FALLBACK.warn),
    err: read("--field-err", FALLBACK.err),
    brandBright: read("--field-accent", FALLBACK.brandBright),
  };
}

function zoneColor(colors: Colors, index: number): string {
  switch (segmentZone(index)) {
    case "err":
      return colors.err;
    case "warn":
      return colors.warn;
    default:
      return colors.safe;
  }
}

/**
 * The Home OUT level meter (design of record: UMA DESIGN on
 * pico-link-jyhk.8, mock `.meter`): a horizontal 48-segment bar per channel,
 * quietest segment at the left, a distinct-coloured peak-hold marker, and
 * "absent, never frozen" staleness (`computeChannelView`'s `live` flag) --
 * the whole column blanks rather than showing a stuck last reading.
 *
 * Per the design's hot-path rule ("meters ... never through React state at
 * 30Hz"), the 48+48 segment `<div>`s are created once by React and then
 * driven directly via refs from a `requestAnimationFrame` loop -- no
 * per-frame React render.
 */
export function OutMeter({ snapshotRef, ballistics, clock }: OutMeterProps) {
  const segRefsL = React.useRef<Array<HTMLDivElement | null>>([]);
  const segRefsR = React.useRef<Array<HTMLDivElement | null>>([]);
  const rootRef = React.useRef<HTMLDivElement | null>(null);
  const colorsRef = React.useRef<Colors>(readColors());

  React.useEffect(() => {
    let raf = 0;
    const draw = () => {
      const colors = (colorsRef.current = readColors());
      const nowMs = clock.toDeviceMs(performance.now());
      const query = nowMs === null ? { stale: true, displayedPeakL: 0, displayedPeakR: 0, holdL: 0, holdR: 0 } : ballistics.query(nowMs);
      const snapshot = snapshotRef.current;
      const linkOk = snapshot?.linkConnected ?? false;

      const left = linkOk ? computeChannelView(query, query.displayedPeakL, query.holdL) : { live: false, filled: 0, holdIndex: null };
      const right = linkOk ? computeChannelView(query, query.displayedPeakR, query.holdR) : { live: false, filled: 0, holdIndex: null };
      const live = left.live || right.live;

      if (rootRef.current) rootRef.current.style.visibility = live ? "visible" : "hidden";

      for (const [channel, refs] of [
        [left, segRefsL.current],
        [right, segRefsR.current],
      ] as const) {
        for (let i = 0; i < METER_SEGMENT_COUNT; i++) {
          const el = refs[i];
          if (!el) continue;
          if (!channel.live) {
            el.style.background = "transparent";
            continue;
          }
          if (channel.holdIndex === i) {
            el.style.background = i === METER_SEGMENT_COUNT - 1 ? colors.err : colors.brandBright;
          } else {
            el.style.background = i < channel.filled ? zoneColor(colors, i) : colors.divider;
          }
        }
      }

      raf = requestAnimationFrame(draw);
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, [snapshotRef, ballistics, clock]);

  return (
    <div ref={rootRef} className="field-meter pl-home-meter" aria-hidden="true" data-testid="out-meter">
      {([segRefsL, segRefsR] as const).map((refs, ch) => (
        <React.Fragment key={ch}>
          <span className="field-eyebrow">{ch === 0 ? "L" : "R"}</span>
          <div className="pl-home-meter-row" data-testid={`meter-row-${ch === 0 ? "l" : "r"}`}>
            {Array.from({ length: METER_SEGMENT_COUNT }, (_, i) => (
              <div
                key={i}
                ref={(el) => {
                  refs.current[i] = el;
                }}
                className="field-meter-seg"
              />
            ))}
          </div>
        </React.Fragment>
      ))}
    </div>
  );
}
