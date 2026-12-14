import * as React from "react";

export const ToastContext = React.createContext<(message: string) => void>(() => undefined);

/** Confirms a setting that applied at once: `toast("Saved on the dongle")`. */
export const useToast = (): ((message: string) => void) => React.useContext(ToastContext);
