import * as React from "react";
import type { Session } from "../session/session";

/**
 * Shown over Bluetooth while the dongle has slowed the link for audio (hello bit 3, debounced by the transport).
 * Not dismissible: it goes away by itself once the link speeds up again.
 */
export function BleSlowBanner() {
  return (
    <div role="status" className="field field-alert field-alert--warn field-home-down mb-5 flex items-center gap-3" data-testid="ble-slow-banner">
      <h2 className="field-alert-message field-home-down-title field-slow-banner-title">The page is slower while music plays.</h2>
    </div>
  );
}

const NEVER = { getSnapshot: () => false, subscribe: () => () => undefined };

/** Whether the session's link is slowed for audio. False for a cable session or no session. */
export function useLinkSlowed(session: Session | null | undefined): boolean {
  const store = (session?.transport.kind === "ble" ? session.transport.slowedForAudio : undefined) ?? NEVER;
  return React.useSyncExternalStore(store.subscribe, store.getSnapshot);
}
