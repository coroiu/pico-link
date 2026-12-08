// @vitest-environment node
import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { parseManifest } from "../sources";
import { EspRomClient, flashBlock } from "./client";
import { FakeEspRom, FakeProxyRefusal } from "./fakeEspRom";
import { EspVerifyError, flashController, type EspProgress } from "./flashController";
import { APP_DESC_OFFSET, EspImageError, checkImage, parseAppDesc, parseControllerVersion } from "./image";
import { checkBaudPair, checkRelease, fetchRelease, parseEsp32Entry } from "./manifest";
import { md5Hex } from "./md5";
import * as P from "./protocol";
import { makeApp, makeImage, makeRelease, makeTable } from "./testImages";

async function release(app?: Uint8Array) {
  const { files, json } = await makeRelease(app);
  const entry = parseEsp32Entry(json)!;
  return { files, json, entry, segments: await checkRelease(entry, files) };
}

const setup = () => {
  const fake = new FakeEspRom();
  return { fake, client: new EspRomClient(fake) };
};

const begins = (fake: FakeEspRom) => fake.ops.flatMap((o) => (o.op === "begin" ? [o.offset] : []));

describe("md5", () => {
  it("matches node across padding boundaries", () => {
    for (const n of [0, 1, 55, 56, 63, 64, 65, 1000]) {
      const data = Uint8Array.from({ length: n }, (_, i) => (i * 7) & 0xff);
      expect(md5Hex(data)).toBe(createHash("md5").update(data).digest("hex"));
    }
  });
});

describe("protocol", () => {
  it("encodes a command packet", () => {
    expect([...P.encodeCommand(P.OP_READ_REG, P.words(P.CHIP_MAGIC_REG), 0x1234)]).toEqual([0, 0x0a, 4, 0, 0x34, 0x12, 0, 0, 0, 0x10, 0, 0x40]);
  });
  it("checksums from 0xef", () => {
    expect(P.checksum(new Uint8Array([1, 2]))).toBe(0xef ^ 1 ^ 2);
  });
  it("reports the ROM error code, with or without data", () => {
    const bad = new Uint8Array([1, 0x13, 4, 0, 0, 0, 0, 0, 1, 0x06, 0, 0]);
    expect(() => P.parseReply(0x13, bad, 32)).toThrow(/0x6/);
    expect(() => P.parseReply(0x08, bad)).toThrow(/waiting/);
  });
});

describe("client", () => {
  it("retries SYNC and rejects another chip", async () => {
    const { fake, client } = setup();
    fake.deafSyncs = 3;
    await client.connect();
    fake.chipMagic = 0x7c6;
    await expect(client.connect()).rejects.toThrow(/not an ESP32/);
  });
  it("gives up when the ROM never answers", async () => {
    const { fake, client } = setup();
    fake.deafSyncs = 100;
    await expect(client.connect()).rejects.toThrow(/timeout/);
  });
  it("reads the app description with READ_FLASH_SLOW", async () => {
    const { fake, client } = setup();
    const app = await makeApp();
    fake.flash.set(app, 0x10000);
    await client.connect();
    const desc = parseAppDesc(await client.readFlash(0x10000 + APP_DESC_OFFSET, 256));
    expect(desc).toMatchObject({ version: "pl-ctrl 1.1.0 b3000000 sco1", projectName: "controller_hci_uart", idfVersion: "v5.4" });
    fake.noReadSlow = true;
    await expect(client.readFlash(0x10000, 4)).rejects.toMatchObject({ code: P.ROM_INVALID_MESSAGE });
  });
  it("is refused ops and regions the proxy does not allow", async () => {
    const { fake, client } = setup();
    await client.connect();
    for (const op of [0x05, 0x06, 0x07, 0x09]) {
      await expect(fake.transfer(P.encodeCommand(op, P.words(0)))).rejects.toBeInstanceOf(FakeProxyRefusal);
    }
    await expect(fake.transfer(P.encodeCommand(P.OP_FLASH_END, P.words(0)))).rejects.toBeInstanceOf(FakeProxyRefusal);
    await expect(client.flashBegin(0x9000, 0x400)).rejects.toBeInstanceOf(FakeProxyRefusal);
    await expect(client.flashBegin(0x10000, 0x400)).rejects.toThrow(/precheck/);
  });
});

