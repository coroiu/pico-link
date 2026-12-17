import * as React from "react";
import { useApp } from "../../app/appContext";
import { SettingsTab } from "./SettingsTab";
import "./dongle.css";

/** Dongle: "the board itself". */
export function DonglePage() {
  const { backup, library, text, navigate, boardCtx, manifest, session, info, controllerDown, headless, board, led, esp, webUsb, usbMode, openWizard, loadFirmwareFile, refreshManifest, notePhoneControlOff } = useApp();

  const refreshInfo = React.useCallback(() => session.refreshInfo(), [session]);

  // The Software card compares against the release list, so this page makes sure it is loaded.
  const listMissing = manifest === null;
  React.useEffect(() => {
    if (boardCtx.connected && listMissing && webUsb) refreshManifest();
  }, [boardCtx.connected, listMissing, webUsb, refreshManifest]);

  if (!backup || !library) return null;
  return (
    <SettingsTab
      controller={backup}
      library={library}
      editorOpen={text.extras?.deviceEditorOpen ?? false}
      onGoEffects={() => navigate("sound")}
      ctx={boardCtx}
      board={board}
      led={led}
      manifest={manifest}
      controllerDown={controllerDown}
      headless={headless}
      esp={esp}
      info={info}
      refreshInfo={refreshInfo}
      usbMode={usbMode}
      viaBle={session.transport.kind === "ble"}
      onPhoneControlOff={notePhoneControlOff}
      onOpenWizard={(from) => openWizard(from)}
      onFile={loadFirmwareFile}
    />
  );
}
