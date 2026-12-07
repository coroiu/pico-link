import { Button } from "../components/ui/button";
import type { UpdateController } from "../session/updateController";
import { useStore } from "../session/store";
import { UpdateCard } from "./settings/UpdateCard";

/** The firmware installer reached from the connect screens (pico-link-zj1c.6): needs no session. */
export function InstallScreen({ controller, supported, onBack }: { controller: UpdateController; supported: boolean; onBack: () => void }) {
  const kind = useStore(controller.state).kind;
  // Leaving mid-write would hide the progress of an update that keeps running.
  const busy = kind === "downloading" || kind === "restarting" || kind === "updating";
  return (
    <div className="mx-auto max-w-[720px]" data-testid="state-install">
      <Button variant="outline" className="mb-3" disabled={busy} onClick={onBack} data-testid="install-back">
        Back
      </Button>
      <UpdateCard controller={controller} supported={supported} standalone />
    </div>
  );
}
