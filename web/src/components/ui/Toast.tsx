import * as React from "react";
import { ToastContext } from "./toastContext";
import "./ui.css";

const SHOWN_MS = 2500;

/** Holds the one toast. The status region stays mounted so screen readers hear each message. */
export function ToastProvider({ children }: { children: React.ReactNode }) {
  const [toast, setToast] = React.useState<{ message: string; seq: number } | null>(null);
  const show = React.useCallback((message: string) => setToast((t) => ({ message, seq: (t?.seq ?? 0) + 1 })), []);
  React.useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => setToast(null), SHOWN_MS);
    return () => clearTimeout(timer);
  }, [toast]);
  return (
    <ToastContext.Provider value={show}>
      {children}
      <div className="field pl-toast-region" role="status">
        {toast ? (
          <div className="pl-toast" data-testid="toast">
            <span className="pl-badge pl-badge--ok" aria-hidden="true">
              ✓
            </span>
            <span>{toast.message}</span>
          </div>
        ) : null}
      </div>
    </ToastContext.Provider>
  );
}