describe("images and manifest", () => {
  it("accepts a good release and sorts segments into write order", async () => {
    const { json } = await makeRelease();
    const entry = parseEsp32Entry({ ...json, sco: true, segments: [...json.segments].reverse() })!;
    expect(entry.segments.map((s) => s.offset)).toEqual([0x1000, 0x8000, 0x10000]);
    expect(entry.sco).toBe(1);
  });
  it("rejects an incomplete or out-of-region entry", async () => {
    const { json } = await makeRelease();
    const [a, b, c] = json.segments;
    for (const segments of [[a, b], [a, b, b], [a, b, { ...c, offset: 0x20000 }], [{ ...a, size: 0x8000 }, b, c], [a, b, { ...c, file: "../x.bin" }]]) {
      expect(parseEsp32Entry({ ...json, segments })).toBeNull();
    }
    expect(parseEsp32Entry({ ...json, hci_baud: "3000000" })).toBeNull();
  });
  it("is read from the custom board's manifest entry", async () => {
    const { json } = await makeRelease();
    const board = { file: "a.uf2", sha256: "0".repeat(64), size: 1, version: "v1" };
    const parsed = parseManifest({ release: "v1", boards: { pico_link_hw: { ...board, hci_baud: 3_000_000, esp32: json }, pimoroni_plus2w: board } })!;
    const hw = parsed.boards.pico_link_hw!;
    expect(() => checkBaudPair(hw.hciBaud, hw.esp32!)).not.toThrow();
    expect(() => checkBaudPair(921_600, hw.esp32!)).toThrow(/match/);
    expect(() => checkBaudPair(undefined, hw.esp32!)).toThrow(EspImageError);
    expect(parsed.boards.pimoroni_plus2w).toEqual(board);
  });
  it("rejects damaged or foreign images", async () => {
    const good = await makeImage(new Uint8Array(100).fill(3));
    await expect(checkImage(good, "app")).resolves.toBeUndefined();
    const flip = (at: number) => {
      const c = good.slice();
      c[at] ^= 1;
      return c;
    };
    await expect(checkImage(flip(0), "app")).rejects.toThrow(/not an ESP image/);
    await expect(checkImage(flip(40), "app")).rejects.toThrow(/checksum/);
    await expect(checkImage(flip(good.length - 1), "app")).rejects.toThrow(/SHA-256/);
    await expect(checkImage(good.subarray(0, 60), "app")).rejects.toThrow(/truncated/);
    await expect(checkImage(await makeImage(new Uint8Array(16), 9), "app")).rejects.toThrow(/different chip/);
  });
  it("rejects files that are not what the manifest or the project says", async () => {
    const { files, entry } = await release();
    await expect(checkRelease(entry, [files[0], files[1], files[0]])).rejects.toThrow(/does not match/);
    for (const [app, why] of [
      [await makeApp(undefined, "hello_world"), /different project/],
      [await makeApp("v5.4-dirty"), /no Pico Link version/],
      [await makeApp("pl-ctrl 1.1.0 b921600 sco1"), /not the version/],
    ] as const) {
      await expect(release(app)).rejects.toThrow(why);
    }
    const small = await makeRelease();
    small.files[1] = makeTable(16);
    small.json.segments[1] = { ...small.json.segments[1], sha256: createHash("sha256").update(small.files[1]).digest("hex"), md5: md5Hex(small.files[1]) };
    await expect(checkRelease(parseEsp32Entry(small.json)!, small.files)).rejects.toThrow(/does not fit/);
  });
  it("downloads and verifies the three files", async () => {
    const { files, entry } = await release();
    const fetchFn = (async (url: string) => new Response(files[Number(/s(\d)\.bin$/.exec(url)![1])].slice())) as unknown as typeof fetch;
    expect((await fetchRelease(entry, fetchFn)).map((s) => s.size)).toEqual(files.map((f) => f.length));
  });
  it("parses the version token", () => {
    expect(parseControllerVersion("pl-ctrl 1.2.3 b921600 sco0")).toEqual({ semver: "1.2.3", hciBaud: 921600, sco: 0 });
    expect(parseControllerVersion("1.2.3")).toBeNull();
  });
});

describe("flashController", () => {
  it("writes a blank chip, prechecking before the first erase", async () => {
    const { segments } = await release();
    const { fake, client } = setup();
    const progress: EspProgress[] = [];
    const result = await flashController(client, segments, { onProgress: (p) => progress.push(p) });
    expect(result).toEqual({ written: ["bootloader", "partition table", "app"], skipped: [] });
    expect(begins(fake)).toEqual([0x1000, 0x8000, 0x10000]);
    expect(fake.ops.findIndex((o) => o.op === "precheck")).toBeLessThan(fake.ops.findIndex((o) => o.op === "begin"));
    for (const s of segments) expect(fake.flash.slice(s.offset, s.offset + s.size)).toEqual(s.data);
    const last = progress.at(-1)!;
    expect(last.done).toBe(last.total);
  });
  it("skips regions that already match, unless forced", async () => {
    const { segments } = await release();
    const { fake, client } = setup();
    for (const s of segments) fake.flash.set(s.data, s.offset);
    expect((await flashController(client, segments)).written).toEqual([]);
    expect(begins(fake)).toEqual([]);
    expect((await flashController(client, segments, { force: true })).written).toHaveLength(3);
  });
  it("resumes after a pulled cable by writing only what is wrong", async () => {
    const { segments } = await release();
    const { fake, client } = setup();
    fake.pullAt = 0x10000 + 2048;
    await expect(flashController(client, segments)).rejects.toThrow(/cable/);
    fake.pullAt = null;
    expect(await flashController(client, segments)).toEqual({ written: ["app"], skipped: ["bootloader", "partition table"] });
  });
  it("leaves the chip untouched when the RP refuses the app", async () => {
    const { segments } = await release();
    const { fake, client } = setup();
    fake.rpBaud = 921_600;
    await expect(flashController(client, segments)).rejects.toBeInstanceOf(FakeProxyRefusal);
    expect(begins(fake)).toEqual([]);
  });
  it("retries a rejected block", async () => {
    const { segments } = await release();
    const { fake, client } = setup();
    fake.rejectData = 2;
    await expect(flashController(client, segments)).resolves.toBeDefined();
  });
  it("retries a segment twice on MD5 mismatch, then fails", async () => {
    const { segments } = await release();
    const ok = setup();
    ok.fake.corruptAt = 0x10010;
    ok.fake.corruptWrites = 2;
    await flashController(ok.client, segments);
    expect(begins(ok.fake).filter((o) => o === 0x10000)).toHaveLength(3);

    const bad = setup();
    bad.fake.corruptAt = 0x1010;
    bad.fake.corruptWrites = 3;
    await expect(flashController(bad.client, segments)).rejects.toBeInstanceOf(EspVerifyError);
    expect(begins(bad.fake)).toEqual([0x1000, 0x1000, 0x1000]);
  });
  it("pads the last block with erased bytes", () => {
    expect([...flashBlock(new Uint8Array([1, 2]), 0).slice(0, 4)]).toEqual([1, 2, 0xff, 0xff]);
  });
});
