// Test helper: a hosted release, as a `fetch`.
import type { BoardId } from "./binaryInfo";
import { MANIFEST_NAME, sha256Hex } from "./sources";

const FILES: Record<BoardId, string> = { pimoroni_plus2w: "pico_link.uf2", pico_link_hw: "pico_link-hw.uf2", pico2_w: "pico_link-pico2w.uf2" };

export async function fakeRelease(uf2s: Partial<Record<BoardId, Uint8Array>>, opts: { events?: string[]; corrupt?: string } = {}): Promise<typeof fetch> {
  const boards: Record<string, unknown> = {};
  const bodies = new Map<string, Uint8Array>();
  for (const [id, uf2] of Object.entries(uf2s) as Array<[BoardId, Uint8Array]>) {
    boards[id] = { file: FILES[id], sha256: await sha256Hex(uf2), size: uf2.length, version: "v0.2.0" };
    bodies.set(FILES[id], uf2);
  }
  // Notes for the wizard's "What's new" (bead pico-link-isl3); v0.1.0 is the fake board's installed version.
  const changelog = [
    { version: "0.2.0", date: "2026-12-14", sections: [{ title: "Added", items: ["Demo: the dongle shows live codec and bitrate."] }, { title: "Fixed", items: ["Demo: headphones reconnect faster after a restart."] }] },
    { version: "0.1.5", sections: [{ title: "Changed", items: ["Demo: the idle screen starts in Split view."] }] },
    { version: "0.1.0", sections: [{ title: "Added", items: ["Demo: first release."] }] },
  ];
  const manifest = JSON.stringify({ release: "v0.2.0", boards, changelog });
  return (async (url: string) => {
    if (url.endsWith(MANIFEST_NAME)) return new Response(manifest);
    const file = url.slice(url.lastIndexOf("/") + 1);
    opts.events?.push(`download ${file}`);
    const body = bodies.get(file)!.slice();
    if (file === opts.corrupt) body[100] ^= 0xff;
    return new Response(body);
  }) as unknown as typeof fetch;
}
