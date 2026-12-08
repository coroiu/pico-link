import * as React from "react";
import { Button } from "../../components/ui/button";
import type { LibraryDevice } from "../../proto/library";
import { CODECS } from "../../proto/ops";
import type { LibraryController } from "../../session/library";
import { COPY } from "./backupCopy";

interface CodecCardProps {
  library: LibraryController;
  devices: LibraryDevice[];
}

/** Per-headphone codec choice (bead pico-link-2tc2.13), the same list the dongle's picker shows. */
export function CodecCard({ library, devices }: CodecCardProps) {
  const [pending, setPending] = React.useState(false);
  const [failed, setFailed] = React.useState(false);

  const pick = async (addr: string, codecId: number) => {
    setPending(true);
    setFailed(false);
    try {
      setFailed((await library.setDeviceCodec(addr, codecId)).kind !== "done");
    } catch {
      setFailed(true);
    } finally {
      setPending(false);
    }
  };

  return (
    <section className="rounded-md border border-border bg-card p-4" data-testid="codec-card" aria-labelledby="codec-card-title">
      <h3 id="codec-card-title" className="mb-2 text-base font-semibold">
        {COPY.codecTitle}
      </h3>
      <p className="mb-3 text-sm text-muted-foreground">{COPY.codecHelp}</p>
      {devices
        .filter((d) => d.codecs || d.codecPin)
        .map((d) => {
          const pin = d.codecPin ?? 0;
          // A pin the headphones no longer offer stays visible, but cannot be picked.
          const offered = (id: number) => ((d.codecs ?? 0) & (1 << id)) !== 0;
          const options = [{ id: 0, name: COPY.codecAutomatic as string }, ...CODECS.filter((c) => offered(c.id) || c.id === pin)];
          return (
            <div key={d.addr} className="mt-3">
              <p className="mb-1 text-sm">{d.name || d.addr}</p>
              <div className="flex flex-wrap gap-2" role="group" aria-label={`Codec for ${d.name || d.addr}`}>
                {options.map((o) => (
                  <Button
                    key={o.id}
                    size="sm"
                    variant={o.id === pin ? "default" : "outline"}
                    aria-pressed={o.id === pin}
                    disabled={pending || (o.id !== 0 && !offered(o.id))}
                    onClick={() => void pick(d.addr, o.id)}
                  >
                    {o.name}
                  </Button>
                ))}
              </div>
            </div>
          );
        })}
      {failed ? (
        <p className="mt-2 text-sm text-destructive" role="alert">
          {COPY.codecFailed}
        </p>
      ) : null}
    </section>
  );
}
