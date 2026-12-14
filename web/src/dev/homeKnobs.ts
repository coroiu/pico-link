// Dev-only (`import.meta.env.DEV`): `?fake=1&home=<knob>[,<knob>...]` bends the golden fake snapshot into Home states
// no other fake reaches, so each can be screenshot headlessly (bead pico-link-d5fv). Knobs:
//   nolink       no headphones connected (NOT CONNECTED / Pair headphones)
//   idle         linked, nothing streaming ("Nothing playing")
//   aptx         the link runs aptX HD (no live rate) instead of LDAC
//   mute         muted by the computer          mutehp   muted on the headphones
//   vol0         volume at 0, not muted
//   faults       one live audible fault, one live concealed, one recent concealed (ages fixed: 4 s, 6 s, 50 s)
//   chipdown     the Bluetooth controller chip is not responding (Repair alert)
// CompanionApp reaches this file only through a dynamic import behind `import.meta.env.DEV`, so it is not in the shipped bundle.
import type { HomeSnapshot } from "../proto/telemetry";

export const HOME_KNOBS = ["nolink", "idle", "aptx", "mute", "mutehp", "vol0", "faults", "chipdown"] as const;
export type HomeKnob = (typeof HOME_KNOBS)[number];

export function parseHomeKnobs(value: string | null): HomeKnob[] {
  return (value ?? "").split(",").filter((k): k is HomeKnob => (HOME_KNOBS as readonly string[]).includes(k));
}

export function applyHomeKnobs(snapshot: HomeSnapshot, knobs: readonly HomeKnob[]): HomeSnapshot {
  const has = (k: HomeKnob) => knobs.includes(k);
  const s: HomeSnapshot = { ...snapshot, faults: { ...snapshot.faults } };
  if (has("nolink")) {
    s.linkConnected = false;
    s.levelPresent = false;
    s.kbpsIsLive = false;
    s.volumePresent = false;
    s.deviceName = "";
    s.voice = undefined;
  }
  if (has("aptx")) {
    s.codecWord = "aptX HD";
    s.kbps = 576;
    s.kbpsIsLive = false;
    s.kbpsAdaptive = false;
  }
  if (has("idle")) {
    s.kbpsIsLive = false;
    s.levelPresent = false;
  }
  if (has("mute") || has("mutehp")) {
    s.volumeMuted = true;
    s.volumeSource = has("mutehp") ? "sink" : "host";
  }
  if (has("vol0")) s.volumeLevel = 0;
  if (has("faults")) {
    // The page has been open a few seconds; shift the device clock so ages up to a minute are representable (uint32 on the wire).
    s.uptimeMs += 200_000;
    s.receivedMs += 200_000;
    const at = (ago: number) => s.uptimeMs - ago;
    s.faults.buf_starved = { count: 3, firstSeenMs: at(9000), lastSeenMs: at(4000), value: { kind: "millis", value: 12 } };
    s.faults.air_congested = { count: 1, firstSeenMs: at(6000), lastSeenMs: at(6000), value: { kind: "ratio", value: 90 } };
    s.faults.enc_resync = { count: 2, firstSeenMs: at(52000), lastSeenMs: at(50000), value: { kind: "count", value: 2 } };
  }
  if (has("chipdown") && s.extras) s.extras = { ...s.extras, controllerUnresponsive: true };
  return s;
}
