import * as React from "react";
import type { BackupController } from "../../session/backupController";
import type { LibraryController } from "../../session/library";
import { BackupCard } from "./BackupCard";
import { ScreenCard } from "./ScreenCard";
import { CodecCard } from "./CodecCard";
import { RestoreCard } from "./RestoreCard";
import { COPY } from "./backupCopy";
import { createStore, useStore } from "../../session/store";
import type { FirmwareManifest } from "../../update/sources";
import type { UpdateController } from "../../session/updateController";
import { UpdateCard } from "./UpdateCard";
import { ControllerCard } from "./ControllerCard";
import type { EspController } from "../../session/espController";
import { isWebUsbSupported } from "../../transport/webusb";
import { Button } from "../../components/ui/button";

const NO_MANIFEST = createStore<FirmwareManifest | null>(null);

interface SettingsTabProps {
  controller: BackupController;
  library: LibraryController;
  /** Live: the effect editor is open on the dongle (telemetry). */
  editorOpen: boolean;
  onGoEffects: () => void;
  /** Firmware update flow (bead pico-link-zj1c.1); omitted in tests that do not cover it. */
  update?: UpdateController;
  /** GET_INFO version of the connected board. */
  firmwareVersion?: string;
  /** Read-only ESP32 controller check (bead pico-link-zj1c.17); shown only when the board offers it. */
  esp?: EspController;
  /** Opens the update wizard (bead pico-link-hzhp.5). The Software card that replaces this button is W5. */
  onOpenWizard?: () => void;
  /** A newer release exists for the connected board. */
  updateAvailable?: boolean;
}

function UpdateEntry({ onOpen, updateAvailable, release }: { onOpen: () => void; updateAvailable?: boolean; release: string | null }) {
  return (
    <section className="rounded-md border border-border bg-card p-4" data-testid="update-entry" aria-labelledby="update-entry-title">
      <h3 id="update-entry-title" className="mb-2 text-base font-semibold">
        Software update
      </h3>
      <p className="mb-3 text-sm leading-[1.55] text-muted-foreground">
        {updateAvailable && release ? `${release} is available. ` : release ? `Latest release: ${release}. ` : ""}
        Updates the main firmware and the Bluetooth chip, step by step. Pairings, presets and settings are kept.
      </p>
      <Button onClick={onOpen} data-testid="open-wizard">
        {updateAvailable ? "Update..." : "Check for updates"}
      </Button>
    </section>
  );
}

/** The Settings view (UX spec sec 1-3): the dongle's screen, then Backup and restore. */
export function SettingsTab({ controller, library, editorOpen, onGoEffects, update, firmwareVersion, esp, onOpenWizard, updateAvailable }: SettingsTabProps) {
  const [lib, setLib] = React.useState(library.store.getSnapshot());
  React.useEffect(() => library.store.subscribe(() => setLib(library.store.getSnapshot())), [library]);
  const flow = useStore(controller.flow);
  const latest = useStore(update?.latest ?? NO_MANIFEST);
  const release = latest && Object.keys(latest.boards).length > 0 ? latest.release : null;

  // Resume an apply that is still running (reload / reconnect), spec 5.10.
  React.useEffect(() => {
    void controller.resume();
  }, [controller]);

  if (!controller.available()) {
    return (
      <div className="mx-auto mt-16 max-w-[520px] text-center text-muted-foreground" data-testid="backup-firmware-gate">
        <h2 className="mb-2 text-xl text-foreground">{COPY.gateTitle}</h2>
        <p>{COPY.gateBody}</p>
        {update ? (
          <div className="mt-6 flex flex-col gap-4 text-left">
            {onOpenWizard ? <UpdateEntry onOpen={onOpenWizard} updateAvailable={updateAvailable} release={release} /> : null}
            <UpdateCard controller={update} supported={isWebUsbSupported()} installedVersion={firmwareVersion} />
          </div>
        ) : null}
      </div>
    );
  }

  const snap = lib.snapshot;
  const loading = !snap || !snap.presetsReady;
  const effects = snap?.effects ?? [];
  const devices = snap?.devices ?? [];
  const wide = flow.kind !== "idle" && flow.kind !== "fileError" && flow.kind !== "checking";

  return (
    <div data-testid="settings-tab">
      <h1 className="mb-4 text-[22px] font-semibold">{COPY.settingsTitle}</h1>
      {library.brightnessAvailable() && snap?.brightness !== undefined ? (
        <div className="mb-4">
          <ScreenCard library={library} brightness={snap.brightness} />
        </div>
      ) : null}
      {library.deviceCodecAvailable() && devices.some((d) => d.codecs || d.codecPin) ? (
        <div className="mb-4">
          <CodecCard library={library} devices={devices} />
        </div>
      ) : null}
      <h2 className="mb-3 text-lg font-semibold">{COPY.sectionTitle}</h2>
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <div className={wide ? "order-2" : "order-1"}>
          <BackupCard controller={controller} effectCount={effects.length} deviceCount={devices.length} loading={loading} />
        </div>
        <div className={wide ? "order-1 lg:col-span-2" : "order-2"}>
          <RestoreCard
            controller={controller}
            libraryEffectNames={effects.map((e) => e.preset.name)}
            boardEmpty={effects.length === 0 && devices.length === 0}
            editorOpen={editorOpen}
            loading={loading}
            maxEffects={snap?.maxEffects ?? 8}
            maxDevices={snap?.maxDevices ?? 8}
            onGoEffects={onGoEffects}
          />
        </div>
      </div>
      {onOpenWizard ? (
        <div className="mt-4">
          <UpdateEntry onOpen={onOpenWizard} updateAvailable={updateAvailable} release={release} />
        </div>
      ) : null}
      <details className="mt-4 rounded-md border border-border bg-card" data-testid="settings-advanced">
        <summary className="cursor-pointer px-4 py-3 text-base font-semibold">Advanced</summary>
        <div className="flex flex-col gap-4 p-4 pt-1">
          {update ? <UpdateCard controller={update} supported={isWebUsbSupported()} installedVersion={firmwareVersion} packaged={onOpenWizard !== undefined} /> : null}
          {esp ? <ControllerCard controller={esp} supported={isWebUsbSupported()} /> : null}
        </div>
      </details>
    </div>
  );
}
