// Mic boost (`.planning/design/2026-12-08-mic-boost-fx-arch.md` 1.5): blob
// v3 codec, the GET_INFO features byte, and the editor control.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { decodeDeviceInfo, encodeDeviceInfoForTest, INFO_WIRE_LEN_V4 } from "../../proto/info";
import { decodePresetBlob, emptyLibrarySnapshot, encodePresetBlob } from "../../proto/library";
import type { LibrarySnapshot, Preset } from "../../proto/library";
import { HOST_OP_SAVE_EFFECT } from "../../proto/ops";
import { LibraryController } from "../../session/library";
import { Session } from "../../session/session";
import { FakeTransport } from "../../transport/fake";
import { SoundProfiles } from "./SoundProfiles";

// The same preset and bytes as the golden in core/src/dsp/tests.rs.
const golden: Preset = { name: "Warm", crossfeed: "medium", preamp: { kind: "explicit", cdb: -650 }, eqLocked: true, bands: [{ kind: "lowShelf", freqHalfHz: 210, gainCdb: -250, qMilli: 710 }] };

function goldenBytes(version: number, field: [number, number]): Uint8Array {
  const raw = new Uint8Array(80);
  raw.set([version, 0x57, 0x61, 0x72, 0x6d]);
  raw[17] = 0x1e;
  raw.set(field, 18);
  raw.set([0x06, 0x3f, 210, 0, 0xc6, 0x02], 20);
  return raw;
}

describe("effect blob v3", () => {
  it("writes v2 while the boost is Off", () => {
    expect(encodePresetBlob(golden)).toEqual(goldenBytes(2, [0x76, 0xfd]));
    expect(encodePresetBlob({ ...golden, micBoost: 0 })).toEqual(goldenBytes(2, [0x76, 0xfd]));
  });

  it("matches core's v3 golden both ways", () => {
    expect(encodePresetBlob({ ...golden, micBoost: 2 })).toEqual(goldenBytes(3, [0x76, 0x5d]));
    expect(decodePresetBlob(goldenBytes(3, [0x76, 0x5d]))).toEqual({ ...golden, micBoost: 2 });
  });

  it("round-trips every step with preamp extremes", () => {
    for (const micBoost of [1, 2, 3, 4, 5, 6] as const) {
      for (const cdb of [-4095, -3000, 0, 600, 4095]) {
        const preset: Preset = { ...golden, micBoost, preamp: { kind: "explicit", cdb } };
        expect(decodePresetBlob(encodePresetBlob(preset))).toEqual(preset);
      }
    }
  });

  it("clamps a reserved step to the top rung", () => {
    expect(decodePresetBlob(goldenBytes(3, [0x76, 0xfd])).micBoost).toBe(6);
  });
});

describe("GET_INFO features byte", () => {
  const v2 = { libProto: 2, opProto: 1, mailboxLen: 1024, opMask: 0, libraryMaxLen: 1022 };

  it("is read from byte 53, and absent on shorter replies", () => {
    const bytes = encodeDeviceInfoForTest({ infoVer: 4, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "x", v2, features: 1 });
    expect(bytes.length).toBe(INFO_WIRE_LEN_V4);
    expect(bytes[53]).toBe(1);
    expect(decodeDeviceInfo(bytes)?.features).toBe(1);
    expect(decodeDeviceInfo(bytes.subarray(0, 53))?.features).toBeUndefined();
  });
});

// --- Editor ---------------------------------------------------------------

const ADDR = "02:00:00:00:00:FE";
let active: { session: Session; library: LibraryController } | null = null;

afterEach(() => {
  if (active) {
    active.library.stop();
    active.session.stop();
    active = null;
  }
  cleanup();
  vi.restoreAllMocks();
});

function seed(name: string): LibrarySnapshot {
  return {
    ...emptyLibrarySnapshot(1),
    presetsReady: true,
    effects: [{ id: 1, persistedSeq: 1, preset: { ...golden, name, micBoost: 2 } }],
    devices: [{ addr: ADDR, presetId: 1, connected: true, name: "Sony WH-1000XM5" }],
  };
}

/** `libProto`/`features` describe the firmware under test. */
async function renderTab(libProto: number, features: number | undefined, name = "Warm") {
  const info = { infoVer: 4, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "t", features, v2: { libProto, opProto: 1, mailboxLen: 1024, opMask: 0x7e, libraryMaxLen: 1022 } };
  const transport = new FakeTransport({ info, enableLibrary: true, library: seed(name) });
  const session = new Session(transport);
  await session.start();
  const library = new LibraryController(session, { opStatusPollMs: 1, confirmPollMs: 1, saveConfirmTimeoutMs: 50 });
  library.start();
  await library.refreshLibrary();
  active = { session, library };
  render(<SoundProfiles library={library} />);
  await screen.findByTestId("profile-editor");
  return { library, transport };
}

const stored = (library: LibraryController) => library.store.getSnapshot().snapshot?.effects.find((e) => e.id === 1)?.preset;

describe("mic boost control", () => {
  it("shows the stored step on a board with a mic, and saves a new one", async () => {
    const { library } = await renderTab(2, 1);
    const slider = screen.getByRole("slider", { name: "Mic boost" });
    expect(slider).toHaveAttribute("aria-valuetext", "+6 dB");
    fireEvent.change(slider, { target: { value: "6" } });
    fireEvent.click(screen.getByTestId("save-button"));
    await waitFor(() => expect(stored(library)?.micBoost).toBe(6));
  });

  it.each([
    ["no voice feature (Pimoroni)", 2, 0],
    ["no features byte", 2, undefined],
    ["lib_proto 1 firmware", 1, 1],
  ])("is absent: %s", async (_label, libProto, features) => {
    await renderTab(libProto, features);
    expect(screen.queryByTestId("mic-boost")).toBeNull();
  });

  it("keeps a stored boost on a board without a mic", async () => {
    const { library } = await renderTab(2, 0);
    await library.saveEffect({ ...stored(library)!, crossfeed: "off" }, { id: 1, baseSeq: 1 });
    await library.refreshLibrary();
    expect(stored(library)).toMatchObject({ crossfeed: "off", micBoost: 2 });
  });

  it("never sends v3 to lib_proto 1 firmware", async () => {
    const { library, transport } = await renderTab(1, undefined);
    const controlOut = vi.spyOn(transport, "controlOut");
    await library.saveEffect({ ...golden, micBoost: 3 }, { id: 1, baseSeq: 1 });
    // SAVE_EFFECT request: the blob's version byte follows the 4-byte op header, id and base_seq.
    // The open editor's debounced live preview may also land here, so pick out the save by op.
    const saves = controlOut.mock.calls.filter((call) => call[2][1] === HOST_OP_SAVE_EFFECT);
    expect(saves.map((call) => call[2][8])).toEqual([2]);
  });

  it("Replace keeps the existing boost and crossfeed", async () => {
    // The fake names a pasted import "Pasted", so the seeded effect collides.
    const { library } = await renderTab(2, 1, "Pasted");
    fireEvent.click(screen.getByText("New or import…"));
    fireEvent.change(screen.getByTestId("paste-textarea"), { target: { value: "Preamp: -1 dB" } });
    fireEvent.click(screen.getByTestId("paste-submit"));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByText(/its mic boost/);
    fireEvent.click(within(dialog).getByText("Replace"));
    await waitFor(() => expect(stored(library)?.bands).toEqual([]));
    expect(stored(library)).toMatchObject({ name: "Pasted", micBoost: 2, crossfeed: "medium" });
  });
});
