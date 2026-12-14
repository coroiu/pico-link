// pico-link-8qlu: since v0.16.0 a Pimoroni sets the VOICE bit, which used to read as the custom board.
import { describe, expect, it } from "vitest";
import { boardKindFromFeatures, INFO_FEATURE_VOICE } from "../../proto/info";
import type { BoardContext } from "../../session/packageController";
import type { FirmwareManifest } from "../../update/sources";
import { softwareView } from "../../pages/dongle/SoftwareCard";
import { updateAvailable } from "./wizardView";

const image = (file: string, version: string) => ({ file, sha256: "0".repeat(64), size: 1, version });
// The two versions differ, so any read of the custom board's entry shows.
const manifest: FirmwareManifest = {
  release: "v0.17.2",
  boards: { pimoroni_plus2w: image("pico_link.uf2", "v0.17.2"), pico_link_hw: image("pico_link-hw.uf2", "v9.9.9") },
};

describe.each(["v0.16.0", "v0.17.0", "v0.17.1", "v0.17.2"])("a Pimoroni running %s (VOICE set, no ESP bit)", (version) => {
  const ctx: BoardContext = {
    connected: true,
    espSupported: false,
    board: boardKindFromFeatures(INFO_FEATURE_VOICE, version),
    version,
  };

  it("is not the custom board and is only ever compared with its own image", () => {
    expect(ctx.board).toBe("other");
    expect(updateAvailable(ctx, manifest)).toBe(version !== "v0.17.2");
    const view = softwareView(ctx, manifest, false);
    expect(view.board).toContain("Pimoroni");
    expect(`${view.status} ${view.button}`).not.toContain("9.9.9");
  });
});
