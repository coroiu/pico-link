import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/Dialog";
import { DEVICES_COPY as C } from "./devicesCopy";

interface SearchWarnDialogProps {
  /** The headphones that will go quiet, when the page knows their name. */
  name: string;
  onCancel: () => void;
  onConfirm: () => void;
}

/** Searching stops the audio for the whole inquiry, so it asks first while something is playing. */
export function SearchWarnDialog({ name, onCancel, onConfirm }: SearchWarnDialogProps) {
  return (
    <Dialog onClose={onCancel} labelledBy="search-warn-title">
      <h2 id="search-warn-title" className="field-card-title mb-2">
        {C.searchWarnTitle}
      </h2>
      <p className="field-text mb-4">Sound to {name || "your headphones"} stops while Pico Link searches, for up to 30 seconds, then comes back.</p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" data-autofocus onClick={onCancel}>
          Cancel
        </Button>
        <Button onClick={onConfirm}>{C.searchAnyway}</Button>
      </div>
    </Dialog>
  );
}
