import { useApp } from "../../app/appContext";
import { PageHead } from "../../components/ui/PageHead";
import "./headphones.css";

/**
 * The focused pairing flow (design sec 2: prepare, search, four steps, done). Reached through `openPairing()`, or with
 * `firstRun` (no navigation around it) when `useFirstRun` starts it. Placeholder until the Headphones bead: nothing
 * opens it yet.
 */
export function PairingFlow({ firstRun = false }: { firstRun?: boolean }) {
  const { closeFlow } = useApp();
  return (
    <div className="field" data-testid="pairing-flow" data-first-run={firstRun}>
      <PageHead title="Pair headphones" />
      <button type="button" className="field-btn field-btn--secondary" onClick={closeFlow}>
        Close
      </button>
    </div>
  );
}
