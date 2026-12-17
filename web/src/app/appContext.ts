// What every page gets. Pages take no props: they read this with `useApp()`, so adding to a page never means editing
// the shell. It exists only while a session does (pages are never rendered without one).
import * as React from "react";
import type { BoardKind, DeviceInfo } from "../proto/info";
import type { HomeSnapshot } from "../proto/telemetry";
import type { BackupController } from "../session/backupController";
import type { EspController } from "../session/espController";
import type { LibraryController } from "../session/library";
import type { BoardContext } from "../session/packageController";
import type { RadioController } from "../session/radio";
import type { Session } from "../session/session";
import type { UsbModeController } from "../session/usbMode";
import type { FirmwareManifest } from "../update/sources";
import type { LedPattern } from "../components/boardLed";
import type { PageId } from "./routes";
import type { UpdateWizardValue } from "./wizard/UpdateWizardContext";

export interface AppValue {
  session: Session;
  /** GET_INFO; null until the session is ready. */
  info: DeviceInfo | null;
  /** Null for the first render after a session appears. */
  library: LibraryController | null;
  radio: RadioController | null;
  backup: BackupController | null;
  /** Telemetry for text, refreshed 4 times a second. The meter reads `session.snapshotRef` itself. */
  text: HomeSnapshot;

  board: BoardKind;
  /** The board has no screen (Pico 2 W): one button, one light. */
  headless: boolean;
  /** What the light is doing, as the page infers it. */
  led: LedPattern;
  boardCtx: BoardContext;
  /** The release list; null until fetched. */
  manifest: FirmwareManifest | null;
  updateAvailable: boolean;
  refreshManifest: () => void;
  /** The board reports its Bluetooth chip as not responding. */
  controllerDown: boolean;
  /** Present when the board's Bluetooth controller can be checked and updated. */
  esp: EspController | undefined;
  webUsb: boolean;
  /** The USB audio switch; outlives sessions. */
  usbMode: UsbModeController;

  /** This phone turned Phone control off over Bluetooth: the connect screen explains why the link ended. */
  notePhoneControlOff?: (headless: boolean) => void;

  navigate: (page: PageId) => void;
  /** Opens the focused pairing flow (`pages/headphones/PairingFlow`). */
  openPairing: () => void;
  /** Leaves a flow, back to the page it was opened from (or `navigate` elsewhere). */
  closeFlow: () => void;
  openWizard: UpdateWizardValue["open"];
  /** A `.uf2` picked by the user: the wizard opens on it. */
  loadFirmwareFile: (file: File) => void;
}

export const AppContext = React.createContext<AppValue | null>(null);

export function useApp(): AppValue {
  const value = React.useContext(AppContext);
  if (!value) throw new Error("useApp outside AppContext");
  return value;
}
