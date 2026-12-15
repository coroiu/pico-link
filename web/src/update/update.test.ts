import { describe, expect, it } from "vitest";
import { FlashGuard, GuardError, PERSIST_STORE_START } from "./guard";
import { parseUf2, Uf2Error } from "./uf2";
import { isDisconnectError, PicobootClient } from "./picoboot";
import type { PicobootLink } from "./picoboot";
import { FakePicoboot } from "./fakePicoboot";
import { applyImage, assertImageMatchesSelection, UpdateError } from "./flash";
import type { UpdateProgress } from "./flash";
import { boardFromName } from "./binaryInfo";
import { makeUf2, patternUf2 } from "./testUf2";
import { changelogBetween, fetchHostedImage, fetchManifest, parseChangelog, parseManifest, sha256Hex } from "./sources";

describe("uf2", () => {
  it("skips absolute blocks and builds a contiguous image", () => {
    const img = parseUf2(patternUf2(8192));
    expect(img.base).toBe(0x10000000);
    expect(img.data.length).toBe(8192);
    expect(img.skippedAbsolute).toBe(1);
  });
  it("fills gaps with 0xFF", () => {
    const img = parseUf2(makeUf2([{ addr: 0x10000000, payload: new Uint8Array(256).fill(1) }, { addr: 0x10000200, payload: new Uint8Array(256).fill(2) }]));
    expect(img.data.length).toBe(0x300);
    expect(img.data[0x100]).toBe(0xff);
    expect(img.data[0x200]).toBe(2);
  });
  it("rejects bad magic, bad size and foreign families", () => {
    const good = patternUf2(256, false);
    const bad = good.slice();
    bad[0] ^= 1;
    expect(() => parseUf2(bad)).toThrow(Uf2Error);
    expect(() => parseUf2(good.subarray(0, 100))).toThrow(Uf2Error);
    expect(() => parseUf2(makeUf2([{ addr: 0x10000000, payload: new Uint8Array(256), family: 0xe48bff56 }]))).toThrow(/RP2350/);
  });
});

describe("FlashGuard", () => {
  const g = new FlashGuard();
  it("allows image sectors", () => {
    expect(() => g.check("erase", 0x10000000, 4096)).not.toThrow();
    expect(() => g.check("write", 0x10000100, 256)).not.toThrow();
    expect(() => g.check("erase", 0x103ff000, 4096)).not.toThrow();
  });
  it("refuses the 4 MB board's persist store, which sits inside the app range", () => {
    const g = new FlashGuard();
    for (const addr of [0x103fc000, 0x103fd000, 0x103fe000]) expect(() => g.check("erase", addr, 4096)).toThrow(/persist store/);
  });
  it("refuses the persist store, both sectors, any overlap", () => {
    for (const [a, l] of [[PERSIST_STORE_START, 4096], [PERSIST_STORE_START + 4096, 4096], [PERSIST_STORE_START - 4096, 3 * 4096], [0x10ffe000, 256]] as const) {
      expect(() => g.check("erase", a, Math.max(l, 4096))).toThrow(GuardError);
    }
    expect(() => g.check("write", PERSIST_STORE_START, 256)).toThrow(/persist store/);
  });
  it("store refusal holds even if an allowed range were widened", () => {
    const wide = new FlashGuard([{ start: 0x10000000, end: 0x11000000, name: "everything" }]);
    expect(() => wide.check("erase", PERSIST_STORE_START, 4096)).toThrow(GuardError);
    expect(() => wide.check("erase", 0x10fff000, 4096)).not.toThrow(); // outside the store, in the widened range
  });
  it("refuses outside the image range, unaligned and empty", () => {
    expect(() => g.check("erase", 0x10400000, 4096)).toThrow(/outside/);
    expect(() => g.check("write", 0x10ffff00, 256)).toThrow(GuardError);
    expect(() => g.check("erase", 0x10000100, 4096)).toThrow(/aligned/);
    expect(() => g.check("write", 0x10000000, 100)).toThrow(/aligned/);
    expect(() => g.check("write", 0x10000000, 0)).toThrow(GuardError);
    expect(() => g.check("erase", 0x0fff0000, 4096)).toThrow(/outside/);
  });
  it("the client enforces the guard before any bus traffic", async () => {
    const dev = new FakePicoboot();
    const c = new PicobootClient(dev, new FlashGuard());
    await expect(c.flashErase(PERSIST_STORE_START, 4096)).rejects.toThrow(GuardError);
    await expect(c.flashWrite(PERSIST_STORE_START, new Uint8Array(256))).rejects.toThrow(GuardError);
    await expect(c.flashWrite(0x103ff000, new Uint8Array(8192))).rejects.toThrow(GuardError);
    expect(dev.ops).toEqual([]);
  });
});

