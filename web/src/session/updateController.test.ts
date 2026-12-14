import { describe, expect, it } from "vitest";
import { UpdateController } from "./updateController";
import type { UpdateEnv, UpdateState } from "./updateController";
import { FakePicoboot } from "../update/fakePicoboot";
import { patternUf2 } from "../update/testUf2";
import { fakeRelease } from "../update/testRelease";

const dev = {} as USBDevice;
const PIM = "pimoroni_pico_plus2_w_rp2350";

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
    c.loadFile("x.uf2", patternUf2(8192, false, PIM));
    expect(kind(c)).toBe("ready");
    await c.start();
    expect(bootsel()).toBe(1);
    expect(kind(c)).toBe("done");
    expect(fake.rebooted).toBe(true);
  });

  it("a bad file stays idle with an error", () => {
    const { c } = make();
    c.loadFile("x.uf2", new Uint8Array(100));
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", error: expect.stringContaining("UF2") });
  });

  it("asks for Continue when the bootrom is not yet permitted, then flashes", async () => {
    let found = false;
    const { c, fake } = make({ findBootrom: async () => (found ? dev : null) });
    c.loadFile("x.uf2", patternUf2(4096, false, PIM));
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
    c.loadFile("x.uf2", patternUf2(3 * 4096, false, PIM));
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
    c.loadFile("x.uf2", patternUf2(4096, false, PIM));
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
    c.loadFile("x.uf2", patternUf2(4096, false, PIM));
    await c.start();
    expect(kind(c)).toBe("failed");
  });

  it("a board mismatch never offers Resume but offers restart; restart reboots without erase/write", async () => {
    const fake = new FakePicoboot();
    fake.installBoardName("pico_link_hw");
    const { c } = make({}, fake, false);
    c.loadFile("x.uf2", patternUf2(4096, false, PIM));
    await c.start();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board", inBootsel: true, held: null });
    fake.ops.length = 0;
    await c.restartWithoutUpdating();
    expect(fake.rebooted).toBe(true);
    expect(fake.ops.some((o) => o.op === "erase" || o.op === "write")).toBe(false);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", notice: expect.stringContaining("restarted") });
  });

  it.each([true, false])("a file for another board is refused before erase (installed identified: %s)", async (named) => {
    const { c, fake } = make({}, new FakePicoboot(), named);
    c.loadFile("x.uf2", patternUf2(4096, false, "pico_link_hw"));
    await c.start();
    if (!named) await c.confirmAndInstall("pimoroni_plus2w");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board", message: expect.stringContaining("different board") });
    expect(fake.ops.some((o) => o.op === "erase" || o.op === "write")).toBe(false);
  });

  it("a file naming no board needs a choice even on an identified board, and cannot contradict it", async () => {
    const { c, fake } = make();
    c.loadFile("x.uf2", patternUf2(4096));
    await c.start();
    expect(c.state.getSnapshot()).toMatchObject({ kind: "needConfirm", why: "file" });
    await c.confirmAndInstall("pico_link_hw");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board" });
    expect(fake.ops.some((o) => o.op === "erase")).toBe(false);
  });

  it("an unidentifiable installed board asks for confirmation, then installs", async () => {
    const { c, fake } = make({}, new FakePicoboot(), false);
    c.loadFile("x.uf2", patternUf2(4096, false, PIM));
    await c.start();
    expect(kind(c)).toBe("needConfirm");
    expect(fake.ops.some((o) => o.op === "erase")).toBe(false);
    await c.confirmAndInstall("pimoroni_plus2w");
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
  const PIMORONI = "pimoroni_pico_plus2_w_rp2350";
  const images = () => ({ pimoroni_plus2w: patternUf2(4096, false, PIMORONI), pico_link_hw: patternUf2(8192, false, "pico_link_hw") });

  /** Records the order of downloads and hardware touches. `installed` null = unidentified board. */
  async function makeLatest(installed: string | null = PIMORONI, over: Partial<UpdateEnv> = {}, release: Parameters<typeof fakeRelease>[0] = images(), corrupt?: string) {
    const events: string[] = [];
    const fetchFn = await fakeRelease(release, { events, corrupt });
    const fake = new FakePicoboot();
    if (installed) fake.installBoardName(installed);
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
  const written = (fake: FakePicoboot) => fake.ops.filter((o) => o.op === "write").reduce((n, o) => n + o.len, 0);
  const downloads = ["download pico_link.uf2", "download pico_link-hw.uf2"];

  it.each([
    [PIMORONI, "pimoroni_plus2w", 4096],
    ["pico_link_hw", "pico_link_hw", 8192],
  ])("installed %s: downloads both, reboots, writes its own image", async (installed, board, bytes) => {
    const { c, fake, events } = await makeLatest(installed);
    await c.start(true);
    expect(events).toEqual([...downloads, "reboot"]);
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board });
    expect(written(fake)).toBe(bytes);
    expect(fake.rebooted).toBe(true);
  });

  it.each([null, "usbpods_universal"])("unidentified board (%s): writes nothing until one is chosen", async (installed) => {
    const { c, fake } = await makeLatest(installed);
    await c.start(true);
    expect(c.state.getSnapshot()).toEqual({ kind: "needConfirm", why: "board", boards: ["pimoroni_plus2w", "pico_link_hw"], chip: "rp2350b" });
    expect(fake.ops.some((o) => o.op === "erase" || o.op === "write")).toBe(false);
    await c.confirmAndInstall("pico_link_hw");
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pico_link_hw" });
    expect(written(fake)).toBe(8192);
  });

  it.each([
    [PIMORONI, "pimoroni_plus2w", 4096, false],
    ["pico_link_hw", "pico_link_hw", 8192, false],
    [null, "pimoroni_plus2w", 4096, true],
    [null, "pico_link_hw", 8192, true],
  ] as const)("interrupted write then Resume reuses the board without asking (installed %s -> %s)", async (installed, board, bytes, asks) => {
    const big = {
      pimoroni_plus2w: patternUf2(3 * 4096, false, PIMORONI),
      pico_link_hw: patternUf2(4 * 4096, false, "pico_link_hw"),
    };
    const { c, fake } = await makeLatest(installed, {}, big);
    fake.failWriteAt = 0x10001000;
    await c.start(true);
    if (asks) await c.confirmAndInstall(board);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "other" });
    await c.resume(); // fails again: the answer must survive a second attempt too
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed" });
    fake.failWriteAt = null;
    fake.ops.length = 0;
    await c.resume();
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board });
    expect(written(fake)).toBe(bytes + 2 * 4096);
  });

  const withPico2 = () => ({ ...images(), pico2_w: patternUf2(3 * 4096, false, "pico2_w") });

  it("installed Pico 2 W: writes the Pico 2 W image and nothing else", async () => {
    const { c, fake } = await makeLatest("pico2_w", {}, withPico2());
    fake.numGpios = 30;
    await c.start(true);
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pico2_w" });
    expect(written(fake)).toBe(3 * 4096);
  });

  it("installed Pico 2 W and a release without its image: never falls back to another board's", async () => {
    const { c, fake } = await makeLatest("pico2_w");
    await c.start(true);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board" });
    await c.confirmAndInstall("pico_link_hw");
    expect(fake.ops.some((o) => o.op === "erase" || o.op === "write")).toBe(false);
  });

  it("an identified board the release has no image for is refused before erase", async () => {
    const { c, fake } = await makeLatest("pico_link_hw", {}, { pimoroni_plus2w: images().pimoroni_plus2w });
    await c.start(true);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board", message: expect.stringContaining("no image for this board") });
    expect(fake.ops.some((o) => o.op === "erase")).toBe(false);
  });

  it("opens the running-board chooser before downloading", async () => {
    const { c, events } = await makeLatest();
    await c.startFromRunning(true);
    expect(events).toEqual(["choose-running", ...downloads, "reboot"]);
  });

  it.each([
    ["a corrupt download of the other board's image", images(), "pico_link-hw.uf2", /checksum.*not changed/],
    ["a mislabelled image", { pimoroni_plus2w: images().pico_link_hw }, undefined, /different board.*not changed/],
  ])("%s leaves the board untouched", async (_n, release, corrupt, message) => {
    const { c, fake, events } = await makeLatest(PIMORONI, {}, release, corrupt);
    await c.start(true);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", error: expect.stringMatching(message) });
    expect(events).not.toContain("reboot");
    expect(fake.ops).toEqual([]);
  });

  it("a cancelled chooser downloads nothing", async () => {
    const { c, events } = await makeLatest(PIMORONI, {
      findBootrom: async () => null,
      chooseBootrom: async () => {
        throw new DOMException("none", "NotFoundError");
      },
    });
    await c.startFromBootsel(true);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "idle", error: expect.stringContaining("No board was chosen") });
    expect(events).toEqual([]);
  });
});

