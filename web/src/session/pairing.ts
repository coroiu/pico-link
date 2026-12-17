// What the page's pairing dialog drives: the live stage and the four things a person can do in it. The Bluetooth session
// manager implements it; `?fake=1&pair=...` has a scripted one (`dev/fakePairing.ts`).
import type { Store } from "./store";
import type { PairView } from "../transport/approval";

export interface PairingController {
  /** The dialog's content; null when there is no dialog. */
  readonly view: Store<PairView | null>;
  /** "Ask to pair" / "Ask again": the dongle starts its hold and waits for a press or Allow. */
  ask(): void;
  /** "Cancel": withdraws a request that is waiting. */
  cancel(): void;
  /** "Close": gives up this connect and removes the dialog. */
  close(): void;
  /** "Connect again" after the dongle dropped the link. */
  reconnect(): void;
}
