import * as React from "react";
import { Segmented } from "../../components/ui/Segmented";
import { useToast } from "../../components/ui/toastContext";
import { ABR_FLOOR_OPTIONS, CUSHION_OPTIONS } from "../../proto/ops";
import type { LibraryController, OpOutcome } from "../../session/library";
import type { UsbModeController } from "../../session/usbMode";
import { createStore, useStore } from "../../session/store";
import { UsbModeCard } from "./UsbModeCard";
import { UsbHideCard } from "./UsbHideCard";
import type { DeviceInfo } from "../../proto/info";
import { DONGLE_COPY as D } from "./dongleCopy";

interface AudioCardProps {
  testId: string;
  title: string;
  help: string;
  options: readonly { id: number; name: string }[];
  /** The dongle's saved value. */
  value: number | null;
  save: (id: number) => Promise<OpOutcome>;
}

const NO_USB = createStore<{ available: boolean }>({ available: false });

/** One saved audio setting: a pick applies and saves at once. */
function AudioCard({ testId, title, help, options, value, save }: AudioCardProps) {
  const toast = useToast();
  const [pending, setPending] = React.useState<number | null>(null);
  const [failed, setFailed] = React.useState(false);

  const pick = async (id: number) => {
    setPending(id);
    setFailed(false);
    try {
      const ok = (await save(id)).kind === "done";
      setFailed(!ok);
      if (ok) toast(D.saved);
    } catch {
      setFailed(true);
    } finally {
      setPending(null);
    }
  };

  return (
    <section className="field field-card field-sc" data-testid={testId} aria-labelledby={`${testId}-title`}>
      <h3 id={`${testId}-title`} className="field-card-title mb-2">
        {title}
      </h3>
      {help ? <p className="field-text mb-3">{help}</p> : null}
      <Segmented label={title} options={options.map((o) => ({ value: o.id, label: o.name }))} value={pending ?? value} disabled={pending !== null} onChange={(id) => void pick(id)} />
      {failed ? (
        <p className="field-error mt-2" role="alert">
          {D.failed}
        </p>
      ) : null}
    </section>
  );
}

/** Buffer, the lowest Adaptive quality and the USB audio mode. Older firmware lacks the ops, so nothing is shown. */
export function AudioSection({ library, cushion, floor, usbMode, info }: { library: LibraryController; cushion: number | undefined; floor: number | undefined; usbMode?: UsbModeController; info?: DeviceInfo | null }) {
  const hasCushion = library.cushionPolicyAvailable() && cushion !== undefined;
  const hasFloor = library.abrFloorAvailable() && floor !== undefined;
  const usbAvailable = useStore(usbMode?.store ?? NO_USB).available;
  const hasUsb = usbMode !== undefined && usbAvailable;
  const hide = info?.usbHide;
  const hasHide = hide !== undefined && library.usbHideAvailable();
  if (!hasCushion && !hasFloor && !hasUsb && !hasHide) return null;
  return (
    <>
      <h2 className="field field-section mt-7 mb-3">{D.audioSection}</h2>
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        {hasCushion ? <AudioCard testId="buffer-card" title={D.bufferTitle} help={D.bufferHelp[cushion] ?? ""} options={CUSHION_OPTIONS} value={cushion} save={(id) => library.setCushionPolicy(id)} /> : null}
        {hasFloor ? <AudioCard testId="floor-card" title={D.floorTitle} help={D.floorHelp} options={ABR_FLOOR_OPTIONS} value={floor} save={(id) => library.setAbrFloor(id)} /> : null}
        {hasUsb ? <UsbModeCard controller={usbMode} /> : null}
        {hasHide ? <UsbHideCard library={library} hide={hide} /> : null}
      </div>
    </>
  );
}