const run = async (dev: FakePicoboot, uf2: Uint8Array, board: "pimoroni_plus2w" | "pico_link_hw" = "pimoroni_plus2w", prog: UpdateProgress[] = [], confirm = true) =>
    applyImage(new PicobootClient(dev, new FlashGuard()), parseUf2(uf2), board, (p) => prog.push(p), { confirmUnknownInstalled: confirm });

describe("applyImage", () => {

  it("writes, verifies, reboots; store untouched; sector 0 erased first and written last", async () => {
    const dev = new FakePicoboot();
    dev.installBoardName("pimoroni_pico_plus2_w_rp2350");
    dev.flash.fill(0x00, 0x4000, 0x8000); // old image garbage in the way
    const uf2 = patternUf2(3 * 4096 + 256);
    const img = parseUf2(uf2);
    const prog: UpdateProgress[] = [];
    await run(dev, uf2, "pimoroni_plus2w", prog);
    expect(dev.flash.subarray(0, img.data.length)).toEqual(img.data);
    // padding of the last sector is erased flash
    expect(dev.flash[img.data.length]).toBe(0xff);
    expect(dev.rebooted).toBe(true);
    const store = dev.flash.subarray(PERSIST_STORE_START - 0x10000000, PERSIST_STORE_START - 0x10000000 + 0x2000);
    expect(store.every((b) => b === 0xa5)).toBe(true);
    const mut = dev.ops.filter((o) => o.op === "erase" || o.op === "write");
    expect(mut[0]).toEqual({ op: "erase", addr: 0x10000000, len: 4096 });
    expect(mut[1]).toEqual({ op: "erase", addr: 0x10001000, len: 4 * 4096 - 4096 });
    const writes = dev.ops.filter((o) => o.op === "write") as Array<{ addr: number }>;
    expect(writes[writes.length - 1].addr).toBe(0x10000000);
    expect(writes.slice(0, -1).every((w) => w.addr >= 0x10001000)).toBe(true);
    // reboot is the last op, after the sector-0 read-back
    expect(dev.ops[dev.ops.length - 1]).toEqual({ op: "reboot" });
    expect(prog.some((p) => p.phase === "writing")).toBe(true);
    expect(prog[prog.length - 1].phase).toBe("rebooting");
  });

  it("body verify mismatch aborts before sector 0 is written and never reboots", async () => {
    const dev = new FakePicoboot();
    dev.corruptWriteAt = 0x10002000 + 5;
    await expect(run(dev, patternUf2(4 * 4096))).rejects.toMatchObject({ kind: "verify", sector0Written: false });
    expect(dev.rebooted).toBe(false);
    expect(dev.ops.some((o) => o.op === "write" && o.addr === 0x10000000)).toBe(false);
  });

  it("sector-0 verify mismatch aborts without reboot", async () => {
    const dev = new FakePicoboot();
    dev.corruptWriteAt = 0x10000010;
    await expect(run(dev, patternUf2(2 * 4096))).rejects.toMatchObject({ kind: "verify", sector0Written: true });
    expect(dev.rebooted).toBe(false);
  });

  it("refuses an image for a different board before any erase", async () => {
    const dev = new FakePicoboot();
    dev.installBoardName("pico_link_hw");
    await expect(run(dev, patternUf2(4096), "pimoroni_plus2w")).rejects.toMatchObject({ kind: "board" });
    expect(dev.ops.some((o) => o.op === "erase")).toBe(false);
  });

  it("proceeds when the installed board is unknown (blank/legacy)", async () => {
    const dev = new FakePicoboot();
    await run(dev, patternUf2(4096));
    expect(dev.rebooted).toBe(true);
  });

  it("refuses an image that is wrong-based, too large, or reaches the store", async () => {
    const dev = new FakePicoboot();
    const wrongBase = makeUf2([{ addr: 0x10001000, payload: new Uint8Array(256).fill(1) }]);
    await expect(run(dev, wrongBase)).rejects.toBeInstanceOf(UpdateError);
    const huge = makeUf2([{ addr: 0x10000000, payload: new Uint8Array(256).fill(1) }, { addr: 0x10ffd000, payload: new Uint8Array(256).fill(1) }]);
    await expect(run(dev, huge)).rejects.toBeInstanceOf(UpdateError);
    expect(dev.ops).toEqual([]);
  });
});

