import { Button } from "../../components/ui/button";
import type { LibraryDevice } from "../../proto/library";
import { CODECS } from "../../proto/ops";
import { DEVICES_COPY } from "./devicesCopy";

interface CodecButtonsProps {
  device: LibraryDevice;
  disabled: boolean;
  onPick: (codecId: number) => void;
}

/** One headphone's codec choice, the same list the dongle's picker shows. */
export function CodecButtons({ device, disabled, onPick }: CodecButtonsProps) {
  const pin = device.codecPin ?? 0;
  // A pin the headphones no longer offer stays visible, but cannot be picked.
  const offered = (id: number) => ((device.codecs ?? 0) & (1 << id)) !== 0;
  const options = [{ id: 0, name: DEVICES_COPY.codecAutomatic as string }, ...CODECS.filter((c) => offered(c.id) || c.id === pin)];
  return (
    <div className="flex flex-wrap gap-2" role="group" aria-label={`Codec for ${device.name || device.addr}`}>
      {options.map((o) => (
        <Button key={o.id} size="sm" variant={o.id === pin ? "default" : "outline"} aria-pressed={o.id === pin} disabled={disabled || (o.id !== 0 && !offered(o.id))} onClick={() => onPick(o.id)}>
          {o.name}
        </Button>
      ))}
    </div>
  );
}
