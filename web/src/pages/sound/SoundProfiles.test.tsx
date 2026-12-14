import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Session } from "../../session/session";
import { LibraryController } from "../../session/library";
import { FakeTransport } from "../../transport/fake";
import type { FakeTransportOptions } from "../../transport/fake";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import type { HomeSnapshot } from "../../proto/telemetry";
import type { LibrarySnapshot, Preset } from "../../proto/library";
import { emptyLibrarySnapshot } from "../../proto/library";
import { OpError } from "../../proto/ops";
import { SoundProfiles } from "./SoundProfiles";

const WARM: Preset = {
  name: "Warm",
  crossfeed: "off",
  preamp: { kind: "auto" },
  eqLocked: true,
  bands: [{ kind: "peak", freqHalfHz: 2000, gainCdb: 300, qMilli: 1000 }],
};

function libraryWith(effects: LibrarySnapshot["effects"] = [{ id: 1, persistedSeq: 1, preset: WARM }], devices: LibrarySnapshot["devices"] = []): LibrarySnapshot {
  return { ...emptyLibrarySnapshot(1), presetsReady: true, effects, devices };
}

function snapshotFor(lib: LibrarySnapshot): HomeSnapshot {
  return { ...emptyHomeSnapshot(), snapSeq: 1, extras: { libraryRev: lib.libraryRev, hostPreviewActive: false, deviceEditorOpen: false, deviceEditorEffectId: 0, presetsReady: true, codecFallbackReason: 0, radioRev: 0, batteryPercent: null } };
}

let activeSessions: Session[] = [];

afterEach(async () => {
  for (const s of activeSessions) await s.stop();
  activeSessions = [];
});

interface FakeDoc {
  hidden: boolean;
  addEventListener(type: string, cb: () => void): void;
  removeEventListener(type: string): void;
}

function makeFakeDoc(): { doc: Document; impl: FakeDoc; fire: () => void } {
  const listeners = new Map<string, () => void>();
  const impl: FakeDoc = {
    hidden: false,
    addEventListener(type, cb) {
      listeners.set(type, cb);
    },
    removeEventListener(type) {
      listeners.delete(type);
    },
  };
  return { doc: impl as unknown as Document, impl, fire: () => listeners.get("visibilitychange")?.() };
}

async function setup(fakeOpts: FakeTransportOptions = {}, visibilityDocument?: Document): Promise<{ session: Session; controller: LibraryController; transport: FakeTransport }> {
  const lib = fakeOpts.library ?? libraryWith();
  const transport = new FakeTransport({ enableLibrary: true, library: lib, snapshot: () => snapshotFor(lib), ...fakeOpts });
  const session = new Session(transport, { now: () => 0, visibilityDocument });
  activeSessions.push(session);
  await session.start();
  const controller = new LibraryController(session, { previewKeepaliveMs: 10_000, visibilityDocument });
  controller.start();
  await controller.refreshLibrary();
  return { session, controller, transport };
}

describe("SoundProfiles firmware gate", () => {
  it("shows an update-firmware message when GET_INFO lacks the v2 op bits", async () => {
    const { controller } = await setup({ enableLibrary: false });
    render(<SoundProfiles library={controller} />);
    expect(await screen.findByTestId("profiles-firmware-gate")).toHaveTextContent(/update the firmware/i);
  });
});

describe("SoundProfiles library list", () => {
  it("lists profiles with the headphones that use each", async () => {
    const { controller } = await setup({ library: libraryWith([{ id: 1, persistedSeq: 1, preset: WARM }], [{ addr: "AA:BB:CC:DD:EE:FF", presetId: 1, connected: true, name: "Cans" }]) });
    render(<SoundProfiles library={controller} />);
    const item = await screen.findByTestId("profile-item-1");
    expect(item).toHaveTextContent("Warm");
    expect(item).toHaveTextContent("Used by Cans");
    expect(screen.getByTestId("profile-slots")).toHaveTextContent("1 of 8");
  });

  it("shows the empty state when there are no effects", async () => {
    const { controller } = await setup({ library: libraryWith([]) });
    render(<SoundProfiles library={controller} />);
    expect(await screen.findByTestId("profiles-empty")).toHaveTextContent(/no sound profiles yet/i);
  });
});