describe("review fixes", () => {
  const client = (link: PicobootLink) => new PicobootClient(link, new FlashGuard());
  const netErr = () => Object.assign(new Error("gone"), { name: "NetworkError" });

  it("rebootToFlash surfaces a real failure, tolerates only a disconnect", async () => {
    const base = new FakePicoboot();
    const stallOut: PicobootLink = { ...base, out: async () => { throw new Error("stall"); }, in: base.in.bind(base), resetInterface: async () => {}, close: async () => {} };
    await expect(client(stallOut).rebootToFlash()).rejects.toThrow("stall");
    const stallIn: PicobootLink = { out: async () => {}, in: async () => { throw new Error("PICOBOOT IN failed: stall"); }, resetInterface: async () => {}, close: async () => {} };
    await expect(client(stallIn).rebootToFlash()).rejects.toThrow(/stall/);
    const goneIn: PicobootLink = { out: async () => {}, in: async () => { throw netErr(); }, resetInterface: async () => {}, close: async () => {} };
    await expect(client(goneIn).rebootToFlash()).resolves.toBeUndefined();
    const goneOut: PicobootLink = { out: async () => { throw netErr(); }, in: async () => new Uint8Array(0), resetInterface: async () => {}, close: async () => {} };
    await expect(client(goneOut).rebootToFlash()).resolves.toBeUndefined();
    expect(isDisconnectError(new Error("x"))).toBe(false);
  });

  it("never reads a zero-length ACK; reads the 64-byte packet size", async () => {
    const dev = new FakePicoboot();
    const lens: number[] = [];
    const spy: PicobootLink = { out: dev.out.bind(dev), in: async (n) => { lens.push(n); return dev.in(n); }, resetInterface: dev.resetInterface.bind(dev), close: dev.close.bind(dev) };
    await applyImage(client(spy), parseUf2(patternUf2(4096)), "pimoroni_plus2w", () => {}, { confirmUnknownInstalled: true });
    expect(lens.length).toBeGreaterThan(0);
    expect(lens.includes(0)).toBe(false);
  });

  it("refuses an image whose own board contradicts the selection, before any bus traffic", async () => {
    const uf2 = patternUf2(4096, false, "pico_link_hw");
    await expect(assertImageMatchesSelection(parseUf2(uf2), "pimoroni_plus2w")).rejects.toMatchObject({ kind: "board" });
    await expect(assertImageMatchesSelection(parseUf2(uf2), "pico_link_hw")).resolves.toBeUndefined();
    const dev = new FakePicoboot();
    await expect(run(dev, uf2, "pimoroni_plus2w")).rejects.toMatchObject({ kind: "board" });
    expect(dev.ops).toEqual([]);
  });

  it("an unreadable installed board needs explicit confirmation before any erase", async () => {
    const dev = new FakePicoboot();
    await expect(run(dev, patternUf2(4096), "pimoroni_plus2w", [], false)).rejects.toMatchObject({ kind: "confirm" });
    expect(dev.ops.some((o) => o.op === "erase")).toBe(false);
    await run(dev, patternUf2(4096), "pimoroni_plus2w", [], true);
    expect(dev.rebooted).toBe(true);
  });

  it("rejects UF2 blocks without a family flag", () => {
    const u = patternUf2(256, false);
    new DataView(u.buffer).setUint32(8, 0, true);
    expect(() => parseUf2(u)).toThrow(/family/);
  });
});

