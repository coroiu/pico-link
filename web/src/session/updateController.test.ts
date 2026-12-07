import { describe, expect, it } from "vitest";
import { UpdateController } from "./updateController";
import type { UpdateEnv, UpdateState } from "./updateController";
import { FakePicoboot } from "../update/fakePicoboot";
import { patternUf2 } from "../update/testUf2";
import { fakeRelease } from "../update/testRelease";

const dev = {} as USBDevice;

function make(over: Partial<UpdateEnv> = {}, fake = new FakePicoboot(), named = true) {
  if (named) fake.installBoardName("pimoroni_pico_plus2_w_rp2350");
  let bootsel = 0;
  const env: UpdateEnv = {
    runningDevice: () => dev,
    requestBootsel: async () => {
      bootsel++;
    },
    chooseRunning: async () => dev,
    findBootrom: async () => dev,
    chooseBootrom: async () => dev,
    openPicoboot: async () => fake,
    ...over,
  };
  return { c: new UpdateController(env, { bootromPollMs: 1, bootromPollTries: 3 }), fake, bootsel: () => bootsel };
}
const kind = (c: UpdateController): UpdateState["kind"] => c.state.getSnapshot().kind;

describe("UpdateController", () => {
  it("file -> ready -> restart -> flash -> done", async () => {
    const { c, fake, bootsel } = make();
    c.loadFile("x.uf2", patternUf2(8192), "pimoroni_plus2w");
    expect(kind(c)).toBe("ready");
    await c.start();
    expect(bootsel()).toBe(1);
    expect(kind(c)).toBe("done");
    expect(fake.rebooted).toBe(true);
  });

  it("a bad file stays idle with an error", () => {
    const { c } = make();
    c.loadFile("x.uf2", new Uint8Array(100), "pimoroni_plus2w");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", error: expect.stringContaining("UF2") });
  });

  it("asks for Continue when the bootrom is not yet permitted, then flashes", async () => {
    let found = false;
    const { c, fake } = make({ findBootrom: async () => (found ? dev : null) });
    c.loadFile("x.uf2", patternUf2(4096), "pimoroni_plus2w");
    await c.start();
    expect(kind(c)).toBe("needContinue");
    found = true;
    await c.continueInBootsel();
    expect(kind(c)).toBe("done");
    expect(fake.rebooted).toBe(true);
  });

  it("a verify failure fails without reboot and keeps the image for Resume", async () => {
    const fake = new FakePicoboot();
    fake.corruptWriteAt = 0x10001000;
    const { c } = make({}, fake);
    c.loadFile("x.uf2", patternUf2(3 * 4096), "pimoroni_plus2w");
    await c.start();
    const s = c.state.getSnapshot();
    expect(s.kind).toBe("failed");
    expect(fake.rebooted).toBe(false);
    fake.corruptWriteAt = null;
    await c.resume();
    expect(kind(c)).toBe("done");
  });

  it("a board mismatch fails before erase", async () => {
    const fake = new FakePicoboot();
    fake.installBoardName("pico_link_hw");
    const { c } = make({}, fake, false);
    c.loadFile("x.uf2", patternUf2(4096), "pimoroni_plus2w");
    await c.start();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", message: expect.stringContaining("different board") });
    expect(fake.ops.some((o) => o.op === "erase")).toBe(false);
  });

  it("a failed iface-4 reset reports a failure", async () => {
    const { c } = make({
      requestBootsel: async () => {
        throw new Error("claim failed");
      },
    });
    c.loadFile("x.uf2", patternUf2(4096), "pimoroni_plus2w");
    await c.start();
    expect(kind(c)).toBe("failed");
  });

  it("a board mismatch never offers Resume but offers restart; restart reboots without erase/write", async () => {
    const fake = new FakePicoboot();
    fake.installBoardName("pico_link_hw");
    const { c } = make({}, fake, false);
    c.loadFile("x.uf2", patternUf2(4096), "pimoroni_plus2w");
    await c.start();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board", inBootsel: true, held: null });
    fake.ops.length = 0;
    await c.restartWithoutUpdating();
    expect(fake.rebooted).toBe(true);
    expect(fake.ops.some((o) => o.op === "erase" || o.op === "write")).toBe(false);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", notice: expect.stringContaining("restarted") });
  });

  it("a wrong file never reboots the running board into BOOTSEL", async () => {
    const { c, bootsel } = make();
    c.loadFile("x.uf2", patternUf2(4096, false, "pico_link_hw"), "pimoroni_plus2w");
    await c.start();
    expect(bootsel()).toBe(0);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "ready", error: expect.stringContaining("different board") });
  });

  it("an unidentifiable installed board asks for confirmation, then installs", async () => {
    const { c, fake } = make({}, new FakePicoboot(), false);
    c.loadFile("x.uf2", patternUf2(4096), "pimoroni_plus2w");
    await c.start();
    expect(kind(c)).toBe("needConfirm");
    expect(fake.ops.some((o) => o.op === "erase")).toBe(false);
    await c.confirmAndInstall();
    expect(kind(c)).toBe("done");
  });

  it("a failed restart surfaces", async () => {
    const fake = new FakePicoboot();
    fake.out = async () => {
      throw new Error("stall");
    };
    const { c } = make({}, fake);
    await c.restartWithoutUpdating();
    expect(kind(c)).toBe("failed");
  });
});

