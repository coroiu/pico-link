import * as React from "react";
import { Button } from "../../components/ui/button";
import type { LibraryDevice } from "../../proto/library";
import { CODECS } from "../../proto/ops";
import type { RadioSnapshot } from "../../proto/radio";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { LibraryController } from "../../session/library";
import type { RadioController } from "../../session/radio";
import { CodecButtons } from "../settings/CodecButtons";
import { ForgetDialog } from "./ForgetDialog";
import type { RunOp } from "./DevicesTab";
import { DEVICES_COPY as C } from "./devicesCopy";
import type { radioGates } from "./devicesCopy";

const LDAC_ID = CODECS.find((c) => c.name === "LDAC")!.id;

const QUALITIES = [
  { id: 1, label: "990", kbps: [990, 909] },
  { id: 2, label: "660", kbps: [660, 606] },
  { id: 3, label: "330", kbps: [330, 303] },
  { id: 4, label: "Adaptive", kbps: [] },
];

/** The quality the live stream shows, when this device is the one streaming LDAC. */
function liveQuality(connected: boolean, text: HomeSnapshot): number | undefined {
  if (!connected || text.codecWord !== "LDAC") return undefined;
  if (text.kbpsAdaptive) return 4;
  return text.kbpsIsLive ? QUALITIES.find((q) => q.kbps.includes(text.kbps))?.id : undefined;
}

interface PairedListProps {
  radio: RadioController;
  library: LibraryController;
  devices: LibraryDevice[];
  gates: ReturnType<typeof radioGates>;
  radioState: RadioSnapshot;
  text: HomeSnapshot;
  pending: boolean;
  run: RunOp;
}

/** The saved headphones: connect, disconnect, forget, and each one's codec and LDAC quality. */
export function PairedList({ radio, library, devices, gates, radioState, text, pending, run }: PairedListProps) {
  const [open, setOpen] = React.useState<string | null>(null);
  const [forgetting, setForgetting] = React.useState<string | null>(null);
  const [picked, setPicked] = React.useState<Record<string, number>>({});
  const forget = devices.find((d) => d.addr === forgetting);
  const sorted = [...devices].sort((a, b) => Number(b.connected) - Number(a.connected));

  const pickQuality = (addr: string, quality: number) =>
    run(async () => {
      const outcome = await radio.setDeviceQuality(addr, quality);
      if (outcome.kind === "done") setPicked((p) => ({ ...p, [addr]: quality }));
      return outcome;
    });

  return (
    <section className="field-card field-sc" data-testid="paired-card" aria-labelledby="paired-card-title">
      <div className="mb-1 flex items-baseline justify-between gap-3">
        <h2 id="paired-card-title" className="field-card-title">
          {C.savedTitle}
        </h2>
        <span className="field-hint">{devices.length} of 8</span>
      </div>
      {devices.length === 0 ? <p className="field-text mt-2">{C.noneSaved}</p> : null}
      <ul className="flex flex-col">
        {sorted.map((d) => {
          const name = d.name || d.addr;
          const codecs = d.codecs ?? 0;
          const pin = d.codecPin ?? 0;
          const showCodec = library.deviceCodecAvailable() && (codecs !== 0 || pin !== 0);
          const showQuality = (codecs & (1 << LDAC_ID)) !== 0 && (pin === 0 || pin === LDAC_ID);
          const quality = picked[d.addr] ?? liveQuality(d.connected, text);
          const expanded = open === d.addr;
          return (
            <li key={d.addr} className="field-dev-row" data-testid={`paired-${d.addr}`}>
              <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                <span className="field-dot shrink-0" data-on={d.connected ? "" : undefined} />
                <span className="min-w-0 flex-1 basis-32">
                  <span className="field-sc-name block truncate">{name}</span>
                  <span className="field-hint">{d.connected ? "Connected" : "Not connected"}</span>
                </span>
                <span className="flex flex-wrap gap-2">
                  {d.connected ? (
                    <Button size="sm" variant="outline" disabled={pending || gates.disconnectBlocked} aria-label={`Disconnect ${name}`} onClick={() => run(() => radio.disconnect(d.addr))}>
                      Disconnect
                    </Button>
                  ) : (
                    <Button size="sm" disabled={pending || gates.connectBlocked} aria-label={`Connect ${name}`} onClick={() => run(() => radio.connect(d.addr))}>
                      Connect
                    </Button>
                  )}
                  {showCodec || showQuality ? (
                    <Button size="sm" variant="outline" aria-expanded={expanded} aria-label={`Audio options for ${name}`} onClick={() => setOpen(expanded ? null : d.addr)}>
                      Audio
                    </Button>
                  ) : null}
                  <Button size="sm" variant="ghost" className="pl-btn--danger" disabled={pending || radioState.attempt?.addr === d.addr} aria-label={`Forget ${name}`} onClick={() => setForgetting(d.addr)}>
                    Forget
                  </Button>
                </span>
              </div>
              {expanded ? (
                <div className="mt-3 flex flex-col gap-3 ps-5">
                  {showCodec ? (
                    <div>
                      <p className="field-hint mb-1">Codec. Changing it reconnects connected headphones.</p>
                      <CodecButtons device={d} disabled={pending} onPick={(codecId) => run(async () => {
                        const outcome = await library.setDeviceCodec(d.addr, codecId);
                        await radio.refreshRadio();
                        return outcome.kind === "done" ? { kind: "done", word: 0 } : outcome.kind === "rejected" ? outcome : { kind: "failed" };
                      })} />
                    </div>
                  ) : null}
                  {showQuality ? (
                    <div>
                      <p className="field-hint mb-1">LDAC quality, kbps. {C.qualityHelp}</p>
                      <div className="flex flex-wrap gap-2" role="group" aria-label={`LDAC quality for ${name}`}>
                        {QUALITIES.map((q) => (
                          <Button key={q.id} size="sm" variant={q.id === quality ? "default" : "outline"} aria-pressed={q.id === quality} disabled={pending} onClick={() => pickQuality(d.addr, q.id)}>
                            {q.label}
                          </Button>
                        ))}
                      </div>
                    </div>
                  ) : null}
                </div>
              ) : null}
            </li>
          );
        })}
      </ul>
      {forget ? (
        <ForgetDialog
          name={forget.name || forget.addr}
          onCancel={() => setForgetting(null)}
          onConfirm={() => {
            setForgetting(null);
            run(() => radio.forget(forget.addr));
          }}
        />
      ) : null}
    </section>
  );
}
