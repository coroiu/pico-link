import { describe, expect, it } from "vitest";
import { identifyInstalledBoard } from "./flash";
import { FakePicoboot } from "./fakePicoboot";
import { FLASH_BASE, FlashGuard } from "./guard";
import { PicobootClient } from "./picoboot";
import { REAL_PAGES } from "./realImagePages";

function realBoard(): FakePicoboot {
  const fake = new FakePicoboot();
  for (const [addr, b64] of REAL_PAGES) fake.flash.set(Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)), addr - FLASH_BASE);
  return fake;
}

describe("installed-board identification on real flash bytes", () => {
  it("names the board, reading only from page-aligned addresses", async () => {
    // The entry table sits at 0x1009b89c and the header points at unaligned
    // structs; the fake stalls unaligned reads as the bootrom does.
    const fake = realBoard();
    const client = new PicobootClient(fake, new FlashGuard());
    await client.exitXip();
    await expect(identifyInstalledBoard(client)).resolves.toEqual({ name: "pico_link_hw", board: "pico_link_hw" });
    expect(fake.ops.every((o) => o.op === "read" && o.addr % 256 === 0)).toBe(true);
  });

  it("cannot identify anything before EXIT_XIP, as on hardware", async () => {
    const client = new PicobootClient(realBoard(), new FlashGuard());
    await expect(identifyInstalledBoard(client)).resolves.toEqual({ name: null, board: null });
  });

  it("returns exactly the requested bytes for an unaligned read spanning chunks", async () => {
    const fake = new FakePicoboot();
    for (let i = 0; i < 40000; i++) fake.flash[i] = (i * 31) & 0xff;
    const client = new PicobootClient(fake, new FlashGuard());
    await client.exitXip();
    const got = await client.read(FLASH_BASE + 0x9c, 33000);
    expect(got).toEqual(fake.flash.slice(0x9c, 0x9c + 33000));
  });
});
