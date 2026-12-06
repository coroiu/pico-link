import * as React from "react";
import type { BackupController } from "../../session/backupController";
import type { LibraryController } from "../../session/library";
import { BackupCard } from "./BackupCard";
import { RestoreCard } from "./RestoreCard";
import { COPY } from "./backupCopy";
import { useStore } from "../../session/store";

interface SettingsTabProps {
  controller: BackupController;
  library: LibraryController;
  /** Live: the effect editor is open on the dongle (telemetry). */
  editorOpen: boolean;
  onGoEffects: () => void;
}

/** The Settings view (UX spec sec 1-3). Its only section today is Backup and restore. */
export function SettingsTab({ controller, library, editorOpen, onGoEffects }: SettingsTabProps) {
  const [lib, setLib] = React.useState(library.store.getSnapshot());
  React.useEffect(() => library.store.subscribe(() => setLib(library.store.getSnapshot())), [library]);
  const flow = useStore(controller.flow);

  // Resume an apply that is still running (reload / reconnect), spec 5.10.
  React.useEffect(() => {
    void controller.resume();
  }, [controller]);

  if (!controller.available()) {
    return (
      <div className="mx-auto mt-16 max-w-[520px] text-center text-muted-foreground" data-testid="backup-firmware-gate">
        <h2 className="mb-2 text-xl text-foreground">{COPY.gateTitle}</h2>
        <p>{COPY.gateBody}</p>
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
    </div>
  );
}