describe("UpdateController, latest release", () => {
  /** Records the order of downloads and hardware touches. */
  async function makeLatest(over: Partial<UpdateEnv> = {}, uf2 = patternUf2(4096), corrupt = false) {
    const events: string[] = [];
    const fetchFn = await fakeRelease(uf2, { events, corrupt });
    const fake = new FakePicoboot();
    fake.installBoardName("pimoroni_pico_plus2_w_rp2350");
    const env: UpdateEnv = {
      runningDevice: () => dev,
      requestBootsel: async () => void events.push("reboot"),
      chooseRunning: async () => (events.push("choose-running"), dev),
      findBootrom: async () => dev,
      chooseBootrom: async () => dev,
      openPicoboot: async () => fake,
      ...over,
    };
    const c = new UpdateController(env, { bootromPollMs: 1, bootromPollTries: 3, fetchFn });
    await c.refreshLatest();
    events.length = 0;
    return { c, fake, events };
  }

  it("one call downloads, then reboots, flashes and finishes", async () => {
    const { c, fake, events } = await makeLatest();
    await c.start("pimoroni_plus2w");
    expect(events).toEqual(["download", "reboot"]);
    expect(kind(c)).toBe("done");
    expect(fake.rebooted).toBe(true);
  });

  it("opens the running-board chooser before downloading", async () => {
    const { c, events } = await makeLatest();
    await c.startFromRunning("pimoroni_plus2w");
    expect(events).toEqual(["choose-running", "download", "reboot"]);
  });

  it.each([
    ["a corrupt download", patternUf2(4096), true, /checksum.*not changed/],
    ["an image for another board", patternUf2(4096, false, "pico_link_hw"), false, /different board.*not changed/],
  ])("%s leaves the board untouched", async (_n, uf2, corrupt, message) => {
    const { c, fake, events } = await makeLatest({}, uf2, corrupt);
    await c.start("pimoroni_plus2w");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", error: expect.stringMatching(message) });
    expect(events).toEqual(["download"]);
    expect(fake.ops).toEqual([]);
  });

  it("does nothing for a board the release has no image for", async () => {
    const { c, events } = await makeLatest();
    await c.start("pico_link_hw");
    expect(events).toEqual([]);
    expect(kind(c)).toBe("idle");
  });

  it("a cancelled chooser downloads nothing", async () => {
    const { c, events } = await makeLatest({
      findBootrom: async () => null,
      chooseBootrom: async () => {
        throw new DOMException("none", "NotFoundError");
      },
    });
    await c.startFromBootsel("pimoroni_plus2w");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", error: expect.stringContaining("No board was chosen") });
    expect(events).toEqual([]);
  });
});
