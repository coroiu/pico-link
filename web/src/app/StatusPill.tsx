import { soundFlowing, micLive, type HomeSnapshot } from "../proto/telemetry";

/** Who is connected, in which codec, how fast: on every page except Home, and the way back to it. */
export function StatusPill({ text, controllerDown, onClick }: { text: HomeSnapshot; controllerDown: boolean; onClick: () => void }) {
  const linked = !controllerDown && text.linkConnected;
  const voice = linked && text.voice?.state === "on";
  const mic = linked && micLive(text.voice);
  const name = controllerDown ? "Bluetooth is off" : linked ? text.deviceName : "Not connected";
  const codec = !linked ? "" : voice ? "Voice" : text.codecWord || "–";
  const kbps = linked && !voice && soundFlowing(text) && text.kbps > 0 ? String(text.kbps) : "";
  return (
    <button type="button" className="pl-pill" onClick={onClick} aria-label={`Now: ${name}${mic ? ", microphone live" : ""}. Open Home`} data-testid="status-pill">
      <span className={`field-dot ${linked ? "field-dot--on" : ""}`} />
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
