import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SettingsTab } from "./SettingsTab";
import { ButtonCard } from "./ButtonCard";
import { FakeTransport } from "../../transport/fake";
import type { FakeTransportOptions } from "../../transport/fake";
import { BackupController, createFlowStore } from "../../session/backupController";
import { LibraryController } from "../../session/library";
import { Session } from "../../session/session";
import type { FakeBackupDevice } from "../../transport/fakeBackup";
import { OpError } from "../../proto/ops";
import { fakeDevice } from "../../test/backupHarness";

const sessions: Session[] = [];
const controllers: { stop(): void }[] = [];
afterEach(async () => {
  cleanup();
  for (const c of controllers.splice(0)) c.stop();
  for (const s of sessions.splice(0)) await s.stop();
});

async function connect(transport: FakeTransport | FakeBackupDevice) {
  const session = new Session(transport, { now: () => 0, visibilityDocument: undefined });
  await session.start();
  sessions.push(session);
  const library = new LibraryController(session, { opStatusPollMs: 0 });
  library.start();
  controllers.push(library);
  await library.refreshLibrary();
  return { session, library };
}

async function settings(transport: FakeTransport | FakeBackupDevice) {
  const { session, library } = await connect(transport);
  const controller = new BackupController(session, createFlowStore(), { eventTarget: { addEventListener() {}, removeEventListener() {} } });
  controllers.push(controller);
  render(<SettingsTab controller={controller} library={library} editorOpen={false} onGoEffects={() => {}} />);
}

const board = (extra: FakeTransportOptions = {}) => new FakeTransport({ enableLibrary: true, hwButton: true, ...extra });
const select = (key: string) => screen.getByTestId(`button-${key}`) as HTMLSelectElement;
const options = (key: string) => Array.from(select(key).options).map((o) => o.textContent);

async function card(transport: FakeTransport, hasVoice = false) {
  const { library } = await connect(transport);
  render(<ButtonCard library={library} map={library.store.getSnapshot().snapshot!.buttonMap!} hasVoice={hasVoice} />);
  return library;
}

describe("Button card gating", () => {
  it("is absent on a board that does not advertise the button", async () => {
    const dev = fakeDevice();
    await settings(dev);
    expect(screen.getByTestId("settings-tab")).toBeInTheDocument();
    expect(screen.queryByTestId("button-card")).toBeNull();
  });

  it("shows in Settings on a board that advertises it", async () => {
    await settings(fakeDevice({ hwButton: true }));
    expect(screen.getByTestId("button-card")).toHaveTextContent("Choose what the button on the dongle does.");
  });

  it("needs both the feature bit and the op, not the tail alone", async () => {
    const t = new FakeTransport({ enableLibrary: true, library: { libraryRev: 1, presetsReady: true, maxEffects: 8, maxDevices: 8, effects: [], devices: [], buttonMap: { single: 1, double: 0, hold: 4 } } });
    const { library } = await connect(t);
    expect(library.store.getSnapshot().snapshot!.buttonMap).toBeDefined();
    expect(library.buttonAvailable()).toBe(false);
  });

  it("is available on a board that advertises it", async () => {
    const { library } = await connect(board());
    expect(library.buttonAvailable()).toBe(true);
    expect(library.voiceBoard()).toBe(false);
  });
});

describe("Button card", () => {
  it("shows the defaults and the bootloader note", async () => {
    await card(board());
    expect(select("single")).toHaveDisplayValue("Play / pause");
    expect(select("double")).toHaveDisplayValue("Voice mode (not on this board)");
    expect(select("hold")).toHaveDisplayValue("Pair new headphones");
    expect(screen.getByTestId("button-card")).toHaveTextContent("Hold while plugging in to update or recover firmware.");
  });

  it("offers voice mode only where there is a mic", async () => {
    await card(board());
    expect(options("single")).toHaveLength(7);
    expect(options("single")).not.toContain("Voice mode on / off");
    cleanup();
    await card(board(), true);
    expect(options("single")).toHaveLength(8);
    expect(options("double")).toContain("Voice mode on / off");
  });

  it("saves all three actions and the board reads them back", async () => {
    const t = board();
    const library = await card(t);
    fireEvent.change(select("double"), { target: { value: "2" } });
    await waitFor(() => expect(library.store.getSnapshot().snapshot!.buttonMap).toEqual({ single: 1, double: 2, hold: 4 }));
    expect(t.currentLibrarySnapshotForTest().buttonMap).toEqual({ single: 1, double: 2, hold: 4 });
  });

  it("shows a failed save", async () => {
    const library = await card(board());
    vi.spyOn(library, "setButtonMap").mockResolvedValue({ kind: "rejected" } as never);
    fireEvent.change(select("single"), { target: { value: "0" } });
    expect(await screen.findByRole("alert")).toHaveTextContent("did not accept");
    expect(select("single")).toHaveDisplayValue("Play / pause");
  });

  it("the fake rejects an unknown action id and keeps the map", async () => {
    const t = board();
    const { library } = await connect(t);
    const outcome = await library.setButtonMap({ single: 8, double: 0, hold: 0 });
    expect(outcome).toEqual({ kind: "rejected", error: OpError.InvalidRequest });
    expect(t.currentLibrarySnapshotForTest().buttonMap).toEqual({ single: 1, double: 3, hold: 4 });
  });
});

describe("Pair phone action and card", () => {
  it("is offered only where BLE control exists", async () => {
    await card(board());
    expect(options("single")).not.toContain("Pair phone");
    cleanup();
    const { library } = await connect(board({ ble: { phones: 0 } }));
    render(<ButtonCard library={library} map={library.store.getSnapshot().snapshot!.buttonMap!} hasVoice={false} hasPhones={library.bleControl()} />);
    expect(options("hold")).toContain("Pair phone");
    expect(screen.getByTestId("button-card")).toHaveTextContent("Pair phone opens a 60 second window for a phone to pair with the dongle.");
  });

  it("keeps showing a stored Pair phone without BLE", async () => {
    const t = board({ library: { libraryRev: 1, presetsReady: true, maxEffects: 8, maxDevices: 8, effects: [], devices: [], buttonMap: { single: 1, double: 8, hold: 4 } } });
    await card(t);
    expect(select("double")).toHaveDisplayValue("Pair phone");
  });

  it("the Dongle page button opens the window", async () => {
    await settings(board({ ble: { phones: 1 } }));
    fireEvent.click(screen.getByTestId("phone-allow"));
    await waitFor(() => expect(screen.getByTestId("phone-open")).toHaveTextContent("A phone can pair with the dongle for the next 60 seconds."));
  });

  it("says so when 4 phones are paired", async () => {
    await settings(board({ ble: { phones: 4 } }));
    fireEvent.click(screen.getByTestId("phone-allow"));
    await waitFor(() => expect(screen.getByTestId("phone-full")).toHaveTextContent("The dongle already has 4 phones paired. This page can't remove a phone yet."));
  });

  it("has no phone card without BLE", async () => {
    await settings(board());
    expect(screen.queryByTestId("phone-card")).toBeNull();
  });
});