describe("SoundProfiles editing and save", () => {
  it("renames the selected effect and saves it, then shows Saved once confirmed", async () => {
    const { controller } = await setup();
    render(<SoundProfiles library={controller} />);
    const nameInput = (await screen.findByTestId("profile-name-input")) as HTMLInputElement;
    expect(nameInput.value).toBe("Warm");

    fireEvent.change(nameInput, { target: { value: "Cozy" } });
    const saveButton = await screen.findByTestId("save-button");
    await waitFor(() => expect(saveButton).not.toBeDisabled());
    fireEvent.click(saveButton);

    await waitFor(() => expect(screen.getByTestId("profile-status")).toHaveTextContent("Saved"), { timeout: 3000 });
  });

  it("disables Save with a name-taken hint when renaming to a name another effect already uses", async () => {
    const other: Preset = { ...WARM, name: "Bright" };
    const { controller } = await setup({
      library: libraryWith([
        { id: 1, persistedSeq: 1, preset: WARM },
        { id: 2, persistedSeq: 1, preset: other },
      ]),
    });
    render(<SoundProfiles library={controller} />);
    const nameInput = (await screen.findByTestId("profile-name-input")) as HTMLInputElement;
    fireEvent.change(nameInput, { target: { value: "Bright" } });
    expect(await screen.findByTestId("profile-name-counter")).toHaveTextContent("name taken");
    expect(screen.getByTestId("save-button")).toBeDisabled();
  });

  it("adds a band via the table's Add band button, up to the 10-band cap", async () => {
    const { controller } = await setup();
    render(<SoundProfiles library={controller} />);
    await screen.findByTestId("band-rows");
    expect(screen.getByTestId("band-count")).toHaveTextContent("1 of 10");
    fireEvent.click(screen.getByRole("button", { name: "Add band" }));
    expect(screen.getByTestId("band-count")).toHaveTextContent("2 of 10");
  });

  it("switching effects while dirty prompts an unsaved-changes confirmation", async () => {
    const { controller } = await setup({
      library: libraryWith([
        { id: 1, persistedSeq: 1, preset: WARM },
        { id: 2, persistedSeq: 1, preset: { ...WARM, name: "Bright" } },
      ]),
    });
    render(<SoundProfiles library={controller} />);
    const nameInput = (await screen.findByTestId("profile-name-input")) as HTMLInputElement;
    fireEvent.change(nameInput, { target: { value: "Cozy" } });
    fireEvent.click(await screen.findByTestId("profile-item-2"));
    expect(await screen.findByText(/unsaved changes/i)).toBeTruthy();
  });

  it("offers a working Reload on CONFLICT that pulls in the winning save", async () => {
    const lib = libraryWith([{ id: 1, persistedSeq: 1, preset: WARM }]);
    const transport = new FakeTransport({ enableLibrary: true, library: lib, snapshot: () => snapshotFor(lib) });
    const session = new Session(transport, { now: () => 0, visibilityDocument: undefined });
    activeSessions.push(session);
    await session.start();
    const controller = new LibraryController(session, { previewKeepaliveMs: 10_000 });
    await controller.refreshLibrary();

    // Someone else's save lands first, advancing persisted_seq behind this
    // controller's already-fetched (now stale) snapshot.
    const otherController = new LibraryController(session, { previewKeepaliveMs: 10_000 });
    const winning = await otherController.saveEffect({ ...WARM, name: "Elsewhere" }, { id: 1, baseSeq: 1 });
    expect(winning.kind).toBe("queued");

    render(<SoundProfiles library={controller} />);
    const nameInput = (await screen.findByTestId("profile-name-input")) as HTMLInputElement;
    expect(nameInput.value).toBe("Warm");
    fireEvent.change(nameInput, { target: { value: "Cozy" } });
    const saveButton = await screen.findByTestId("save-button");
    await waitFor(() => expect(saveButton).not.toBeDisabled());
    fireEvent.click(saveButton);

    const reloadButton = await screen.findByTestId("reload-button");
    fireEvent.click(reloadButton);

    await waitFor(() => expect((screen.getByTestId("profile-name-input") as HTMLInputElement).value).toBe("Elsewhere"));
    expect(screen.queryByTestId("reload-button")).toBeNull();
  });
});

