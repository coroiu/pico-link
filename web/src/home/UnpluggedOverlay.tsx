/** Mock's `#unplugged`: an overlay over Home (last-known content stays visible underneath), not a full-page replacement -- this page reconnects by itself once the device comes back. */
export function UnpluggedOverlay() {
  return (
    <div className="field field-scrim fixed inset-x-0 top-13 bottom-0 z-10 flex items-start justify-center pt-[14vh]" data-testid="unplugged-overlay">
      <div className="field-dialog max-w-[460px] p-6">
        <h2 className="field-section mb-2">Pico Link was unplugged</h2>
        <p className="field-text">Plug it back in and this page reconnects by itself. Unsaved effect edits stay here until then.</p>
      </div>
    </div>
  );
}
