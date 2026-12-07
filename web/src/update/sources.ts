// Image sources for FWU-1 (bead pico-link-zj1c.1). PLACEHOLDER: FWU-3 replaces
// this with the CI-published manifest. Until a release URL + sha256 exist,
// `url` is empty and the UI offers only the file picker.
import type { BoardId } from "./binaryInfo";

export interface ImageSource {
  label: string;
  /** Empty = no hosted image yet (file picker only). */
  url: string;
  /** Lower-case hex sha256 of the .uf2; empty = no hosted image. */
  sha256: string;
}

export const IMAGE_SOURCES: Record<BoardId, ImageSource> = {
  pimoroni_plus2w: { label: "Pimoroni Pico Plus 2 W", url: "", sha256: "" },
  pico_link_hw: { label: "Pico Link board", url: "", sha256: "" },
};

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const copy = new Uint8Array(bytes.length);
  copy.set(bytes);
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", copy));
  return Array.from(d, (b) => b.toString(16).padStart(2, "0")).join("");
}

export class ImageFetchError extends Error {}

/** Fetches the hosted image and refuses it unless its sha256 matches. */
export async function fetchHostedImage(src: ImageSource, fetchFn: typeof fetch = fetch): Promise<Uint8Array> {
  if (!src.url || !src.sha256) throw new ImageFetchError("No hosted image for this board yet. Choose a .uf2 file.");
  const res = await fetchFn(src.url);
  if (!res.ok) throw new ImageFetchError(`Download failed (${res.status}).`);
  const bytes = new Uint8Array(await res.arrayBuffer());
  const got = await sha256Hex(bytes);
  if (got !== src.sha256.toLowerCase()) throw new ImageFetchError("Downloaded image failed its checksum and was discarded.");
  return bytes;
}
