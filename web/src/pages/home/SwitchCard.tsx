import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/Card";
import { Icon } from "../../components/Icon";
import type { LibraryDevice } from "../../proto/library";
import type { RadioController } from "../../session/radio";
import { opErrorText, type radioGates } from "../headphones/devicesCopy";
import { OpError, useOp } from "./useOp";

const SHOWN = 3;

interface SwitchCardProps {
  /** Saved pairs other than the one playing. */
  others: LibraryDevice[];
  /** How many pairs are saved at all. */
  saved: number;
  linked: boolean;
  radio: RadioController;
  gates: ReturnType<typeof radioGates>;
  onManage: () => void;
  onPair: () => void;
}

/** Another saved pair is one press away. */
export function SwitchCard({ others, saved, linked, radio, gates, onManage, onPair }: SwitchCardProps) {
  const { pending, error, run } = useOp();
  const connect = (addr: string) => run(async () => opErrorText(await radio.connect(addr)));

  return (
    <Card data-testid="switch-card" aria-labelledby="home-switch-title">
      <div className="pl-home-card-head flex items-center justify-between gap-3">
        <h2 id="home-switch-title" className="field-card-title">
          {linked ? "Switch headphones" : "Saved headphones"}
        </h2>
        <button type="button" className="pl-home-link" onClick={onManage}>
          Manage
        </button>
      </div>
      {others.length === 0 ? (
        <p className="field-text mt-2">{saved === 0 ? "None yet." : "No other headphones are saved."}</p>
      ) : (
        <ul className="mt-2.5 flex flex-col gap-1.5">
          {others.slice(0, SHOWN).map((d) => (
            <li key={d.addr} className="flex items-center gap-3">
              <span className="pl-home-device-icon">
                <Icon name="headphones" />
              </span>
              <span className="min-w-0 flex-1 truncate font-semibold">{d.name || d.addr}</span>
              <Button size="sm" variant="outline" disabled={pending || gates.connectBlocked} aria-label={`Connect ${d.name || d.addr}`} onClick={() => connect(d.addr)}>
                Connect
              </Button>
            </li>
          ))}
        </ul>
      )}
      <div className="mt-3">
        <Button variant={saved === 0 ? "default" : "outline"} disabled={gates.dongleOwns} onClick={onPair}>
          Pair new headphones
        </Button>
      </div>
      <OpError error={error} />
    </Card>
  );
}
