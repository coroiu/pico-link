import * as React from "react";
import { boardLedPattern, type LedPattern } from "../components/boardLed";
import { soundFlowing, type HomeSnapshot } from "../proto/telemetry";
import type { RadioController } from "../session/radio";
import { createStore, useStore } from "../session/store";
import type { RadioState } from "../session/radio";

export function useBoardLed(text: HomeSnapshot, radio: RadioController | null, connected: boolean): LedPattern {
  const none = React.useMemo(() => createStore<RadioState | null>(null), []);
  const state = useStore<RadioState | null>(radio?.store ?? none);
  return boardLedPattern({
    connected,
    busy: !!state && (state.scanPending || state.snapshot.discovering || state.snapshot.connecting),
    linked: text.linkConnected,
    voiceOn: text.voice?.state === "on",
    streaming: soundFlowing(text),
  });
}
