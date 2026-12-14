import "./ui.css";

interface SwitchProps {
  /** Accessible name. */
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** Red when on: it means the microphone is live. */
  live?: boolean;
  disabled?: boolean;
}

export function Switch({ label, checked, onChange, live, disabled }: SwitchProps) {
  return <button type="button" role="switch" aria-label={label} aria-checked={checked} disabled={disabled} onClick={() => onChange(!checked)} className={`field pl-switch ${live ? "pl-switch--live" : ""}`} />;
}
