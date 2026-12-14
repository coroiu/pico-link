import { Card } from "../../components/ui/Card";
import type { Faults } from "../../proto/telemetry";
import { faultWords, type FaultContext } from "./faultCopy";
import { buildFaultRows, formatAge } from "./faults";

/** What went wrong lately, newest first; when nothing has, it says so. */
export function ConnectionCard({ faults, nowMs, linked, context }: { faults: Faults; nowMs: number; linked: boolean; context: FaultContext }) {
  const rows = buildFaultRows(faults, nowMs);
  // Without a link there is nothing to reassure about, but a fault (a dropped link) still needs saying.
  if (!linked && rows.length === 0) return null;
  return (
    <Card title="Connection" data-testid="connection-card">
      {rows.length === 0 ? (
        <div className="mt-1.5 flex items-center gap-3">
          <span className="pl-badge pl-badge--ok" aria-hidden="true">
            ✓
          </span>
          <p className="field-text">No skips or slowdowns recently.</p>
        </div>
      ) : (
        <ul>
          {rows.map((row) => {
            const words = faultWords(row.key, context);
            const audible = row.severity === "audible";
            const count = row.count > 1 ? `×${row.count > 99 ? "99+" : row.count}` : "";
            return (
              <li key={row.key} className="pl-home-fault" data-testid={`fault-row-${row.key}`}>
                <span className={`pl-badge ${audible ? "" : "pl-home-badge--warn"}`} aria-hidden="true">
                  !
                </span>
                <div className="min-w-0">
                  <p className={`font-semibold ${row.tier === "recent" ? "field-c-ink2" : audible ? "field-c-err" : "field-c-warn"}`}>{words.title}</p>
                  <p className="field-text">{words.text}</p>
                  <p className="field-hint field-mono">{[row.name, row.valueText === String(row.count) ? "" : row.valueText, count, formatAge(row.ageMs)].filter(Boolean).join(" · ")}</p>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </Card>
  );
}
