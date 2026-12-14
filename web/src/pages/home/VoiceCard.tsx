import * as React from "react";
import { Card } from "../../components/ui/Card";
import { Switch } from "../../components/ui/Switch";
import { micLive, type VoiceStatus } from "../../proto/telemetry";
import { voiceCaption } from "./voiceText";

interface VoiceCardProps {
  voice: VoiceStatus;
  /** Resolves `false` if the dongle refused. Omitted: the switch is read-only. */
  onSetVoice?: (on: boolean) => Promise<boolean>;
}

/**
 * The headset microphone: a switch over what the dongle reports. It holds no on/off state of its own and sends only
 * from a click, so nothing can turn the microphone on by itself (reload, reconnect, a returning tab).
 */
export function VoiceCard({ voice, onSetVoice }: VoiceCardProps) {
  const [sending, setSending] = React.useState(false);
  // A refusal is about the last click only: it shows until the dongle's state moves on.
  const [refusedIn, setRefusedIn] = React.useState<VoiceStatus["state"] | null>(null);
  const live = micLive(voice);
  const switching = voice.state === "starting" || voice.state === "stopping";
  const caption = refusedIn === voice.state ? { text: "The dongle didn't switch. Try again.", warn: true } : voiceCaption(voice);

  const toggle = () => {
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
    <Card data-testid="voice-card" aria-label="Headset microphone">
      <div className="flex items-center justify-between gap-3">
        <h2 className="field-card-title">Headset microphone</h2>
        <Switch label="Headset microphone" live checked={live} disabled={!onSetVoice || sending || switching} onChange={toggle} />
      </div>
      <p className={`mt-2 text-sm ${caption.warn ? "field-c-warn" : "field-text"}`} data-testid="voice-caption" role="status">
        {caption.text}
      </p>
    </Card>
  );
}
