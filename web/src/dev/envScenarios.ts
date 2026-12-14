// Dev-only (`import.meta.env.DEV`): `?fake=1&fakeEnv=<busy|oldfw|unplugged>` puts the page into the three
// environment states no other fake reaches (bead pico-link-e5td.3, decision D4), so they can be screenshot headlessly:
//   busy      the interface cannot be claimed (another tab or app holds the dongle): ConnectScreens `busy`
//   oldfw     GET_INFO reports a telemetry protocol this page does not speak: ConnectScreens `oldfw`
//   unplugged Home is shown, then the board drops after a moment: Home dimmed under `UnpluggedOverlay`
// The Screen and Codec cards are `?fakeBackup=cards` (see `backupScenarios.ts`).
// CompanionApp reaches this file only through a dynamic import behind `import.meta.env.DEV`, so it is not in the shipped bundle.
import { FakeTransport } from "../transport/fake";
import type { FakeTransportOptions } from "../transport/fake";
import { WebUsbBusyError } from "../transport/webusb";

export const ENV_SCENARIOS = ["busy", "oldfw", "unplugged"] as const;
export type EnvScenario = (typeof ENV_SCENARIOS)[number];

/** Delay before the `unplugged` board drops: long enough for the first Home paint and `everConnected`. */
export const UNPLUG_AFTER_MS = 1500;

export function parseEnvScenario(value: string | null): EnvScenario | null {
  return (ENV_SCENARIOS as readonly string[]).includes(value ?? "") ? (value as EnvScenario) : null;
}

class BusyTransport extends FakeTransport {
  override async open(): Promise<void> {
    throw new WebUsbBusyError("fake: interface already claimed");
  }
}

/** `base` carries the page's golden snapshot and library, so `unplugged` shows the real Home content. */
export function buildEnvTransport(scenario: EnvScenario, base: FakeTransportOptions = {}): FakeTransport {
  switch (scenario) {
    case "busy":
      return new BusyTransport(base);
    case "oldfw":
      return new FakeTransport({ ...base, info: { infoVer: 1, importProto: 1, statusVer: 1, telemetryProto: 99, telemetryPageMask: 1, version: "0.1.0" } });
    case "unplugged": {
      const t = new FakeTransport(base);
      setTimeout(() => t.simulateDisconnect(), UNPLUG_AFTER_MS);
      return t;
    }
  }
}