describe("board name and sources", () => {
  it("maps SDK board names", () => {
    expect(boardFromName("pimoroni_pico_plus2_w_rp2350")).toBe("pimoroni_plus2w");
    expect(boardFromName("pico_link_hw")).toBe("pico_link_hw");
    expect(boardFromName("pico2_w")).toBe("pico2_w");
    expect(boardFromName("usbpods_universal")).toBeNull();
    expect(boardFromName(null)).toBeNull();
  });
  it("hosted image must match its sha256 and size", async () => {
    const bytes = new Uint8Array([1, 2, 3]);
    const img = { file: "x.uf2", sha256: await sha256Hex(bytes), size: 3, version: "v1" };
    const urls: string[] = [];
    const ok = (async (u: string) => (urls.push(u), new Response(bytes))) as unknown as typeof fetch;
    expect(await fetchHostedImage(img, ok)).toEqual(bytes);
    expect(urls[0]).toMatch(/firmware\/x\.uf2$/);
    await expect(fetchHostedImage({ ...img, sha256: "00" }, ok)).rejects.toThrow(/checksum/);
    await expect(fetchHostedImage({ ...img, size: 4 }, ok)).rejects.toThrow(/checksum/);
    const gone = (async () => new Response("", { status: 404 })) as unknown as typeof fetch;
    await expect(fetchHostedImage(img, gone)).rejects.toThrow(/404/);
  });

  it("drops malformed manifest entries and never throws on a missing manifest", async () => {
    const good = { file: "pico_link.uf2", sha256: "a".repeat(64), size: 512, version: "v0.2.0" };
    expect(parseManifest({ release: "v0.2.0", boards: { pimoroni_plus2w: good, pico_link_hw: { ...good, file: "../x.uf2" } } })).toEqual({
      release: "v0.2.0",
      boards: { pimoroni_plus2w: good },
    });
    expect(parseManifest("<html>")).toBeNull();
    expect(parseManifest({ release: "v1", boards: {}, licenses: "l.txt" })?.licenses).toBe("l.txt");
    expect(parseManifest({ release: "v1", boards: {}, licenses: "../l.txt" })?.licenses).toBeUndefined();
    const answer = (res: Response) => (async () => res) as unknown as typeof fetch;
    expect(await fetchManifest(answer(new Response("", { status: 404 })))).toBeNull();
    expect(await fetchManifest(answer(new Response("<!doctype html>")))).toBeNull();
  });
});

describe("changelog (bead pico-link-isl3)", () => {
  const notes = (version: string, item = `${version} change`) => ({ version, sections: [{ title: "Added", items: [item] }] });
  const log = [notes("0.18.0"), notes("0.17.2"), notes("0.17.0"), notes("0.16.0")];

  it("a manifest without notes still parses, with no changelog key", () => {
    const m = parseManifest({ release: "v1", boards: {} });
    expect(m).toEqual({ release: "v1", boards: {} });
    expect(m && "changelog" in m).toBe(false);
  });

  it("parses notes and drops malformed entries, sections and items", () => {
    const m = parseManifest({
      release: "v1", boards: {},
      changelog: [
        { version: "v0.18.0", date: "2026-12-14", sections: [{ title: "Fixed", items: ["a", 3, "", "b"] }, { title: "Empty", items: [] }, "junk"] },
        { version: "nope", sections: [{ title: "Added", items: ["x"] }] },
        { version: "0.17.0", sections: "bad" },
        { version: "0.16.0", sections: [{ title: "Added", items: [] }] },
        null,
      ],
    });
    expect(m?.changelog).toEqual([{ version: "0.18.0", date: "2026-12-14", sections: [{ title: "Fixed", items: ["a", "b"] }] }]);
  });

  it("a non-array changelog is ignored", () => {
    expect(parseChangelog({ version: "1.0.0" })).toEqual([]);
    expect(parseManifest({ release: "v1", boards: {}, changelog: "x" })?.changelog).toBeUndefined();
  });

  it("changelogBetween: after installed, up to and including target, newest first", () => {
    expect(changelogBetween(log, "v0.16.0", "v0.18.0").map((e) => e.version)).toEqual(["0.18.0", "0.17.2", "0.17.0"]);
    expect(changelogBetween([...log].reverse(), "0.16.0", "0.17.2").map((e) => e.version)).toEqual(["0.17.2", "0.17.0"]);
  });

  it("changelogBetween: unknown installed gives only the target's notes; older or equal gives none", () => {
    expect(changelogBetween(log, null, "v0.18.0").map((e) => e.version)).toEqual(["0.18.0"]);
    expect(changelogBetween(log, "0.18.0", "0.18.0")).toEqual([]);
    expect(changelogBetween(log, "0.19.0", "0.18.0")).toEqual([]);
    expect(changelogBetween(undefined, "0.1.0", "0.18.0")).toEqual([]);
    expect(changelogBetween(log, "0.1.0", "dev")).toEqual([]);
  });
});
