// Test helper: a hosted release holding one Pimoroni image, as a `fetch`.
import { MANIFEST_NAME, sha256Hex } from "./sources";

export async function fakeRelease(uf2: Uint8Array, opts: { events?: string[]; corrupt?: boolean } = {}): Promise<typeof fetch> {
  const image = { file: "pico_link.uf2", sha256: await sha256Hex(uf2), size: uf2.length, version: "v0.2.0" };
  const manifest = JSON.stringify({ release: "v0.2.0", boards: { pimoroni_plus2w: image } });
  return (async (url: string) => {
    if (url.endsWith(MANIFEST_NAME)) return new Response(manifest);
    opts.events?.push("download");
    const body = uf2.slice();
    if (opts.corrupt) body[100] ^= 0xff;
    return new Response(body);
  }) as unknown as typeof fetch;
}
