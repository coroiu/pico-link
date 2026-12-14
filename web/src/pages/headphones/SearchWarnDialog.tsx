import { Button } from "../../components/ui/button";
import { DEVICES_COPY as C } from "./devicesCopy";

interface SearchWarnDialogProps {
  onCancel: () => void;
  onConfirm: () => void;
}

/** Searching stops the audio for the whole inquiry, so it asks first while something is playing. */
export function SearchWarnDialog({ onCancel, onConfirm }: SearchWarnDialogProps) {
  return (
    <div
      className="field-scrim fixed inset-0 z-30 flex items-center justify-center p-4"
      role="dialog"
      aria-modal
      aria-labelledby="search-warn-title"
      onKeyDown={(e) => {
        if (e.key === "Escape") onCancel();
      }}
    >
      <div className="field-dialog w-full max-w-sm p-4">
        <h2 id="search-warn-title" className="field-card-title mb-2">
          {C.searchWarnTitle}
        </h2>
        <p className="field-text mb-4">{C.searchWarnBody}</p>
        <div className="flex justify-end gap-2">
          <Button variant="outline" autoFocus onClick={onCancel}>
            Cancel
          </Button>
          <Button onClick={onConfirm}>{C.searchAnyway}</Button>
        </div>
      </div>
    </div>
  );
}
