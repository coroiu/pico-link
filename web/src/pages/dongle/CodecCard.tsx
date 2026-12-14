import * as React from "react";
import type { LibraryDevice } from "../../proto/library";
import type { LibraryController } from "../../session/library";
import { COPY } from "./backupCopy";
import { CodecButtons } from "../headphones/CodecButtons";

interface CodecCardProps {
  library: LibraryController;
  devices: LibraryDevice[];
}

/** Per-headphone codec choice (bead pico-link-2tc2.13). */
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
    <section className="field field-card field-sc" data-testid="codec-card" aria-labelledby="codec-card-title">
      <h3 id="codec-card-title" className="field-card-title mb-2">
        {COPY.codecTitle}
      </h3>
      <p className="field-text mb-3">{COPY.codecHelp}</p>
      {devices
        .filter((d) => d.codecs || d.codecPin)
        .map((d) => (
          <div key={d.addr} className="mt-3">
            <p className="field-text field-sc-name mb-1">{d.name || d.addr}</p>
            <CodecButtons device={d} disabled={pending} onPick={(codecId) => void pick(d.addr, codecId)} />
          </div>
        ))}
      {failed ? (
        <p className="field-error mt-2" role="alert">
          {COPY.codecFailed}
        </p>
      ) : null}
    </section>
  );
}
