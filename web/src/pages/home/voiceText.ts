// The microphone row's wording (`.planning/design/2026-12-07-hd-voice-ux.md`
// section 7).
import type { VoiceStatus } from "../../proto/telemetry";

/** Same words the device's hero shows (`VoiceCodec::quality_line`). */
export function voiceQualityLine(codec: "mSBC" | "CVSD"): string {
  return codec === "CVSD" ? "Voice 8 kHz" : "Voice 16 kHz";
}

export function voiceCaption(voice: VoiceStatus): { text: string; warn: boolean } {
  switch (voice.state) {
    case "off":
      return { text: "Turn on for calls. Music drops to mono, lower quality, while on.", warn: false };
    case "starting":
      return { text: "Starting mic...", warn: false };
    case "on":
      return { text: "Mic is live. Music plays in mono at lower quality.", warn: false };
    case "stopping":
      return { text: "Back to music...", warn: false };
    case "failed":
      return {
        text: voice.reason === "linkDropped" ? "Mic link dropped. Music is unaffected." : "Mic didn't start. This headset may not support it.",
        warn: true,
      };
  }
}
