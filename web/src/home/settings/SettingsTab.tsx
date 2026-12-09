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
import { PackageCard } from "./PackageCard";
import type { BoardContext, PackageController } from "../../session/packageController";
import type { EspController } from "../../session/espController";
import { isWebUsbSupported } from "../../transport/webusb";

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
  /** Whole-package "Update everything" (bead pico-link-zj1c.20); needs `update`. */
  pkg?: PackageController;
  pkgContext?: BoardContext;
}

/** The Settings view (UX spec sec 1-3): the dongle's screen, then Backup and restore. */
export function SettingsTab({ controller, library, editorOpen, onGoEffects, update, firmwareVersion, esp, pkg, pkgContext }: SettingsTabProps) {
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
          <div className="mt-6 text-left">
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
      {update && pkg && pkgContext ? (
        <div className="mt-4">
          <PackageCard controller={pkg} ctx={pkgContext} release={release} supported={isWebUsbSupported()} />
        </div>
      ) : null}
      {update ? (
        <div className="mt-4">
          <UpdateCard controller={update} supported={isWebUsbSupported()} installedVersion={firmwareVersion} packaged={pkg !== undefined && pkgContext !== undefined} />
        </div>
      ) : null}
      {esp ? (
        <div className="mt-4">
          <ControllerCard controller={esp} supported={isWebUsbSupported()} />
        </div>
      ) : null}
    </div>
  );
}