describe("SoundProfiles live preview", () => {
  const CONNECTED_DEVICE: LibrarySnapshot["devices"][number] = { addr: "AA:BB:CC:DD:EE:FF", presetId: 1, connected: true, name: "Cans" };

  it("previews the opened effect once a connected device is present", async () => {
    const { controller, transport } = await setup({ library: libraryWith([{ id: 1, persistedSeq: 1, preset: WARM }], [CONNECTED_DEVICE]) });
    const controlOutSpy = vi.spyOn(transport, "controlOut");
    render(<SoundProfiles library={controller} />);
    await screen.findByTestId("profile-name-input");
    expect(screen.getByRole("switch", { name: "Hear it live on Cans" })).toBeChecked();
    await waitFor(() => expect(controlOutSpy.mock.calls.length).toBeGreaterThan(0), { timeout: 1000 });
  });

  it("sends no PREVIEW traffic at all while the document is hidden", async () => {
    const { doc, impl } = makeFakeDoc();
    impl.hidden = true;
    const { controller, transport } = await setup({ library: libraryWith([{ id: 1, persistedSeq: 1, preset: WARM }], [CONNECTED_DEVICE]) }, doc);
    const controlOutSpy = vi.spyOn(transport, "controlOut");
    render(<SoundProfiles library={controller} />);
    await screen.findByTestId("profile-name-input");
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(controlOutSpy).not.toHaveBeenCalled();
  });

  it("stops resending once the document goes hidden mid-preview", async () => {
    const { doc, impl, fire } = makeFakeDoc();
    const { controller, transport } = await setup({ library: libraryWith([{ id: 1, persistedSeq: 1, preset: WARM }], [CONNECTED_DEVICE]) }, doc);
    const controlOutSpy = vi.spyOn(transport, "controlOut");
    render(<SoundProfiles library={controller} />);
    await screen.findByTestId("profile-name-input");
    await waitFor(() => expect(controlOutSpy.mock.calls.length).toBeGreaterThan(0), { timeout: 1000 });
    const callsWhileVisible = controlOutSpy.mock.calls.length;

    impl.hidden = true;
    fire();
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(controlOutSpy.mock.calls.length).toBe(callsWhileVisible);
  });

  it("ends the preview when the effect's editor is closed by leaving the tab (unmount)", async () => {
    const { controller, transport } = await setup({ library: libraryWith([{ id: 1, persistedSeq: 1, preset: WARM }], [CONNECTED_DEVICE]) });
    const controlOutSpy = vi.spyOn(transport, "controlOut");
    const previewEndSpy = vi.spyOn(controller, "previewEnd");
    const { unmount } = render(<SoundProfiles library={controller} />);
    await screen.findByTestId("profile-name-input");
    // Wait for the debounced preview to actually start before leaving --
    // otherwise there is nothing for unmount's cleanup to end.
    await waitFor(() => expect(controlOutSpy.mock.calls.length).toBeGreaterThan(0), { timeout: 1000 });
    unmount();
    expect(previewEndSpy).toHaveBeenCalled();
  });

  it("keeps previewing with the saved values after Save, since the editor stays open", async () => {
    const { controller, transport } = await setup({ library: libraryWith([{ id: 1, persistedSeq: 1, preset: WARM }], [CONNECTED_DEVICE]) });
    const controlOutSpy = vi.spyOn(transport, "controlOut");
    render(<SoundProfiles library={controller} />);
    const nameInput = (await screen.findByTestId("profile-name-input")) as HTMLInputElement;
    // Wait for the debounced open-preview to actually land before editing --
    // otherwise Save can race ahead of `previewActiveRef` ever going true.
    await waitFor(() => expect(controlOutSpy.mock.calls.length).toBeGreaterThan(0), { timeout: 1000 });

    fireEvent.change(nameInput, { target: { value: "Cozy" } });
    const previewEndSpy = vi.spyOn(controller, "previewEnd");
    const previewStartSpy = vi.spyOn(controller, "previewStart");
    const saveButton = await screen.findByTestId("save-button");
    await waitFor(() => expect(saveButton).not.toBeDisabled());
    fireEvent.click(saveButton);
    await waitFor(() => expect(screen.getByTestId("profile-status")).toHaveTextContent("Saved"), { timeout: 3000 });

    // Save does not end the preview: the editor is still open, so no
    // PREVIEW_END is sent and the confirmation stays on screen...
    expect(screen.getByRole("switch", { name: "Hear it live on Cans" })).toBeChecked();
    expect(previewEndSpy).not.toHaveBeenCalled();
    // ...and the preview effect resends with the now-persisted effect id and
    // the saved (renamed) values, once the debounce settles.
    await waitFor(() => expect(previewStartSpy).toHaveBeenCalledWith(1, expect.objectContaining({ name: "Cozy" }), false), { timeout: 1000 });
  });
});

