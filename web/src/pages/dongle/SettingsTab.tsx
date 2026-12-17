import * as React from "react";
import type { BackupController } from "../../session/backupController";
import type { LibraryController } from "../../session/library";
import { BackupCard } from "./BackupCard";
import { AudioSection } from "./AudioSection";
import { IdentityCard } from "./IdentityCard";
import { LightCard } from "./LightCard";
import { DONGLE_COPY as D } from "./dongleCopy";
import { PageHead } from "../../components/ui/PageHead";
import type { LedPattern } from "../../components/boardLed";
import type { BoardKind } from "../../proto/info";
import { ButtonCard } from "./ButtonCard";
import { RestoreCard } from "./RestoreCard";
import { BODY as WIZARD_BODY } from "../../app/wizard/wizardCopy";
import { COPY } from "./backupCopy";
import { useStore } from "../../session/store";
import { FIRMWARE_DIR, type FirmwareManifest } from "../../update/sources";
import type { BoardContext } from "../../session/packageController";
import { SoftwareCard } from "./SoftwareCard";
import { SOFTWARE_COPY as S } from "./softwareCopy";
import type { DeviceInfo } from "../../proto/info";
import { ControllerCard } from "./ControllerCard";
import { PhonesCard } from "./PhonesCard";
import { PHONES_COPY as P } from "./phonesCopy";
import type { EspController } from "../../session/espController";
import { isWebUsbSupported } from "../../transport/webusb";
import { Button } from "../../components/ui/button";
import type { UsbModeController } from "../../session/usbMode";

interface SettingsTabProps {
  controller: BackupController;
  library: LibraryController;
  /** Live: the effect editor is open on the dongle (telemetry). */
  editorOpen: boolean;
  onGoEffects: () => void;
  /** What the page knows about the connected board (GET_INFO version, board kind). Omitted in tests that do not cover the Software card. */
  ctx?: BoardContext;
  board?: BoardKind;
  /** What the board's light is doing, for the board drawing. */
  led?: LedPattern;
  /** The release list the Software card compares against. */
  manifest?: FirmwareManifest | null;
  /** The device reports its Bluetooth chip as not responding. */
  controllerDown?: boolean;
  /** GET_INFO says the board has no screen: pairing advice points at the Headphones page. */
  headless?: boolean;
  /** Read-only ESP32 controller check (bead pico-link-zj1c.17); shown (in Advanced) only when the board offers it. */
  esp?: EspController;
  /** Latest GET_INFO, for the controller version the board reports itself. */
  info?: DeviceInfo | null;
  refreshInfo?: () => Promise<void>;
  /** Opens the update wizard; "banner" is the Repair Bluetooth entry. Without it there is no identity or Software card. */
  onOpenWizard?: (from: "settings" | "banner") => void;
  /** The USB audio switch; without it the card is not shown. */
  usbMode?: UsbModeController;
  /** This page is on a Bluetooth link (the Phones card can only turn Phone control off, and that ends the link). */
  viaBle?: boolean;
  /** Called when this phone turned Phone control off: the link is about to end. */
  onPhoneControlOff?: (headless: boolean) => void;
  /** A .uf2 chosen in Advanced: handed to the wizard, which opens on it. */
  onFile?: (file: File) => void;
}

function SoftwareSection({ props }: { props: SettingsTabProps }) {
  const { ctx, manifest, controllerDown, onOpenWizard } = props;
  if (!onOpenWizard || !ctx) return null;
  return (
    <>
      <h2 className="field field-section mt-7 mb-3">{D.softwareSection}</h2>
      <SoftwareCard ctx={ctx} manifest={manifest ?? null} controllerDown={controllerDown === true}>
        <AdvancedSection props={props} />
      </SoftwareCard>
    </>
  );
}

function AdvancedSection({ props }: { props: SettingsTabProps }) {
  const { esp, onFile, manifest, info, refreshInfo } = props;
  const fileRef = React.useRef<HTMLInputElement>(null);
  return (
    <details className="field-adv" data-testid="settings-advanced">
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
        {esp ? <ControllerCard controller={esp} supported={isWebUsbSupported()} info={info} refreshInfo={refreshInfo} /> : null}
      </div>
    </details>
  );
}

/** The Dongle page: the board itself. Settings that follow headphones or shape the sound live on their own pages. */
export function SettingsTab(props: SettingsTabProps) {
  const { controller, library, editorOpen, onGoEffects, headless, ctx, board, led, manifest, controllerDown, onOpenWizard } = props;
  const [lib, setLib] = React.useState(library.store.getSnapshot());
  React.useEffect(() => library.store.subscribe(() => setLib(library.store.getSnapshot())), [library]);
  const flow = useStore(controller.flow);

  // Resume an apply that is still running (reload / reconnect), spec 5.10.
  React.useEffect(() => {
    void controller.resume();
  }, [controller]);

  const snap = lib.snapshot;
  const loading = !snap || !snap.presetsReady;
  const effects = snap?.effects ?? [];
  const devices = snap?.devices ?? [];
  const wide = flow.kind !== "idle" && flow.kind !== "fileError" && flow.kind !== "checking";

  return (
    <div data-testid="settings-tab">
      <PageHead title={COPY.settingsTitle} />
      {onOpenWizard && ctx ? <IdentityCard board={board ?? "unknown"} led={led} ctx={ctx} manifest={manifest ?? null} controllerDown={controllerDown === true} onOpen={onOpenWizard} /> : null}
      {library.buttonAvailable() && snap?.buttonMap ? (
        <>
          <h2 className="field field-section mt-7 mb-3">{D.buttonSection}</h2>
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
            <ButtonCard library={library} map={snap.buttonMap} hasVoice={library.voiceBoard()} />
            <LightCard hasVoice={library.voiceBoard()} hasPhone={(headless ?? false) && props.info?.phoneControl !== undefined} />
          </div>
        </>
      ) : null}
      {props.info?.phoneControl && library.phoneControlAvailable() ? (
        <>
          <h2 className="field field-section mt-7 mb-3">{P.section}</h2>
          <PhonesCard library={library} info={props.info} headless={headless ?? false} viaBle={props.viaBle ?? false} refreshInfo={props.refreshInfo} onPhoneControlOff={props.onPhoneControlOff} />
        </>
      ) : null}
      <AudioSection library={library} cushion={snap?.cushionPolicy} floor={snap?.abrFloor} usbMode={props.usbMode} info={props.info} />
      <h2 className="field field-section mt-7 mb-3">{COPY.sectionTitle}</h2>
      {controller.available() ? (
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
              noHires={props.info?.usbHires?.supported !== true}
              maxEffects={snap?.maxEffects ?? 8}
              maxDevices={snap?.maxDevices ?? 8}
              onGoEffects={onGoEffects}
            />
          </div>
        </div>
      ) : (
        <section className="field field-card" data-testid="backup-firmware-gate" aria-labelledby={controller.viaBle() ? undefined : "backup-gate-title"}>
          {controller.viaBle() ? null : (
            <h3 id="backup-gate-title" className="field-card-title mb-2">
              {COPY.gateTitle}
            </h3>
          )}
          <p className="field-text">{controller.viaBle() ? WIZARD_BODY.usbOnly : COPY.gateBody}</p>
        </section>
      )}
      <SoftwareSection props={props} />
    </div>
  );
}
