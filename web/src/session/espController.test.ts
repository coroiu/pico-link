// @vitest-environment node
import { describe, expect, it } from "vitest";
import { type EspCheckState, EspController, type EspEnv, type BundledController, expectsEspDisconnect } from "./espController";
import { parseApproved } from "../update/esp/approved";
import { FakeEspRom } from "../update/esp/fakeEspRom";
import { FakeUpdaterPipe } from "../update/esp/fakeUpdaterPipe";
import { checkRelease, parseEsp32Entry } from "../update/esp/manifest";
import { approvedText, makeRelease } from "../update/esp/testImages";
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
    approvedText: null as string | null,
    loadError: null as Error | null,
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
    async loadRelease() {
      if (env.loadError) throw env.loadError;
      return segments;
    },
    loadApproved: async () => parseApproved(env.approvedText ?? (await approvedText(segments))),
  };
  const bundled: BundledController = { entry, rpHciBaud: 3_000_000 };
  const c = new EspController(espEnv, () => bundled, { pollMs: 0, pollTries: 3 });
  const states: EspCheckState["kind"][] = [];
  c.state.subscribe(() => states.push(c.state.getSnapshot().kind));
  return { c, rom, pipe, env, calls, states, segments, entry, bundled };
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

  describe("update", () => {
    const writes = (rom: FakeEspRom) => rom.ops.filter((o) => o.op === "begin" || o.op === "data");

    it("writes a blank chip, drives the screen, verifies, resets and exits", async () => {
      const { c, pipe, rom, segments, states } = await setup();
      rom.flash.fill(0xff);
      await c.update();
      expect(c.state.getSnapshot()).toMatchObject({ kind: "updated", written: ["bootloader", "partition table", "app"], rebooting: true });
      for (const seg of segments) expect(Buffer.from(rom.flash.subarray(seg.offset, seg.offset + seg.size)).equals(Buffer.from(seg.data))).toBe(true);
      expect(states).toContain("updating");
      expect(pipe.ui.at(-1)).toEqual({ phase: 4, pct: 100, text: 0 });
      expect(pipe.ui.some((u) => u.phase === 2)).toBe(true);
      expect(pipe.ui.some((u) => u.phase === 3)).toBe(true);
      const pcts = pipe.ui.filter((u) => u.phase === 2).map((u) => u.pct);
      expect(pcts).toEqual([...pcts].sort((a, b) => a - b));
      expect(pipe.straps).toBe("normal");
      expect(pipe.exited).toBe(true);
      c.boardReturned();
      expect(c.state.getSnapshot()).toMatchObject({ kind: "updated", rebooting: false });
    });

    it("sets download straps before the first ROM command and normal straps then EXIT at the end", async () => {
      const { c, pipe, rom } = await setup();
      rom.flash.fill(0xff);
      await c.update();
      const kinds = pipe.log.filter((l) => l.request === 0x10 || l.request === 0x11 || l.request === 0x03).map((l) => (l.request === 0x10 ? `straps${l.value}` : l.request === 0x11 ? "rom" : "exit"));
      expect(kinds[0]).toBe("straps1");
      expect(kinds.slice(-2)).toEqual(["straps0", "exit"]);
    });

    it("never restarts or touches the board when the bundle is not approved", async () => {
      const { c, pipe, rom, calls, env } = await setup();
      rom.flash.fill(0xff);
      env.approvedText = "# empty\n";
      await c.update();
      expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", rebooting: false });
      expect(pipe.log).toEqual([]);
      expect(calls).toEqual([]);
      expect(writes(rom)).toEqual([]);
    });

    it("blocks when one of the three segments is unapproved", async () => {
      const { c, calls, env, segments } = await setup();
      env.approvedText = await approvedText(segments.slice(0, 2));
      await c.update();
      const s = c.state.getSnapshot();
      expect(s).toMatchObject({ kind: "failed" });
      if (s.kind === "failed") expect(s.message).toMatch(/esp32-controller|s2\.bin/);
      expect(calls).toEqual([]);
    });

    it("blocks before the restart on a baud pair mismatch and on a failed download", async () => {
      const a = await setup();
      a.bundled.rpHciBaud = 921_600;
      await a.c.update();
      const s = a.c.state.getSnapshot();
      expect(s).toMatchObject({ kind: "failed", rebooting: false });
      if (s.kind === "failed") expect(s.message).toMatch(/baud/);
      expect(a.calls).toEqual([]);
      expect(a.pipe.log).toEqual([]);

      const b = await setup();
      b.env.loadError = new Error("offline");
      await b.c.update();
      expect(b.c.state.getSnapshot()).toMatchObject({ kind: "failed", rebooting: false });
      expect(b.calls).toEqual([]);
    });

    it("on an interrupted write leaves the board in updater mode, offers a retry, and the retry resumes", async () => {
      const { c, rom, pipe, calls, segments } = await setup();
      rom.flash.fill(0xff);
      rom.pullAt = 0x10000 + 2048;
      await c.update();
      const s = c.state.getSnapshot();
      expect(s).toMatchObject({ kind: "failed", retry: true, rebooting: false });
      expect(pipe.exited).toBe(false);
      expect(pipe.ui.at(-1)?.phase).toBe(5);
      expect(pipe.straps).toBe("normal");
      expect(calls).toEqual(["enter"]);
      // The board is still in updater mode: the retry must not send ENTER again.
      rom.pullAt = null;
      await c.update();
      expect(c.state.getSnapshot()).toMatchObject({ kind: "updated", written: ["app"], skipped: ["bootloader", "partition table"] });
      expect(calls).toEqual(["enter"]);
      for (const seg of segments) expect(Buffer.from(rom.flash.subarray(seg.offset, seg.offset + seg.size)).equals(Buffer.from(seg.data))).toBe(true);
    });

    it("a pipe that dies mid-write fails without throwing and keeps retry available", async () => {
      const { c, pipe, rom } = await setup();
      rom.flash.fill(0xff);
      pipe.dieAfterOuts = 40;
      await c.update();
      expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", retry: true });
      expect(writes(rom).length).toBeGreaterThan(0);
    });

    it("a checksum rejected by the ROM on every attempt fails the update", async () => {
      const { c, rom } = await setup();
      rom.flash.fill(0xff);
      rom.rejectData = 1000;
      await c.update();
      expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", retry: true });
    });

    it("a segment that never verifies fails after its attempts", async () => {
      const { c, rom } = await setup();
      rom.flash.fill(0xff);
      rom.corruptAt = 0x1010;
      rom.corruptWrites = 10;
      await c.update();
      const s = c.state.getSnapshot();
      expect(s).toMatchObject({ kind: "failed", retry: true });
      if (s.kind === "failed") expect(s.message).toMatch(/did not verify/);
    });

    it("refused by the RP before any erase: straps back, EXIT, chip untouched", async () => {
      const { c, rom, pipe } = await setup();
      rom.flash.fill(0xff);
      rom.rpBaud = 921_600; // the RP build's PRECHECK disagrees with the bundle
      await c.update();
      const s = c.state.getSnapshot();
      expect(s).toMatchObject({ kind: "failed", rebooting: true });
      expect(s.kind === "failed" && s.retry).toBeFalsy();
      expect(writes(rom).filter((o) => o.op === "begin" && o.offset === 0x10000)).toEqual([]);
      expect(pipe.exited).toBe(true);
    });

    it("asks for a click when the browser has not granted the updater, then writes", async () => {
      const { c, env, rom } = await setup();
      rom.flash.fill(0xff);
      env.updaterVisible = false;
      await c.update();
      expect(c.state.getSnapshot().kind).toBe("needAllow");
      await c.continueInUpdater();
      expect(c.state.getSnapshot().kind).toBe("updated");
    });

    it("offers an update only for a different, baud-matching, bundled controller", async () => {
      const { c, entry } = await setup();
      const report = (verdict: string, extra = {}) => ({ identity: {} as never, verdict: verdict as never, ...extra });
      expect(c.canUpdate(report("different"), { entry, rpHciBaud: 3_000_000 })).toBe(true);
      expect(c.canUpdate(report("empty"), { entry, rpHciBaud: 3_000_000 })).toBe(true);
      expect(c.canUpdate(report("current"), { entry, rpHciBaud: 3_000_000 })).toBe(false);
      expect(c.canUpdate(report("different", { bundledProblem: "baud" }), { entry, rpHciBaud: 3_000_000 })).toBe(false);
      expect(c.canUpdate(report("different"), {})).toBe(false);
    });

    it("an unplug during the write is reported", async () => {
      const { c } = await setup();
      c.state.set({ kind: "updating", progress: null });
      c.boardReturned();
      expect(c.state.getSnapshot()).toMatchObject({ kind: "failed" });
    });
  });
});