describe("SoundProfiles import", () => {
  it("imports pasted Equalizer APO text as a new effect", async () => {
    const { controller } = await setup({ library: libraryWith([]) });
    render(<SoundProfiles library={controller} />);
    fireEvent.click(await screen.findByRole("button", { name: "New profile" }));
    const textarea = await screen.findByTestId("paste-textarea");
    fireEvent.change(textarea, { target: { value: "Preamp: -6.0 dB\nFilter 1: ON PK Fc 1000 Hz Gain 3.0 dB Q 1.00" } });
    fireEvent.click(screen.getByTestId("paste-submit"));

    await waitFor(() => expect(screen.queryByTestId("profiles-empty")).toBeNull(), { timeout: 3000 });
    expect(await screen.findByTestId("profile-name-input")).toBeTruthy();
  });

  it("shows a rejection message for text with no filters", async () => {
    const { controller } = await setup({ library: libraryWith([]) });
    // The fake parses anything, so the device's refusal is stubbed.
    vi.spyOn(controller, "parseApo").mockResolvedValue({ kind: "rejected", error: OpError.ParseError });
    render(<SoundProfiles library={controller} />);
    fireEvent.click(await screen.findByRole("button", { name: "New profile" }));
    fireEvent.change(await screen.findByTestId("paste-textarea"), { target: { value: "not a valid apo file" } });
    fireEvent.click(screen.getByTestId("paste-submit"));
    expect(await screen.findByRole("alert")).toHaveTextContent(/couldn't parse/i);
    expect(screen.getByTestId("profiles-empty")).toBeTruthy();
  });
});

describe("SoundProfiles initial selection", () => {
  const ADDR = "AA:BB:CC:DD:EE:FF";
  const THREE: LibrarySnapshot["effects"] = [
    { id: 1, persistedSeq: 1, preset: WARM },
    { id: 2, persistedSeq: 1, preset: { ...WARM, name: "Bright" } },
    { id: 3, persistedSeq: 1, preset: { ...WARM, name: "Flat" } },
  ];
  const cans = (presetId: number, connected = true) => ({ addr: ADDR, presetId, connected, name: "Cans" });
  const name = () => (screen.getByTestId("profile-name-input") as HTMLInputElement).value;

  async function open(device: LibrarySnapshot["devices"][number]) {
    const { controller } = await setup({ library: libraryWith(THREE, [device]) });
    const view = render(<SoundProfiles library={controller} />);
    await screen.findByTestId("profile-name-input");
    // A later library snapshot, as after a connect or an assignment change.
    const update = (next: LibrarySnapshot["devices"][number]) =>
      act(() => controller.store.set({ phase: "ready", snapshot: libraryWith(THREE, [next]) }));
    return { controller, view, update };
  }

  it("opens the connected device's active effect, also after a remount", async () => {
    const { controller, view } = await open(cans(2));
    expect(name()).toBe("Bright");
    view.unmount();
    render(<SoundProfiles library={controller} />);
    expect(name()).toBe("Bright");
  });

  it.each([
    ["no connected device", cans(2, false)],
    ["the effect Off", cans(0)],
    ["a deleted effect", cans(9)],
  ])("falls back to the first effect with %s", async (_label, device) => {
    await open(device);
    expect(name()).toBe("Warm");
  });

  it("corrects the automatic pick when the connection arrives late, and keeps it on disconnect", async () => {
    const { update } = await open(cans(2, false));
    expect(name()).toBe("Warm");
    update(cans(2));
    expect(name()).toBe("Bright");
    update(cans(2, false));
    expect(name()).toBe("Bright");
    update(cans(3));
    expect(name()).toBe("Flat");
  });

  it("never overrides the user's own pick", async () => {
    const { update } = await open(cans(2, false));
    fireEvent.click(screen.getByTestId("profile-item-3"));
    update(cans(2));
    expect(name()).toBe("Flat");
  });

  it("never overrides a new draft", async () => {
    const { update } = await open(cans(2, false));
    fireEvent.click(screen.getByRole("button", { name: "New or import…" }));
    fireEvent.click(screen.getByRole("button", { name: "Start flat and shape it yourself" }));
    update(cans(2));
    expect(name()).toBe("New profile");
  });

  it("never overrides unsaved edits", async () => {
    const { update } = await open(cans(2, false));
    fireEvent.change(screen.getByTestId("profile-name-input"), { target: { value: "Cozy" } });
    update(cans(2));
    expect(name()).toBe("Cozy");
  });

  it("moves off a deleted effect even before the library is refreshed", async () => {
    const { controller } = await open(cans(2));
    const deleted = vi.spyOn(controller, "deleteEffect");
    fireEvent.click(screen.getByRole("button", { name: "Delete…" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(name()).toBe("Warm"));
    expect(deleted).toHaveBeenCalledWith(2, 1);
  });

  it("stays on the open effect when the user reassigns the headphone", async () => {
    const { update } = await open(cans(2));
    fireEvent.click(screen.getByRole("checkbox", { name: "Use on Cans" }));
    update(cans(3));
    expect(name()).toBe("Bright");
  });
});

describe("SoundProfiles controls", () => {
  const ADDR = "AA:BB:CC:DD:EE:FF";
  const CANS = { addr: ADDR, presetId: 1, connected: true, name: "Cans" };
  const name = () => (screen.getByTestId("profile-name-input") as HTMLInputElement).value;
  const two: LibrarySnapshot["effects"] = [
    { id: 1, persistedSeq: 1, preset: WARM },
    { id: 2, persistedSeq: 1, preset: { ...WARM, name: "Bright" } },
  ];

  async function open(effects = two, devices: LibrarySnapshot["devices"] = [CANS]) {
    const ctx = await setup({ library: libraryWith(effects, devices) });
    render(<SoundProfiles library={ctx.controller} />);
    await screen.findByTestId("profile-name-input");
    return ctx;
  }

  it("ends the preview when Hear it live is switched off, and resumes when on again", async () => {
    const { controller } = await open();
    const start = vi.spyOn(controller, "previewStart");
    const end = vi.spyOn(controller, "previewEnd");
    await waitFor(() => expect(start).toHaveBeenCalled());
    const live = screen.getByRole("switch", { name: "Hear it live on Cans" });
    fireEvent.click(live);
    expect(live).not.toBeChecked();
    expect(end).toHaveBeenCalled();
    start.mockClear();
    fireEvent.click(live);
    await waitFor(() => expect(start).toHaveBeenCalled());
  });

  it("disables Hear it live with no headphones connected", async () => {
    await open(two, []);
    expect(screen.getByRole("switch", { name: "Hear it live" })).toBeDisabled();
  });

  it("lets a value be typed digit by digit without clamping it on the way", async () => {
    await open();
    const freq = screen.getByLabelText("Band 1 frequency") as HTMLInputElement;
    for (const typed of ["1", "15", "150"]) {
      fireEvent.change(freq, { target: { value: typed } });
      expect(freq.value).toBe(typed);
    }
    fireEvent.blur(freq);
    expect(screen.getByRole("slider", { name: "Band 1" })).toHaveAttribute("aria-valuetext", "150 hertz, 3.0 decibels");
    fireEvent.change(freq, { target: { value: "5" } });
    fireEvent.blur(freq);
    expect(freq.value).toBe("20");
  });

  it("nudges and removes a band from its curve point", async () => {
    await open();
    const point = screen.getByRole("slider", { name: "Band 1" });
    fireEvent.keyDown(point, { key: "ArrowUp" });
    expect((screen.getByLabelText("Band 1 gain") as HTMLInputElement).value).toBe("3.1");
    fireEvent.keyDown(point, { key: "ArrowUp", shiftKey: true });
    expect((screen.getByLabelText("Band 1 gain") as HTMLInputElement).value).toBe("4.1");
    fireEvent.keyDown(point, { key: "Delete" });
    expect(screen.getByTestId("band-count")).toHaveTextContent("0 of 10");
  });

  it("returns to a saved profile when a new draft is reverted", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "New or import…" }));
    fireEvent.click(screen.getByRole("button", { name: "Start flat and shape it yourself" }));
    expect(screen.getByTestId("profile-item-new")).toHaveTextContent("Not saved yet");
    fireEvent.click(screen.getByRole("button", { name: "Revert" }));
    await waitFor(() => expect(name()).toBe("Warm"));
  });

  it("keeps the draft when saving before a switch is refused", async () => {
    const { controller } = await open();
    vi.spyOn(controller, "saveEffect").mockResolvedValue({ kind: "timeout" });
    fireEvent.change(screen.getByTestId("profile-name-input"), { target: { value: "Cozy" } });
    fireEvent.click(screen.getByTestId("profile-item-2"));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/didn't respond/i);
    expect(name()).toBe("Cozy");
  });

  it("on a narrow screen shows the list first, previews only in the detail, and goes back", async () => {
    const width = window.innerWidth;
    window.innerWidth = 390;
    try {
      const { controller } = await setup({ library: libraryWith(two, [CANS]) });
      const start = vi.spyOn(controller, "previewStart");
      const end = vi.spyOn(controller, "previewEnd");
      render(<SoundProfiles library={controller} />);
      await screen.findByTestId("profile-list");
      await act(() => new Promise((resolve) => setTimeout(resolve, 200)));
      expect(screen.queryByTestId("profile-editor")).toBeNull();
      expect(start).not.toHaveBeenCalled();

      fireEvent.click(screen.getByTestId("profile-item-2"));
      expect(name()).toBe("Bright");
      expect(screen.queryByTestId("profile-list")).toBeNull();
      await waitFor(() => expect(start).toHaveBeenCalled());

      fireEvent.click(screen.getByTestId("profile-back"));
      expect(screen.getByTestId("profile-list")).toBeTruthy();
      expect(end).toHaveBeenCalled();

      fireEvent.click(screen.getByRole("button", { name: "New or import…" }));
      fireEvent.click(screen.getByRole("button", { name: "Start flat and shape it yourself" }));
      expect(screen.getByTestId("profile-name-input")).toHaveFocus();
    } finally {
      window.innerWidth = width;
    }
  });
});
