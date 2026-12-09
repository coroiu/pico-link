// @vitest-environment node
import { describe, expect, it } from "vitest";
import { EspRomClient } from "./client";
import { FakeEspRom, FAKE_ESP_FLASH_SIZE } from "./fakeEspRom";
import { FakeUpdaterPipe } from "./fakeUpdaterPipe";
import { compareController, identifyController } from "./identify";
import { EspRomError } from "./protocol";
import { checkRelease, parseEsp32Entry } from "./manifest";
import type { EspSegment } from "./manifest";
import { makeApp, makeRelease } from "./testImages";
import { UpdaterError, UpdaterLink } from "./updaterLink";

const RP_BAUD = 3_000_000;

async function bundled(app?: Uint8Array, version?: string) {
  const { files, json } = await makeRelease(app);
  // A release whose manifest names the app it carries.
  const m = version ? /^pl-ctrl \d+\.\d+\.\d+ b(\d+) sco(\d)$/.exec(version) : null;
  const entry = parseEsp32Entry(version && m ? { ...json, version, hci_baud: Number(m[1]), sco: Number(m[2]) } : json)!;
  return { entry, segments: await checkRelease(entry, files) };
}

function install(fake: FakeEspRom, segments: readonly EspSegment[]): void {
  for (const s of segments) fake.flash.set(s.data, s.offset);
}

/** The whole stack: client -> UpdaterLink -> wire fake -> FakeEspRom. */
function stack(rom = new FakeEspRom()) {
  const pipe = new FakeUpdaterPipe(rom);
  const link = new UpdaterLink(pipe, { sleep: async () => {} });
  return { rom, pipe, link, client: new EspRomClient(link) };
}

/** What a read-only identify must never leave behind. */
function expectUntouched(rom: FakeEspRom, before: Uint8Array): void {
  expect(rom.ops.filter((o) => o.op === "begin" || o.op === "data" || o.op === "precheck")).toEqual([]);
  expect(Buffer.from(rom.flash).equals(before)).toBe(true); // not toEqual: 2 MB element-wise is seconds
  expect(rom.flash.length).toBe(FAKE_ESP_FLASH_SIZE);
}

