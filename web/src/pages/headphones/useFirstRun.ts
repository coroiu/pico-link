import * as React from "react";
import type { LibraryController } from "../../session/library";

/**
 * Calls `start` when a freshly connected dongle has no saved headphones, which opens `PairingFlow` with `firstRun`.
 * Decided once per session, on the first library the dongle reports as loaded: forgetting the last pair later does not
 * take the page over.
 */
export function useFirstRun(library: LibraryController | null, start: () => void): void {
  React.useEffect(() => {
    if (!library) return;
    let decided = false;
    const decide = () => {
      const { phase, snapshot } = library.store.getSnapshot();
      // Before its store has loaded the dongle lists nothing, saved or not.
      if (decided || phase !== "ready" || !snapshot?.presetsReady) return;
      decided = true;
      if (snapshot.devices.length === 0) start();
    };
    const unsubscribe = library.store.subscribe(decide);
    decide();
    return () => {
      unsubscribe();
    };
  }, [library, start]);
}
