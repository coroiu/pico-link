import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/Dialog";
import { DEVICES_COPY as C } from "./devicesCopy";

interface ForgetDialogProps {
  name: string;
  onCancel: () => void;
  onConfirm: () => void;
}

/** Forgetting removes the pairing, so it asks first; focus starts on Cancel. */
export function ForgetDialog({ name, onCancel, onConfirm }: ForgetDialogProps) {
  return (
    <Dialog onClose={onCancel} labelledBy="forget-title">
      <h2 id="forget-title" className="field-card-title mb-2 break-words">
        Forget {name}?
      </h2>
      <p className="field-text mb-4">{C.forgetBody}</p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" data-autofocus onClick={onCancel}>
          Cancel
        </Button>
        <Button variant="outline" className="pl-btn--danger" onClick={onConfirm}>
          Forget
        </Button>
      </div>
    </Dialog>
  );
}
