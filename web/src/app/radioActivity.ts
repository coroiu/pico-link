// What the board's radio is busy with, for Home's hero and the status pill: searching, pairing, connecting or
// switching, whoever started it (this page, the dongle's screen or its button). All of it is `GET_RADIO`.
import * as React from "react";
import { soundFlowing, type HomeSnapshot } from "../proto/telemetry";
import type { RadioAttempt } from "../proto/radio";
import type { LibraryController, LibraryState } from "../session/library";
import type { RadioController, RadioState } from "../session/radio";
import { createStore, useStore } from "../session/store";

export type RadioActivity =
  | { kind: "searching"; by: "device" | "host" }
  /** The pairing screen is open on the dongle, not searching. */
  | { kind: "choosing" }
  | { kind: "attempt"; mode: "connecting" | "pairing" | "switching"; name: string; attempt: RadioAttempt };

export function radioActivity(radio: RadioState | null, library: LibraryState | null, text: HomeSnapshot): RadioActivity | undefined {
  if (!radio) return undefined;
  const { snapshot } = radio;
  const devices = library?.snapshot?.devices;
  const attempt = snapshot.attempt;
  if (attempt) {
    const saved = devices?.find((d) => d.addr === attempt.addr);
    const name = saved?.name || snapshot.scan.find((e) => e.addr === attempt.addr)?.name || "Headphones";
    // The first step of a switch drops the old pair; the name is already the new one.
    const mode = attempt.step === "disconnecting" ? "switching" : devices && !saved ? "pairing" : "connecting";
    return { kind: "attempt", mode, name, attempt };
  }
  // The dongle claims the scan (`scanOwner`) before the inquiry reports `discovering`, so either means searching.
  if (radio.scanPending || snapshot.discovering || snapshot.scanOwner !== "none") {
    return { kind: "searching", by: snapshot.scanOwner === "device" ? "device" : "host" };
  }
  // Music playing behind an open pairing screen is still the news.
  if (snapshot.deviceWizardOpen && !(text.linkConnected && soundFlowing(text))) return { kind: "choosing" };
  return undefined;
}

export function useRadioActivity(radio: RadioController | null, library: LibraryController | null, text: HomeSnapshot): RadioActivity | undefined {
  const none = React.useMemo(() => ({ radio: createStore<RadioState | null>(null), library: createStore<LibraryState | null>(null) }), []);
  const radioState = useStore<RadioState | null>(radio?.store ?? none.radio);
  const libraryState = useStore<LibraryState | null>(library?.store ?? none.library);
  return radioActivity(radio?.opsAvailable() ? radioState : null, libraryState, text);
}
