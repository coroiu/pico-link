import * as React from "react";
import type { BackupController } from "../../session/backupController";
import type { LibraryController } from "../../session/library";
import { BackupCard } from "./BackupCard";
import { ScreenCard } from "./ScreenCard";
import { CodecCard } from "./CodecCard";
import { ButtonCard } from "./ButtonCard";
import { RestoreCard } from "./RestoreCard";
import { COPY } from "./backupCopy";
import { useStore } from "../../session/store";
import { FIRMWARE_DIR, type FirmwareManifest } from "../../update/sources";
import type { BoardContext } from "../../session/packageController";
import { SoftwareCard } from "./SoftwareCard";
import { SOFTWARE_COPY as S } from "./softwareCopy";
import { ControllerCard } from "./ControllerCard";
import type { EspController } from "../../session/espController";
import { isWebUsbSupported } from "../../transport/webusb";
import { Button } from "../../components/ui/button";

interface SettingsTabProps {
  controller: BackupController;
  library: LibraryController;
  /** Live: the effect editor is open on the dongle (telemetry). */
  editorOpen: boolean;
  onGoEffects: () => void;
  /** What the page knows about the connected board (GET_INFO version, board kind). Omitted in tests that do not cover the Software card. */
  ctx?: BoardContext;
  /** The release list the Software card compares against. */
  manifest?: FirmwareManifest | null;
  /** The device reports its Bluetooth chip as not responding. */
  controllerDown?: boolean;
  /** GET_INFO says the board has no screen: screen-only settings are hidden. */
  headless?: boolean;
  /** Read-only ESP32 controller check (bead pico-link-zj1c.17); shown (in Advanced) only when the board offers it. */
  esp?: EspController;
  /** Opens the update wizard; "banner" is the Repair Bluetooth entry. Without it there is no Software card. */
  onOpenWizard?: (from: "settings" | "banner") => void;
  /** A .uf2 chosen in Advanced: handed to the wizard, which opens on it. */
  onFile?: (file: File) => void;
}

function SoftwareSection({ props }: { props: SettingsTabProps }) {
  const { ctx, manifest, controllerDown, onOpenWizard } = props;
  if (!onOpenWizard || !ctx) return null;
  return <SoftwareCard ctx={ctx} manifest={manifest ?? null} controllerDown={controllerDown === true} onOpen={onOpenWizard} />;
}

function AdvancedSection({ props }: { props: SettingsTabProps }) {
  const { esp, onFile, manifest, onOpenWizard } = props;
  const fileRef = React.useRef<HTMLInputElement>(null);
  if (!onOpenWizard && !esp) return null;
  return (
    <details className="field field-card field-sc field-adv mt-4" data-testid="settings-advanced">
      <summary className="field-card-title">{S.advanced}</summary>
      <div className="flex flex-col">
        {onFile ? (
          <section className="field-group" data-testid="advanced-file" aria-labelledby="advanced-file-title">
            <h3 id="advanced-file-title" className="field-card-title mb-2">
              {S.fileTitle}
            </h3>
            <p className="field-text mb-3">{S.fileBody}</p>
            <input
              ref={fileRef}
              type="file"
              accept=".uf2"
              className="hidden"
              data-testid="advanced-file-input"
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = "";
                if (f) onFile(f);
              }}
            />
            <Button variant="outline" onClick={() => fileRef.current?.click()} data-testid="advanced-file-button">
              {S.fileButton}
            </Button>
            {manifest?.licenses ? (
              <p className="field-hint mt-3">
                <a className="underline" href={FIRMWARE_DIR + manifest.licenses} target="_blank" rel="noreferrer" data-testid="update-licenses">
                  {S.licences}
                </a>
              </p>
            ) : null}
          </section>
        ) : null}
        {esp ? <ControllerCard controller={esp} supported={isWebUsbSupported()} /> : null}
      </div>
    </details>
  );
}

/** The Settings view (UX spec sec 1-3): the dongle's screen, then Backup and restore. */
export function SettingsTab(props: SettingsTabProps) {
  const { controller, library, editorOpen, onGoEffects, headless } = props;
  const [lib, setLib] = React.useState(library.store.getSnapshot());
  React.useEffect(() => library.store.subscribe(() => setLib(library.store.getSnapshot())), [library]);
  const flow = useStore(controller.flow);

  // Resume an apply that is still running (reload / reconnect), spec 5.10.
  React.useEffect(() => {
    void controller.resume();
  }, [controller]);

  if (!controller.available()) {
    return (
      <div className="field mx-auto mt-16 max-w-[520px] text-center" data-testid="backup-firmware-gate">
        <h2 className="field-section mb-2">{COPY.gateTitle}</h2>
        <p className="field-body">{COPY.gateBody}</p>
        <div className="mt-6 text-left">
          <SoftwareSection props={props} />
          <AdvancedSection props={props} />
        </div>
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
      <h1 className="field field-title mb-4">{COPY.settingsTitle}</h1>
      {!headless && library.brightnessAvailable() && snap?.brightness !== undefined ? (
        <div className="mb-4">
          <ScreenCard library={library} brightness={snap.brightness} />
        </div>
      ) : null}
      {library.buttonAvailable() && snap?.buttonMap ? (
        <div className="mb-4">
          <ButtonCard library={library} map={snap.buttonMap} hasVoice={library.voiceBoard()} />
        </div>
      ) : null}
      {library.deviceCodecAvailable() && devices.some((d) => d.codecs || d.codecPin) ? (
        <div className="mb-4">
          <CodecCard library={library} devices={devices} />
        </div>
      ) : null}
      <h2 className="field field-section mb-3">{COPY.sectionTitle}</h2>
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
            headless={headless}
            maxEffects={snap?.maxEffects ?? 8}
            maxDevices={snap?.maxDevices ?? 8}
            onGoEffects={onGoEffects}
          />
        </div>
      </div>
      <div className="mt-4">
        <SoftwareSection props={props} />
      </div>
      <AdvancedSection props={props} />
    </div>
  );
}