describe("identifyController", () => {
  it("reads the installed version and says current for the bundled one", async () => {
    const { entry, segments } = await bundled();
    const { rom, link, client } = stack();
    install(rom, segments);
    const before = rom.flash.slice();
    await link.straps("download");
    const id = await identifyController(client, entry);
    expect(id).toMatchObject({ source: "app_desc", chipMagic: 0x00f01d83, bootloaderPresent: true, partitionTablePresent: true, appPresent: true });
    expect(id.installed).toMatchObject({ version: "pl-ctrl 1.1.0 b3000000 sco1", projectName: "controller_hci_uart", parsed: { semver: "1.1.0", hciBaud: 3_000_000, sco: 1 } });
    const r = compareController(id, entry, RP_BAUD);
    expect(r).toMatchObject({ verdict: "current", installedVersion: "pl-ctrl 1.1.0 b3000000 sco1", bundledVersion: "pl-ctrl 1.1.0 b3000000 sco1" });
    expect(r.bundledProblem).toBeUndefined();
    expectUntouched(rom, before);
  });

  it("is read-only on the wire: only SYNC, READ_REG, SPI setup, READ_FLASH_SLOW and MD5 ops", async () => {
    const { entry, segments } = await bundled();
    const { rom, link, client, pipe } = stack();
    install(rom, segments);
    await link.straps("download");
    await identifyController(client, entry);
    const ops = pipe.log.filter((l) => l.request === 0x11).length;
    expect(ops).toBeGreaterThan(5);
    expect(rom.ops.map((o) => o.op)).toEqual([]); // no md5 either: the version came from app_desc
  });

  it("reports a different Pico Link version", async () => {
    const { entry } = await bundled();
    const old = await bundled(await makeApp("pl-ctrl 1.0.0 b3000000 sco0"), "pl-ctrl 1.0.0 b3000000 sco0");
    const { rom, link, client } = stack();
    install(rom, old.segments);
    await link.straps("download");
    const r = compareController(await identifyController(client, entry), entry, RP_BAUD);
    expect(r).toMatchObject({ verdict: "different", installedVersion: "pl-ctrl 1.0.0 b3000000 sco0" });
  });

  it("flags an installed controller whose baud is not the board firmware's", async () => {
    const { entry } = await bundled();
    const slow = await bundled(await makeApp("pl-ctrl 1.1.0 b921600 sco1"), "pl-ctrl 1.1.0 b921600 sco1");
    const { rom, link, client } = stack();
    install(rom, slow.segments);
    await link.straps("download");
    expect(compareController(await identifyController(client, entry), entry, RP_BAUD).verdict).toBe("baud-mismatch");
  });

  it("calls an app of another project foreign, and an erased one empty", async () => {
    const { entry } = await bundled();
    const a = stack();
    a.rom.flash.set(await makeApp("pl-ctrl 1.1.0 b3000000 sco1", "something_else"), 0x10000);
    await a.link.straps("download");
    expect(compareController(await identifyController(a.client, entry), entry, RP_BAUD).verdict).toBe("foreign");

    const b = stack();
    await b.link.straps("download");
    const id = await identifyController(b.client, entry);
    expect(id).toMatchObject({ appPresent: false, bootloaderPresent: false, partitionTablePresent: false, installed: null });
    expect(compareController(id, entry, RP_BAUD).verdict).toBe("empty");
  });

  it("flags a bundled controller that does not pair with the board firmware", async () => {
    const { entry, segments } = await bundled();
    const { rom, link, client } = stack();
    install(rom, segments);
    await link.straps("download");
    const r = compareController(await identifyController(client, entry), entry, 921_600);
    expect(r.bundledProblem).toMatch(/do not match/);
    expect(r.verdict).toBe("baud-mismatch"); // the installed controller is 3 Mbaud too
  });

  it("falls back to MD5 against the bundle when the ROM has no READ_FLASH_SLOW", async () => {
    const { entry, segments } = await bundled();
    const same = stack();
    same.rom.noReadSlow = true;
    install(same.rom, segments);
    await same.link.straps("download");
    const id = await identifyController(same.client, entry);
    expect(id).toMatchObject({ source: "md5", md5MatchesBundled: true });
    expect(compareController(id, entry, RP_BAUD).verdict).toBe("current");

    const other = stack();
    other.rom.noReadSlow = true;
    const old = await bundled(await makeApp("pl-ctrl 1.0.0 b3000000 sco0"), "pl-ctrl 1.0.0 b3000000 sco0");
    install(other.rom, old.segments);
    await other.link.straps("download");
    const id2 = await identifyController(other.client, entry);
    expect(id2).toMatchObject({ source: "none", installed: null, md5MatchesBundled: false });
    expect(compareController(id2, entry, RP_BAUD).verdict).toBe("unknown");
    expect(other.rom.ops.every((o) => o.op === "md5")).toBe(true);
  });

  it("refuses a chip that is not an ESP32", async () => {
    const { client, link, rom } = stack();
    rom.chipMagic = 0x6921506f;
    await link.straps("download");
    await expect(identifyController(client)).rejects.toThrow(/not an ESP32/);
  });
});

describe("UpdaterLink", () => {
  it("refuses ROM commands until the download straps are set", async () => {
    const { client } = stack();
    await expect(client.sync()).rejects.toMatchObject({ code: 25 });
  });

  it("polls past BUSY and maps proxy refusals to UpdaterError", async () => {
    const { link, pipe, client } = stack();
    pipe.busyPolls = 4;
    await link.straps("download");
    await client.sync();
    const polls = pipe.log.filter((l) => l.request === 0x12).length;
    expect(polls).toBeGreaterThanOrEqual(5);
    const flashEndReboot = new Uint8Array([0, 0x04, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    await expect(link.transfer(flashEndReboot, 1000)).rejects.toBeInstanceOf(UpdaterError);
    await expect(link.transfer(flashEndReboot, 1000)).rejects.toMatchObject({ code: 2 });
  });

  it("passes a ROM failure through as the ROM's own error", async () => {
    const { client, link } = stack();
    await link.straps("download");
    await client.connect();
    await expect(client.flashData(new Uint8Array(1024), 0)).rejects.toBeInstanceOf(EspRomError); // no FLASH_BEGIN first
  });

  it("rejects a status in an unknown format", async () => {
    const { link, pipe } = stack();
    pipe.statusVer = 7;
    await expect(link.status()).rejects.toThrow(/compatible updater/);
    pipe.statusVer = 1;
    expect(await link.status()).toMatchObject({ ver: 1, hasEsp32: true });
  });
});