// Bead pico-link-g40i.15: the chip is read over PICOBOOT and a mismatch is a warning the user answers.
describe("UpdateController, chip package", () => {
  const PIMORONI = "pimoroni_pico_plus2_w_rp2350";
  const release = () => ({
    pimoroni_plus2w: patternUf2(4096, false, PIMORONI),
    pico_link_hw: patternUf2(2 * 4096, false, "pico_link_hw"),
    pico2_w: patternUf2(3 * 4096, false, "pico2_w"),
  });

  async function on(installed: string | null, numGpios: number | null, images: Parameters<typeof fakeRelease>[0] = release()) {
    const fake = new FakePicoboot();
    fake.numGpios = numGpios;
    if (installed) fake.installBoardName(installed);
    const env: UpdateEnv = {
      runningDevice: () => dev,
      requestBootsel: async () => {},
      chooseRunning: async () => dev,
      findBootrom: async () => dev,
      chooseBootrom: async () => dev,
      openPicoboot: async () => fake,
    };
    const c = new UpdateController(env, { bootromPollMs: 1, bootromPollTries: 3, fetchFn: await fakeRelease(images) });
    await c.refreshLatest();
    return { c, fake };
  }
  const touched = (fake: FakePicoboot) => fake.ops.some((o) => o.op === "erase" || o.op === "write");
  const written = (fake: FakePicoboot) => fake.ops.filter((o) => o.op === "write").reduce((n, o) => n + o.len, 0);
  const PICO2_ON_PIM = { kind: "needChip", chip: "rp2350a", installed: "pimoroni_plus2w", switchTo: ["pico2_w"], keep: "pimoroni_plus2w" };

  it.each([
    ["pico2_w", 3 * 4096],
    ["pimoroni_plus2w", 4096],
  ] as const)("a Pico 2 W running the Pimoroni build is warned before any write, then writes what was picked (%s)", async (pick, bytes) => {
    const { c, fake } = await on(PIMORONI, 30);
    await c.start(true);
    expect(c.state.getSnapshot()).toEqual(PICO2_ON_PIM);
    expect(touched(fake)).toBe(false);
    await c.chooseChip(pick);
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: pick });
    expect(written(fake)).toBe(bytes);
  });

  it("an RP2350B running the Pico 2 W build is offered both RP2350B images", async () => {
    const { c, fake } = await on("pico2_w", 48);
    await c.start(true);
    expect(c.state.getSnapshot()).toEqual({ kind: "needChip", chip: "rp2350b", installed: "pico2_w", switchTo: ["pimoroni_plus2w", "pico_link_hw"], keep: "pico2_w" });
    await c.chooseChip("pico_link_hw");
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pico_link_hw" });
    expect(written(fake)).toBe(2 * 4096);
  });

  it("a blank board: the pick is checked against the chip too", async () => {
    const { c, fake } = await on(null, 30);
    await c.start(true);
    expect(c.state.getSnapshot()).toMatchObject({ kind: "needConfirm", why: "board", chip: "rp2350a" });
    await c.confirmAndInstall("pimoroni_plus2w");
    expect(c.state.getSnapshot()).toEqual({ ...PICO2_ON_PIM, installed: null });
    expect(touched(fake)).toBe(false);
    await c.chooseChip("pico2_w");
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pico2_w" });
  });

  it("a release without a Pico 2 W image offers only keeping", async () => {
    const { pimoroni_plus2w, pico_link_hw } = release();
    const { c } = await on(PIMORONI, 30, { pimoroni_plus2w, pico_link_hw });
    await c.start(true);
    expect(c.state.getSnapshot()).toEqual({ ...PICO2_ON_PIM, switchTo: [] });
  });

  it("a Pico 2 W file on a Pico 2 W running the Pimoroni build is offered, not refused", async () => {
    const { c, fake } = await on(PIMORONI, 30);
    c.loadFile("p2.uf2", patternUf2(4096, false, "pico2_w"));
    await c.start();
    expect(c.state.getSnapshot()).toEqual({ ...PICO2_ON_PIM, keep: null });
    expect(touched(fake)).toBe(false);
    await c.chooseChip("pico2_w");
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pico2_w" });
  });

  it("a Pimoroni file on a Pico 2 W offers only keeping it", async () => {
    const { c } = await on(PIMORONI, 30);
    c.loadFile("pim.uf2", patternUf2(4096, false, PIMORONI));
    await c.start();
    expect(c.state.getSnapshot()).toEqual({ ...PICO2_ON_PIM, switchTo: [] });
    await c.chooseChip("pimoroni_plus2w");
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pimoroni_plus2w" });
  });

  it.each([
    ["the installed firmware fits the chip and the file does not", PIMORONI, 48, "pico2_w"],
    ["neither fits each other but both fit an RP2350B", PIMORONI, 48, "pico_link_hw"],
    ["a wrong-for-chip install and a file that is wrong too", "pico2_w", 48, "pico2_w_other"],
    ["the chip is unreadable", PIMORONI, null, "pico2_w"],
    ["the OTP row holds neither 30 nor 48", PIMORONI, 0, "pico2_w"],
  ] as const)("the board guard is not weakened: %s", async (_n, installed, gpios, file) => {
    const { c, fake } = await on(installed === "pico2_w" ? "pico_link_hw" : installed, gpios);
    c.loadFile("x.uf2", patternUf2(4096, false, file === "pico2_w_other" ? "pimoroni_pico_plus2_w_rp2350_x" : file));
    await c.start();
    const s = c.state.getSnapshot();
    if (s.kind === "needConfirm") await c.confirmAndInstall("pimoroni_plus2w");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board" });
    expect(touched(fake)).toBe(false);
  });

  it("a chip choice never lets another board's image through", async () => {
    const { c, fake } = await on(PIMORONI, 48);
    c.loadFile("x.uf2", patternUf2(4096, false, "pico_link_hw"));
    await c.chooseChip("pico_link_hw");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "board" });
    expect(touched(fake)).toBe(false);
  });

  it("a later board pick overrides an earlier chip pick", async () => {
    const first = new FakePicoboot();
    first.numGpios = 30;
    first.installBoardName(PIMORONI);
    const blank = new FakePicoboot();
    let current = first;
    const env: UpdateEnv = {
      runningDevice: () => dev,
      requestBootsel: async () => {},
      chooseRunning: async () => dev,
      findBootrom: async () => dev,
      chooseBootrom: async () => dev,
      openPicoboot: async () => current,
    };
    const c = new UpdateController(env, { bootromPollMs: 1, bootromPollTries: 3, fetchFn: await fakeRelease(release()) });
    await c.refreshLatest();
    await c.start(true);
    expect(c.state.getSnapshot()).toEqual(PICO2_ON_PIM);
    current = blank;
    await c.chooseChip("pico2_w");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "needConfirm" });
    await c.confirmAndInstall("pimoroni_plus2w");
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pimoroni_plus2w" });
    expect(written(blank)).toBe(4096);
  });

  it("a file naming no board, said to be for the Pico 2 W, can be installed over the Pimoroni build", async () => {
    const { c, fake } = await on(PIMORONI, 30);
    c.loadFile("x.uf2", patternUf2(4096));
    await c.start();
    await c.confirmAndInstall("pico2_w");
    expect(c.state.getSnapshot()).toEqual({ ...PICO2_ON_PIM, keep: null });
    expect(touched(fake)).toBe(false);
    await c.chooseChip("pico2_w");
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pico2_w" });
  });

  it.each([null, 0])("an unreadable chip (%s) behaves as before", async (gpios) => {
    const { c, fake } = await on(PIMORONI, gpios);
    await c.start(true);
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pimoroni_plus2w" });
    // The refused read stalls the endpoints: the interface is reset again before the next command.
    expect(fake.ops.filter((o) => o.op === "reset")).toHaveLength(gpios === null ? 2 : 1);
  });

  it("an interrupted switch resumes with the same pick, without asking again", async () => {
    const { c, fake } = await on(PIMORONI, 30);
    fake.failWriteAt = 0x10001000;
    await c.start(true);
    await c.chooseChip("pico2_w");
    expect(c.state.getSnapshot()).toMatchObject({ kind: "failed", reason: "other" });
    fake.failWriteAt = null;
    await c.resume();
    expect(c.state.getSnapshot()).toEqual({ kind: "done", board: "pico2_w" });
  });
});
