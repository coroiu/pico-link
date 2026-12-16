import "./ui.css";

export interface SegmentOption<T extends string | number> {
  value: T;
  label: React.ReactNode;
  disabled?: boolean;
}

interface SegmentedProps<T extends string | number> {
  /** Names the group for assistive technology. */
  label: string;
  options: readonly SegmentOption<T>[];
  value: T | null;
  onChange: (value: T) => void;
  disabled?: boolean;
  /** Equal-width columns that fill the row, for options with two-line labels. */
  grid?: boolean;
}

/** A small set of exclusive choices: accent fill on the pressed one. */
export function Segmented<T extends string | number>({ label, options, value, onChange, disabled, grid }: SegmentedProps<T>) {
  return (
    <div className={grid ? "field pl-seg pl-seg--grid" : "field pl-seg"}
      style={grid ? ({ "--pl-seg-cols": options.length } as React.CSSProperties) : undefined} role="group" aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" aria-pressed={o.value === value} disabled={disabled || o.disabled} onClick={() => onChange(o.value)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}
