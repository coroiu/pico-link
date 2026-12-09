// DEMO: `?fake=1&esp=<scenario>` shows the Bluetooth controller card against a
// fake ESP32 behind the fake updater wire (bead pico-link-zj1c.17). No hardware.
import { EspController } from "../session/espController";
import { parseApproved } from "../update/esp/approved";
import { sha256Hex } from "../update/sources";
import { FakeEspRom } from "../update/esp/fakeEspRom";
import { FakeUpdaterPipe } from "../update/esp/fakeUpdaterPipe";
import { checkRelease, parseEsp32Entry } from "../update/esp/manifest";
import { makeApp, makeRelease } from "../update/esp/testImages";
import { UpdaterLink } from "../update/esp/updaterLink";

export const ESP_SCENARIOS = ["current", "different", "baud", "foreign", "empty", "nosco", "failed", "nochip", "recovery"] as const;
export type EspScenario = (typeof ESP_SCENARIOS)[number];

export function parseEspScenario(v: string | null): EspScenario | null {
  return (ESP_SCENARIOS as readonly string[]).includes(v ?? "") ? (v as EspScenario) : null;
}

export async function buildFakeEspController(scenario: EspScenario): Promise<EspController> {
  const { files, json } = await makeRelease();
  const entry = parseEsp32Entry(json)!;
  const segments = await checkRelease(entry, files);
  const rom = new FakeEspRom();
  const install = (s: typeof segments) => s.forEach((x) => rom.flash.set(x.data, x.offset));
  if (scenario !== "empty") install(segments);
  const app = (version: string, project?: string) => makeApp(version, project).then((a) => rom.flash.set(a, 0x10000));
  if (scenario === "different") await app("pl-ctrl 1.0.0 b3000000 sco0");
  if (scenario === "baud") await app("pl-ctrl 1.1.0 b921600 sco1");
  if (scenario === "foreign") await app("pl-ctrl 1.1.0 b3000000 sco1", "bt_example");
  if (scenario === "failed") rom.deafSyncs = 1000;
  if (scenario === "nochip") rom.chipMagic = 0x6921506f;
  const pipe = new FakeUpdaterPipe(rom);
  const dev = {} as USBDevice;
  // "recovery": the board is already in updater mode (an interrupted update), found by detectUpdaterMode.
  let entered = scenario === "recovery";
  return new EspController(
    {
      runningDevice: () => dev,
      enterUpdater: async () => void (entered = true),
      findUpdater: async () => (entered ? dev : null),
      chooseUpdater: async () => dev,
      isUpdater: () => true,
      openUpdater: async () => ({ link: new UpdaterLink(pipe, { pollMs: 1 }), close: async () => {} }),
      loadRelease: async () => segments,
      loadApproved: async () => parseApproved((await Promise.all(segments.map(async (s) => `${await sha256Hex(s.data)}  ${s.file}`))).join("\n")),
    },
    () => ({ entry, rpHciBaud: 3_000_000 }),
    { pollMs: 10 },
  );
}
