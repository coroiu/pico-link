import { soundFlowing, micLive, type HomeSnapshot } from "../proto/telemetry";
import type { RadioActivity } from "./radioActivity";

/** Who is connected, in which codec, how fast: on every page except Home, and the way back to it. */
function activityLabel(activity: RadioActivity): string {
  if (activity.kind === "searching") return "Searching for headphones";
  if (activity.kind === "choosing") return "Pairing on the Pico Link";
  const verb = { connecting: "Connecting to", pairing: "Pairing with", switching: "Switching to" }[activity.mode];
  return `${verb} ${activity.name}`;
}

export function StatusPill({ text, controllerDown, activity, onClick }: { text: HomeSnapshot; controllerDown: boolean; activity?: RadioActivity; onClick: () => void }) {
  const busy = !controllerDown && activity ? activityLabel(activity) : "";
  const linked = !controllerDown && text.linkConnected;
  const voice = linked && text.voice?.state === "on";
  const mic = linked && micLive(text.voice);
  const name = controllerDown ? "Bluetooth is off" : busy || (linked ? text.deviceName : "Not connected");
  const codec = !linked || busy ? "" : voice ? "Voice" : text.codecWord || "–";
  const kbps = linked && !busy && !voice && soundFlowing(text) && text.kbps > 0 ? String(text.kbps) : "";
  return (
    <button type="button" className="pl-pill" onClick={onClick} aria-label={`Now: ${name}${mic ? ", microphone live" : ""}. Open Home`} data-testid="status-pill">
      <span className={`field-dot ${linked && !busy ? "field-dot--on" : ""}`} />
      <b>{name}</b>
      {codec ? (
        <span className="pl-pill-detail">
          {codec} {kbps}
        </span>
      ) : null}
      {mic ? (
        <span className="pl-pill-mic" data-testid="pill-mic">
          MIC
        </span>
      ) : null}
    </button>
  );
}
