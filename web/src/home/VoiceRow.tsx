import * as React from "react";
import { micLive } from "../proto/telemetry";
import type { VoiceStatus } from "../proto/telemetry";
import { voiceCaption } from "./voiceText";

interface VoiceRowProps {
  voice: VoiceStatus;
  /** Resolves `false` if the dongle refused. Omitted: the row is read-only. */
  onSetVoice?: (on: boolean) => Promise<boolean>;
}

/**
 * `Microphone (HD voice)`: a switch over what the dongle reports. It holds no
 * on/off state of its own and sends only from a click, so nothing can turn
 * the microphone on by itself (reload, reconnect, a returning tab).
 */
export function VoiceRow({ voice, onSetVoice }: VoiceRowProps) {
  const [sending, setSending] = React.useState(false);
  // A refusal is about the last click only: it shows until the dongle's state moves on.
  const [refusedIn, setRefusedIn] = React.useState<VoiceStatus["state"] | null>(null);
  const refused = refusedIn === voice.state;
  const live = micLive(voice);
  const switching = voice.state === "starting" || voice.state === "stopping";
  const caption = refused ? { text: "The dongle didn't switch. Try again.", warn: true } : voiceCaption(voice);

  const onClick = () => {
    if (!onSetVoice) return;
    setSending(true);
    setRefusedIn(null);
    const clickedIn = voice.state;
    void onSetVoice(!live).then((ok) => {
      setSending(false);
      setRefusedIn(ok ? null : clickedIn);
    });
  };

  return (
    <div className="mt-3 max-w-[460px] rounded-lg border border-border bg-card px-3.5 py-2.5" data-testid="voice-row">
      <div className="flex items-center justify-between gap-3">
        <span className="text-[15px] font-semibold" id="voice-label">
          Microphone (HD voice)
        </span>
        <button
          type="button"
          role="switch"
          aria-checked={live}
          aria-labelledby="voice-label"
          aria-describedby="voice-caption"
          disabled={!onSetVoice || sending || switching}
          onClick={onClick}
          data-testid="voice-switch"
          className={`relative h-6 w-11 shrink-0 cursor-pointer rounded-full transition-colors disabled:cursor-default disabled:opacity-45 ${live ? "bg-destructive" : "bg-muted-foreground"}`}
        >
          <span className={`absolute top-0.5 left-0.5 h-5 w-5 rounded-full bg-card transition-transform ${live ? "translate-x-5" : ""}`} aria-hidden />
        </button>
      </div>
      <div className={`mt-1 min-h-[2.6em] text-[13px] leading-[1.3] ${caption.warn ? "text-warning" : "text-muted-foreground"}`} id="voice-caption" data-testid="voice-caption">
        {caption.text}
      </div>
    </div>
  );
}
