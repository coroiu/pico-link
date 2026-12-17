// What the board's light is doing, as the page can infer it (mirrors the base patterns of the firmware's
// status_led_logic.h). Used by the board illustration and by anything that explains the light in words.
export type LedPattern = "off" | "solid" | "slow" | "fast" | "idle" | "voice" | "phone";
// "phone": two quick flashes a second while a phone is asking to pair (headless boards; the page does not infer it, the legend shows it).

export interface LedInputs {
  /** The page has a session with the board. */
  connected: boolean;
  /** A search or a connection attempt is running. */
  busy: boolean;
  /** Headphones are connected. */
  linked: boolean;
  voiceOn: boolean;
  /** Audio is being sent (muted counts). */
  streaming: boolean;
}

export function boardLedPattern({ connected, busy, linked, voiceOn, streaming }: LedInputs): LedPattern {
  if (!connected) return "off";
  if (busy) return "fast";
  if (!linked) return "slow";
  if (voiceOn) return "voice";
  return streaming ? "solid" : "idle";
}
