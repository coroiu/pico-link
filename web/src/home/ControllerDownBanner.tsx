/** Shown on Home and Effects while the device reports its Bluetooth controller chip as not responding (bead pico-link-ltvh). */
export function ControllerDownBanner({ onRepair }: { onRepair: () => void }) {
  return (
    <div role="alert" className="field field-alert field-alert--warn field-home-down mx-auto mb-5 flex max-w-[920px] flex-wrap items-center justify-between gap-3" data-testid="controller-down-banner">
      <div>
        <h2 className="field-alert-message field-home-down-title">Bluetooth chip not responding</h2>
        <p className="field-text">The device cannot bring Bluetooth up, so it cannot connect to headphones. Update the controller to fix it.</p>
      </div>
      <button type="button" className="field-btn field-btn--secondary" onClick={onRepair}>
        Repair Bluetooth
      </button>
    </div>
  );
}
