import * as React from "react";
import { cn } from "../../lib/cn";
import "./ui.css";

interface DialogProps {
  /** Called on Esc. Omit for a dialog the user cannot dismiss. */
  onClose?: () => void;
  /** Id of the heading inside. */
  labelledBy: string;
  className?: string;
  children: React.ReactNode;
  "data-testid"?: string;
}

/**
 * A modal on the native `dialog` element (focus trap, inert page, Esc). Mount it to open it, unmount to close.
 * Mark the control that should take focus with `data-autofocus`.
 */
export function Dialog({ onClose, labelledBy, className, children, ...props }: DialogProps) {
  const ref = React.useRef<HTMLDialogElement>(null);
  React.useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const before = document.activeElement;
    // jsdom has no `showModal`; the attribute is enough there.
    if (!el.open) {
      if (typeof el.showModal === "function") el.showModal();
      else el.setAttribute("open", "");
    }
    el.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      if (typeof el.close === "function") el.close();
      if (before instanceof HTMLElement) before.focus();
    };
  }, []);
  return (
    <dialog
      ref={ref}
      className={cn("field field-dialog pl-dialog", className)}
      aria-labelledby={labelledBy}
      onCancel={(e) => {
        e.preventDefault();
        onClose?.();
      }}
      {...props}
    >
      {children}
    </dialog>
  );
}
