import * as React from "react";
import { Icon } from "../../components/Icon";
import { Button } from "../../components/ui/button";
import { Segmented } from "../../components/ui/Segmented";
import type { LibraryDevice, LibraryEffect } from "../../proto/library";
import { CODECS } from "../../proto/ops";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { LibraryController, OpOutcome } from "../../session/library";
import type { RadioController, RadioOpOutcome } from "../../session/radio";
import { BatteryGlyph } from "../home/BatteryGlyph";
import { DEVICES_COPY as C } from "./devicesCopy";
import type { radioGates } from "./devicesCopy";
import type { RunOp } from "./useRadioRun";

const LDAC_ID = CODECS.find((c) => c.name === "LDAC")!.id;

const QUALITIES = [
  { value: 4, label: "Adaptive", kbps: [] as number[] },
  { value: 1, label: "990", kbps: [990, 909] },
  { value: 2, label: "660", kbps: [660, 606] },
  { value: 3, label: "330", kbps: [330, 303] },
];

/** The quality the live stream shows, when this device is the one streaming LDAC. */
function liveQuality(connected: boolean, text: HomeSnapshot): number | null {
  if (!connected || text.codecWord !== "LDAC") return null;
  if (text.kbpsAdaptive) return 4;
  return text.kbpsIsLive ? (QUALITIES.find((q) => q.kbps.includes(text.kbps))?.value ?? null) : null;
}

const asRadioOutcome = (o: OpOutcome): RadioOpOutcome => (o.kind === "done" ? { kind: "done", word: 0 } : o.kind === "rejected" || o.kind === "timeout" || o.kind === "unavailable" || o.kind === "tryLater" ? o : { kind: "failed" });

interface HeadphoneRowProps {
  device: LibraryDevice;
  effects: LibraryEffect[];
  radio: RadioController;
  library: LibraryController;
  /** Live telemetry: the connected headphones' codec, bitrate and battery. */
  text: HomeSnapshot;
  /** USB audio offers Hi-res (modes mask bit 3): the only time the Max sample rate row means anything. */
  hiresOffered: boolean;
  attempting: boolean;
  gates: ReturnType<typeof radioGates>;
  chipDown: boolean;
  pending: boolean;
  run: RunOp;
  /** `run`, plus the "Saved" toast. */
  save: RunOp;
  expanded: boolean;
  onToggle: () => void;
  onForget: () => void;
}

function statusLine(device: LibraryDevice, text: HomeSnapshot, attempting: boolean): React.ReactNode {
  if (attempting) return "Connecting...";
  if (device.connected) {
    const live = text.voice?.state === "on" ? "Voice" : text.codecWord ? `${text.codecWord}${text.kbps > 0 ? ` ${text.kbps} kbps` : ""}` : "";
    return (
      <>
        <span className="field-dot me-1.5" data-on="" />
        Connected{live ? ` · ${live}` : ""}
      </>
    );
  }
  const offered = CODECS.filter((c) => (device.codecs ?? 0) & (1 << c.id)).map((c) => c.name);
  return offered.length ? `Saved · ${offered.join(", ")}` : "Saved";
}

