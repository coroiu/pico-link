import { describe, expect, it } from "vitest";
import { FlashGuard, GuardError, PERSIST_STORE_START } from "./guard";
import { parseUf2, Uf2Error } from "./uf2";
import { PicobootClient } from "./picoboot";
import { FakePicoboot } from "./fakePicoboot";
import { applyImage, UpdateError } from "./flash";
import type { UpdateProgress } from "./flash";
import { boardFromName } from "./binaryInfo";
import { makeUf2, patternUf2 } from "./testUf2";
import { fetchHostedImage, sha256Hex } from "./sources";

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

describe("applyImage", () => {
  const run = async (dev: FakePicoboot, uf2: Uint8Array, board: "pimoroni_plus2w" | "pico_link_hw" = "pimoroni_plus2w", prog: UpdateProgress[] = []) =>
    applyImage(new PicobootClient(dev, new FlashGuard()), parseUf2(uf2), board, (p) => prog.push(p));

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

describe("board name and sources", () => {
  it("maps SDK board names", () => {
    expect(boardFromName("pimoroni_pico_plus2_w_rp2350")).toBe("pimoroni_plus2w");
    expect(boardFromName("pico_link_hw")).toBe("pico_link_hw");
    expect(boardFromName("pico2_w")).toBeNull();
    expect(boardFromName(null)).toBeNull();
  });
  it("hosted image must match its sha256", async () => {
    const bytes = new Uint8Array([1, 2, 3]);
    const hash = await sha256Hex(bytes);
    const ok = (async () => new Response(bytes)) as unknown as typeof fetch;
    expect(await fetchHostedImage({ label: "x", url: "u", sha256: hash }, ok)).toEqual(bytes);
    await expect(fetchHostedImage({ label: "x", url: "u", sha256: "00" }, ok)).rejects.toThrow(/checksum/);
    await expect(fetchHostedImage({ label: "x", url: "", sha256: "" })).rejects.toThrow(/No hosted/);
  });
});
