import { Button } from "../../components/ui/button";
import { DEVICES_COPY as C } from "./devicesCopy";

interface ForgetDialogProps {
  name: string;
  onCancel: () => void;
  onConfirm: () => void;
}

/** Forgetting removes the pairing, so it asks first; focus starts on Cancel. */
export function ForgetDialog({ name, onCancel, onConfirm }: ForgetDialogProps) {
  return (
    <div
      className="field-scrim fixed inset-0 z-30 flex items-center justify-center p-4"
      role="dialog"
      aria-modal
      aria-labelledby="forget-title"
      onKeyDown={(e) => {
        if (e.key === "Escape") onCancel();
      }}
    >
      <div className="field-dialog w-full max-w-sm p-4">
        <h2 id="forget-title" className="field-card-title mb-2 break-words">
          Forget {name}?
        </h2>
        <p className="field-text mb-4">{C.forgetBody}</p>
        <div className="flex justify-end gap-2">
          <Button variant="outline" autoFocus onClick={onCancel}>
            Cancel
          </Button>
          <Button variant="outline" className="pl-btn--danger" onClick={onConfirm}>
            Forget
          </Button>
        </div>
      </div>
    </div>
  );
}