/** One saved pair: its state and connect button, and (opened) how it behaves. */
export function HeadphoneRow({ device: d, effects, radio, library, text, hiresOffered, attempting, gates, chipDown, pending, run, save, expanded, onToggle, onForget }: HeadphoneRowProps) {
  const id = React.useId();
  const [sessionPick, setSessionPick] = React.useState<number | null>(null);
  const name = d.name || d.addr;
  const codecs = d.codecs ?? 0;
  const pin = d.codecPin ?? 0;
  const offered = (codecId: number) => (codecs & (1 << codecId)) !== 0;
  const showCodec = library.deviceCodecAvailable() && (codecs !== 0 || pin !== 0);
  const showQuality = offered(LDAC_ID) && (pin === 0 || pin === LDAC_ID);
  // `0` is "never chosen", which the dongle plays (and checks) as 990.
  const reported = d.ldacQuality === undefined ? null : d.ldacQuality || 1;
  // A pick made here shows until the dongle's saved value moves (it can lag behind the op).
  React.useEffect(() => setSessionPick(null), [reported]);
  const quality = sessionPick ?? reported ?? liveQuality(d.connected, text);

  // Only headphones LDAC has been negotiated with (caps bit0) have a known ceiling; 96 kHz is caps bit1.
  const caps = d.ldacCaps ?? 0;
  const maxRate = hiresOffered && (caps & 1) !== 0 ? ((caps & 2) !== 0 ? C.rate96 : C.rate48) : null;

  const pickQuality = (value: number) =>
    void save(async () => {
      const outcome = await radio.setDeviceQuality(d.addr, value);
      if (outcome.kind === "done") {
        setSessionPick(value);
        await library.refreshLibrary();
      }
      return outcome;
    });
  const pickCodec = (codecId: number) =>
    void save(async () => {
      const outcome = await library.setDeviceCodec(d.addr, codecId);
      await radio.refreshRadio();
      return asRadioOutcome(outcome);
    });
  const pickProfile = (effectId: number) => void save(async () => asRadioOutcome(await library.assign(d.addr, effectId)));

  return (
    <li className="pl-hp" data-current={d.connected ? "" : undefined} data-testid={`paired-${d.addr}`}>
      <div className="pl-hp-head">
        <span className="pl-hp-ico">
          <Icon name="headphones" />
        </span>
        <div className="pl-hp-who">
          <div className="flex items-center gap-2.5">
            <b className="field-sc-name truncate">{name}</b>
            {d.connected ? <BatteryGlyph percent={text.extras?.batteryPercent ?? null} compact /> : null}
          </div>
          <div className="field-hint" aria-live="polite">
            {statusLine(d, text, attempting)}
          </div>
        </div>
        {d.connected ? (
          <Button size="sm" variant="outline" className="pl-hp-act" disabled={pending || gates.disconnectBlocked} aria-label={`Disconnect ${name}`} onClick={() => void run(() => radio.disconnect(d.addr))}>
            Disconnect
          </Button>
        ) : (
          <Button size="sm" variant="outline" className="pl-hp-act" disabled={pending || gates.connectBlocked || attempting || chipDown} aria-label={`Connect ${name}`} onClick={() => void run(() => radio.connect(d.addr))}>
            Connect
          </Button>
        )}
        <Button size="sm" variant="outline" className="pl-hp-exp" aria-expanded={expanded} aria-label={`Settings for ${name}`} onClick={onToggle}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
            <path d={expanded ? "M6 15l6-6 6 6" : "M6 9l6 6 6-6"} />
          </svg>
        </Button>
      </div>
      {expanded ? (
        <div className="pl-hp-body">
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            {showCodec ? (
              <div className="min-w-0">
                <label className="field-card-title mb-1 block" htmlFor={`${id}-codec`}>
                  Codec
                </label>
                <select id={`${id}-codec`} className="field-input w-full" value={pin} disabled={pending} onChange={(e) => pickCodec(Number(e.target.value))}>
                  <option value={0}>Automatic</option>
                  {CODECS.filter((c) => offered(c.id) || c.id === pin).map((c) => (
                    <option key={c.id} value={c.id} disabled={!offered(c.id)}>
                      {c.name}
                    </option>
                  ))}
                </select>
                <p className="field-hint mt-1.5">
                  Automatic picks the best one these headphones offer{d.connected && text.codecWord ? `, now ${text.codecWord}` : ""}. A change reconnects them.
                </p>
              </div>
            ) : null}
            <div className="min-w-0">
              <label className="field-card-title mb-1 block" htmlFor={`${id}-fx`}>
                Sound profile
              </label>
              <select id={`${id}-fx`} className="field-input w-full" value={d.presetId} disabled={pending} onChange={(e) => pickProfile(Number(e.target.value))}>
                <option value={0}>None (flat)</option>
                {effects.map((e) => (
                  <option key={e.id} value={e.id}>
                    {e.preset.name}
                  </option>
                ))}
                {d.presetId !== 0 && !effects.some((e) => e.id === d.presetId) ? <option value={d.presetId}>Unknown profile</option> : null}
              </select>
              <p className="field-hint mt-1.5">Applied whenever these headphones connect.</p>
            </div>
          </div>
          {maxRate ? (
            <p className="field-text" data-testid={`max-rate-${d.addr}`}>
              <span className="field-card-title">{C.maxSampleRate}</span> {maxRate}
            </p>
          ) : null}
          {showQuality ? (
            <div>
              <p className="field-card-title mb-1">LDAC quality</p>
              <Segmented label={`LDAC quality for ${name}`} options={QUALITIES} value={quality} onChange={pickQuality} disabled={pending} />
              <p className="field-hint mt-1.5">kbps. {reported === null ? C.unknownQuality : C.appliesAtOnce}</p>
            </div>
          ) : null}
          <div className="flex justify-end">
            <Button size="sm" variant="ghost" className="pl-btn--danger" disabled={pending || attempting} aria-label={`Forget ${name}`} onClick={onForget}>
              Forget...
            </Button>
          </div>
        </div>
      ) : null}
    </li>
  );
}
