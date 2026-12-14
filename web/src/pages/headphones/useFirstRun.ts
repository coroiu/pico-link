import * as React from "react";
import type { LibraryController } from "../../session/library";
import type { RadioController } from "../../session/radio";

/**
 * Calls `start` when a freshly connected dongle has no saved headphones, which opens `PairingFlow` with `firstRun`.
 *
 * The paired list only arrives once Bluetooth is up (the sound profiles come earlier), so nothing is decided while
 * `bluetoothUp` is false or the dongle has not reported its store as loaded. Decided once per page load: a skip, or
 * forgetting the last pair later, does not bring setup back after a reconnect.
 */
export function useFirstRun(library: LibraryController | null, radio: RadioController | null, bluetoothUp: boolean, start: () => void): void {
  const decided = React.useRef(false);
  React.useEffect(() => {
    if (!library || !radio || !bluetoothUp || decided.current) return;
    let cancelled = false;
    let reading = false;
    const decide = async () => {
      const { phase, snapshot } = radio.store.getSnapshot();
      if (reading || decided.current || phase !== "ready" || !snapshot.storeReady) return;
      reading = true;
      // The library on hand may predate the paired list; read it again now that the store is loaded.
      await library.refreshLibrary();
      reading = false;
      const read = library.store.getSnapshot();
      if (cancelled || decided.current || read.phase !== "ready" || !read.snapshot?.presetsReady) return;
      decided.current = true;
      if (read.snapshot.devices.length === 0) start();
    };
    const listen = () => void decide();
    const unsubscribeRadio = radio.store.subscribe(listen);
    // A failed or too-early read is retried when the library next changes.
    const unsubscribeLibrary = library.store.subscribe(listen);
    listen();
    return () => {
      cancelled = true;
      unsubscribeRadio();
      unsubscribeLibrary();
    };
  }, [library, radio, bluetoothUp, start]);
}
