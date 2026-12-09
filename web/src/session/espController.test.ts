// @vitest-environment node
import { describe, expect, it } from "vitest";
import { type EspCheckState, EspController, type EspEnv, type BundledController, expectsEspDisconnect } from "./espController";
import { FakeEspRom } from "../update/esp/fakeEspRom";
import { FakeUpdaterPipe } from "../update/esp/fakeUpdaterPipe";
import { checkRelease, parseEsp32Entry } from "../update/esp/manifest";
import { makeRelease } from "../update/esp/testImages";
import { UpdaterLink } from "../update/esp/updaterLink";

const running = { id: "running" } as unknown as USBDevice;
const updater = { id: "updater" } as unknown as USBDevice;

async function setup() {
  const { files, json } = await makeRelease();
  const entry = parseEsp32Entry(json)!;
  const segments = await checkRelease(entry, files);
  const rom = new FakeEspRom();
  for (const s of segments) rom.flash.set(s.data, s.offset);
  const pipe = new FakeUpdaterPipe(rom);
  const calls: string[] = [];
  const env = {
    entered: false,
    updaterVisible: true,
    chooser: updater,
    openFails: false,
    closed: 0,
    enterError: null as Error | null,
  };
  const espEnv: EspEnv = {
    runningDevice: () => running,
    async enterUpdater() {
      calls.push("enter");
      if (env.enterError) throw env.enterError;
      env.entered = true;
    },
    findUpdater: async () => (env.entered && env.updaterVisible ? updater : null),
    chooseUpdater: async () => env.chooser,
    isUpdater: (d) => d === updater,
    async openUpdater() {
      if (env.openFails) throw new Error("claim failed");
      return {
        link: new UpdaterLink(pipe, { sleep: async () => {} }),
        async close() {
          env.closed++;
        },
      };
    },
  };
  const bundled: BundledController = { entry, rpHciBaud: 3_000_000 };
  const c = new EspController(espEnv, () => bundled, { pollMs: 0, pollTries: 3 });
  const states: EspCheckState["kind"][] = [];
  c.state.subscribe(() => states.push(c.state.getSnapshot().kind));
  return { c, rom, pipe, env, calls, states };
}

describe("EspController", () => {
  it("enters, identifies read-only, restores the straps and leaves updater mode", async () => {
    const { c, pipe, env, states, rom } = await setup();
    const before = rom.flash.slice();
    await c.start();
    const s = c.state.getSnapshot();
    expect(s).toMatchObject({ kind: "result", rebooting: true });
    if (s.kind === "result") expect(s.report).toMatchObject({ verdict: "current", installedVersion: "pl-ctrl 1.1.0 b3000000 sco1" });
    expect(states).toEqual(["entering", "identifying", "result"]);
    expect(pipe.straps).toBe("normal");
    expect(pipe.exited).toBe(true);
    expect(env.closed).toBe(1);
    expect(Buffer.from(rom.flash).equals(before)).toBe(true); // not toEqual: 2 MB element-wise is seconds
    expect(rom.ops.filter((o) => o.op === "begin" || o.op === "data")).toEqual([]);
    expect(expectsEspDisconnect(s)).toBe(true);
    c.boardReturned();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "result", rebooting: false });
    expect(expectsEspDisconnect(c.state.getSnapshot())).toBe(false);
  });

  it("puts the straps back and exits even when the identify fails", async () => {
    const { c, pipe, rom } = await setup();
    rom.deafSyncs = 100;
    await c.start();
    const s = c.state.getSnapshot();
    expect(s.kind).toBe("failed");
    if (s.kind === "failed") expect(s.message).toMatch(/Could not check the controller/);
    expect(pipe.straps).toBe("normal");
    expect(pipe.exited).toBe(true);
  });

  it("refuses a board without an ESP32 before touching the straps", async () => {
    const { c, pipe } = await setup();
    pipe.hasEsp32 = false;
    await c.start();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed" });
    expect(pipe.log.some((l) => l.request === 0x10)).toBe(false);
    expect(pipe.exited).toBe(true);
  });

  it("stops at once when the firmware will not enter updater mode", async () => {
    const { c, env } = await setup();
    env.enterError = new Error("stall");
    await c.start();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", rebooting: false });
  });

  it("asks for a click when the browser has not granted the updater, then finishes", async () => {
    const { c, env } = await setup();
    env.updaterVisible = false;
    await c.start();
    expect(c.state.getSnapshot().kind).toBe("needAllow");
    expect(expectsEspDisconnect(c.state.getSnapshot())).toBe(true);
    await c.continueInUpdater();
    expect(c.state.getSnapshot().kind).toBe("result");
  });

  it("does not run against the normal board when the chooser returns it", async () => {
    const { c, env, pipe } = await setup();
    env.updaterVisible = false;
    env.chooser = running;
    await c.start();
    await c.continueInUpdater();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "needAllow", error: expect.stringMatching(/not the updater/) });
    expect(pipe.log).toEqual([]);
  });

  it("reports an updater it cannot open and says the board will return by itself", async () => {
    const { c, env } = await setup();
    env.openFails = true;
    await c.start();
    const s = c.state.getSnapshot();
    expect(s).toMatchObject({ kind: "failed", rebooting: true });
    if (s.kind === "failed") expect(s.message).toMatch(/returns to normal by itself/);
  });

  it("fails a check the board abandons by restarting, and can start again", async () => {
    const { c } = await setup();
    c.state.set({ kind: "identifying" });
    c.boardReturned();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", rebooting: false });
    c.reset();
    await c.start();
    expect(c.state.getSnapshot().kind).toBe("result");
  });
});
