import * as React from "react";
import { clamp } from "./math";

interface NumberFieldProps {
  label: string;
  value: number;
  format: (value: number) => string;
  min: number;
  max: number;
  step: number;
  /** A value inside `[min, max]`: as typed when already in range, clamped on leaving the field otherwise. */
  onCommit: (value: number) => void;
  disabled?: boolean;
  className?: string;
}

/**
 * An exact-entry number input. It keeps the typed text while the field is
 * being edited, so a half-typed "1" of "1000" is neither clamped up to the
 * minimum nor written back over what the user is typing.
 */
export function NumberField({ label, value, format, min, max, step, onCommit, disabled, className }: NumberFieldProps) {
  const [text, setText] = React.useState<string | null>(null);
  return (
    <input
      type="number"
      className={`field-input field-mono ${className ?? ""}`}
      aria-label={label}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      value={text ?? format(value)}
      onChange={(e) => {
        setText(e.target.value);
        const v = parseFloat(e.target.value);
        if (v >= min && v <= max) onCommit(v);
      }}
      onBlur={() => {
        if (text === null) return;
        const v = parseFloat(text);
        if (!Number.isNaN(v) && (v < min || v > max)) onCommit(clamp(v, min, max));
        setText(null);
      }}
    />
  );
}
