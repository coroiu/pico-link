export type BatteryTier = "normal" | "low" | "critical";

const INNER_W = 15;

/** Fill width in viewBox px: round(inner * pct/100), min 2 if > 0 (Uma web section 6). */
export function batteryFillWidth(pct: number): number {
  if (pct <= 0) return 0;
  return Math.max(2, Math.round((INNER_W * Math.min(pct, 100)) / 100));
}

export function batteryTier(pct: number): BatteryTier {
  return pct <= 10 ? "critical" : pct <= 20 ? "low" : "normal";
}

/** Tooltip / aria text. Only the number exists today; left/right/case and age are not in telemetry yet. */
export function batteryLabel(pct: number): string {
  return `Headphones battery ${pct}%`;
}

const TIER_CLASS: Record<BatteryTier, string> = {
  normal: "text-muted-foreground field-c-ink2",
  low: "text-warning field-c-warn",
  critical: "field-c-err",
};

/**
 * Headphone battery glyph, leftmost in the TopBar volume cluster. `null`
 * renders nothing (no empty outline, zero width) so volume/BT never shift.
 */
export function BatteryGlyph({ percent, compact }: { percent: number | null; compact: boolean }) {
  if (percent === null) return null;
  const label = batteryLabel(percent);
  const fillW = batteryFillWidth(percent);
  return (
    <svg
      role="img"
      aria-label={label}
      width={compact ? 18 : 22}
      height={compact ? 10 : 12}
      viewBox="0 0 22 12"
      className={TIER_CLASS[batteryTier(percent)]}
      data-testid="chrome-battery"
    >
      <title>{label}</title>
      <rect x="0.75" y="0.75" width="18.5" height="10.5" rx="2" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <rect x="19.5" y="3.5" width="2" height="5" rx="0.5" fill="currentColor" />
      {fillW > 0 ? <rect x="2.5" y="2.5" width={fillW} height="7" rx="0.5" fill="currentColor" data-testid="chrome-battery-fill" /> : null}
    </svg>
  );
}
