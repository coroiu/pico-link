/** Shown on Home and Effects while the device reports its Bluetooth controller chip as not responding (bead pico-link-ltvh). */
export function ControllerDownBanner({ onGoSettings }: { onGoSettings: () => void }) {
  return (
    <div role="alert" className="mx-auto mb-5 flex max-w-[640px] flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-card p-4" data-testid="controller-down-banner">
      <div>
        <h2 className="text-base font-medium">Bluetooth chip not responding</h2>
        <p className="text-sm text-muted-foreground">The device cannot bring Bluetooth up, so it cannot connect to headphones. Update the controller to fix it.</p>
      </div>
      <button type="button" className="rounded-md border border-border px-3 py-1.5 text-sm" onClick={onGoSettings}>
        Settings &gt; Bluetooth controller
      </button>
    </div>
  );
}
