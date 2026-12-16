// Test seam: a page of this folder with a real session, controllers and a stand-in for the rest of the app.
import * as React from "react";
import { AppContext, type AppValue } from "../../app/appContext";
import { emptyLibrarySnapshot } from "../../proto/library";
import type { LibraryDevice } from "../../proto/library";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import { LibraryController } from "../../session/library";
import { RadioController } from "../../session/radio";
import { Session } from "../../session/session";
import { UsbModeController } from "../../session/usbMode";
import { useStore } from "../../session/store";
import { FakeTransport } from "../../transport/fake";
import type { FakeTransportOptions } from "../../transport/fake";

export async function setup(devices: LibraryDevice[], options: FakeTransportOptions = {}, app: Partial<AppValue> = {}) {
  const transport = new FakeTransport({ enableLibrary: true, enableRadio: true, library: { ...emptyLibrarySnapshot(1), presetsReady: true, devices }, ...options });
  const session = new Session(transport);
  await session.start();
  const library = new LibraryController(session);
  const radio = new RadioController(session);
  await library.refreshLibrary();
  await radio.refreshRadio();
  const value = {
    session,
    library,
    radio,
    usbMode: new UsbModeController(),
    text: emptyHomeSnapshot(),
    headless: false,
    controllerDown: false,
    navigate: () => undefined,
    openPairing: () => undefined,
    closeFlow: () => undefined,
    openWizard: () => undefined,
    ...app,
  } as unknown as AppValue;
  function Wrapper({ children }: { children: React.ReactNode }) {
    useStore(radio.store);
    return <AppContext.Provider value={value}>{children}</AppContext.Provider>;
  }
  return { transport, session, library, radio, Wrapper };
}
