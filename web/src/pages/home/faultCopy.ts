// The Connection card's words (`.planning/design/2026-12-14-web-redesign.md`): what happened and what to do, in
// plain language. The title is the fault's one name (`FAULT_NAMES`, the same on the device); the line under it
// shows the fault key id in monospace, for a bug report, not as a second name.
import type { FaultKey } from "../../proto/telemetry";
import { FAULT_NAMES } from "./faults";

export interface FaultWords {
  title: string;
  text: string;
}

export interface FaultContext {
  /** The codec is LDAC, so its quality can be changed. */
  ldac: boolean;
  adaptive: boolean;
}

export function faultWords(key: FaultKey, { ldac, adaptive }: FaultContext): FaultWords {
  switch (key) {
    case "buf_starved":
      return { title: FAULT_NAMES[key], text: "The computer delivered sound late, so you may have heard a skip. Usually a one-off when the computer is busy." };
    case "buf_overflow":
      return { title: FAULT_NAMES[key], text: `Sound arrived faster than it could be sent, so some was dropped. Keep the headphones close to the dongle${ldac && !adaptive ? ", or pick a lower quality" : ""}.` };
    case "usb_supply_low":
      return { title: FAULT_NAMES[key], text: "Sound is arriving from the computer more slowly than it should. Close heavy apps or try another USB port." };
    case "air_congested": {
      const step = ldac && adaptive ? " Quality steps down to keep the sound smooth." : "";
      const fix = ldac && !adaptive ? " Move the dongle away from Wi-Fi routers and USB 3 ports, or pick a lower quality." : " Move the dongle away from Wi-Fi routers and USB 3 ports.";
      return { title: FAULT_NAMES[key], text: `Other 2.4 GHz traffic is slowing the link.${step}${fix}` };
    }
    case "air_link_lost":
      return { title: FAULT_NAMES[key], text: "The link to the headphones was lost. Keep them in range of the dongle." };
    case "enc_resync":
      return { title: FAULT_NAMES[key], text: "Sound fell behind, so a little was skipped to catch up. Nothing to do unless it keeps happening." };
    case "mic_start_failed":
      return { title: FAULT_NAMES[key], text: "Music is unaffected. This headset may not support it." };
    case "mic_link_dropped":
      return { title: FAULT_NAMES[key], text: "The microphone link was lost. Music is unaffected." };
  }
}
