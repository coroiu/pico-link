import { Dialog } from "../components/ui/Dialog";

/** Over the last-known page, which stays as it was; the page reconnects by itself. Not dismissible. */
export function UnpluggedDialog() {
  return (
    <Dialog labelledBy="unplugged-title" data-testid="unplugged-overlay">
      <h2 id="unplugged-title" className="field-section mb-2">
        Pico Link was unplugged
      </h2>
      <p className="field-text">Plug it back in and this page reconnects by itself. Unsaved sound profile edits stay here until then.</p>
      <div className="field-track mt-3.5" aria-hidden="true">
        <div className="field-fill field-fill--indeterminate" />
      </div>
    </Dialog>
  );
}
