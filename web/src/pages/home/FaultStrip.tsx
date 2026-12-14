import type { ReactNode } from "react";
import { buildFaultRows, formatAge } from "./faults";
import type { FaultRow } from "./faults";
import type { Faults } from "../../proto/telemetry";

const GLYPH_PATH: Record<FaultRow["glyph"], ReactNode> = {
  up: <path d="M7 2 L13 12 L1 12 Z" fill="currentColor" />,
  down: <path d="M1 2 L13 2 L7 12 Z" fill="currentColor" />,
  square: <rect x="3" y="3" width="8" height="8" fill="currentColor" />,
};

interface FaultStripProps {
  faults: Faults;
  nowMs: number;
}

/**
 * The audio fault strip (design `.planning/design/2026-09-07-home-fault-
 * strip.md`, mock's `#hFaults`): device-authored fault names, value + "N s
 * ago", newest first, capped at 4 rows, reserving fixed height so a new
 * fault never shifts anything above it (mock: `.faults{min-height:calc(4 *
 * 30px)}`).
 */
export function FaultStrip({ faults, nowMs }: FaultStripProps) {
  const rows = buildFaultRows(faults, nowMs);

  return (
    <div className="col-span-full" data-testid="fault-strip">
      <div className="field-home-rule mt-3.5 mb-2.5 h-px md:mt-7" />
      <div className="flex min-h-[120px] flex-col-reverse" data-testid="fault-rows">
        {rows.map((row) => {
          const tone = row.severity === "audible" ? "field-fault--audible" : "field-fault--warn";
          const tier = row.tier === "recent" ? "field-fault--recent" : "";
          return (
            <div
              key={row.key}
              className={`grid h-[30px] grid-cols-[18px_minmax(0,1fr)_auto_44px] items-center gap-3 text-[15px] font-semibold tracking-[0.04em] ${tone} ${tier}`}
              data-testid={`fault-row-${row.key}`}
              title={`First seen ${formatAge(row.ageMs)}`}
            >
              <svg className="field-fault-glyph" width="14" height="14" viewBox="0 0 14 14">
                {GLYPH_PATH[row.glyph]}
              </svg>
              <span className="field-fault-name">{row.name}</span>
              <span className="field-fault-meta text-[13px] font-normal tracking-normal">
                {row.valueText ? `${row.valueText} · ` : ""}
                {formatAge(row.ageMs)}
              </span>
              <span className="field-fault-count text-right">{row.count > 1 ? `\u00d7${row.count > 99 ? "99+" : row.count}` : ""}</span>
            </div>
          );
        })}
      </div>
    </div>
  );
}
