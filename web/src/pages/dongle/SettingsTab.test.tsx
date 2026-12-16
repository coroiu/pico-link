import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SettingsTab } from "./SettingsTab";
import { FakeTransport } from "../../transport/fake";
import { BackupController, createFlowStore } from "../../session/backupController";
import { LibraryController } from "../../session/library";
import { Session } from "../../session/session";
import type { FakeBackupDevice } from "../../transport/fakeBackup";
import { OpError } from "../../proto/ops";
import { FAST, fakeDevice, goldenFileText, homeSnapshot, libraryWith, planPayload, startSession } from "../../test/backupHarness";

const sessions: Session[] = [];
const controllers: { stop(): void }[] = [];
afterEach(async () => {
  cleanup();
  for (const c of controllers.splice(0)) c.stop();
  for (const s of sessions.splice(0)) await s.stop();
});

const DONE = Uint8Array.of(4, 7, 7, 0, 0, 0);

async function mount(dev: FakeBackupDevice, opts: { editorOpen?: boolean; onGoEffects?: () => void } = {}) {
  const session = await startSession(dev);
  sessions.push(session);
  const library = new LibraryController(session, { opStatusPollMs: 0 });
  library.start();
  await library.refreshLibrary();
  const downloads: string[] = [];
  const controller = new BackupController(session, createFlowStore(), { backup: FAST, download: (n) => downloads.push(n), eventTarget: { addEventListener() {}, removeEventListener() {} } });
  controller.start();
  controllers.push(controller, library);
  const ui = render(<SettingsTab controller={controller} library={library} editorOpen={opts.editorOpen ?? false} onGoEffects={opts.onGoEffects ?? (() => {})} />);
  return { ui, controller, dev, downloads };
}

async function pickFile(text?: string) {
  const input = screen.getByTestId("restore-file-input") as HTMLInputElement;
  const f = new File([text ?? (await goldenFileText())], "pico-link-backup-test.json", { type: "application/json" });
  fireEvent.change(input, { target: { files: [f] } });
}

const review = async () => screen.findByTestId("restore-review");

describe("SettingsTab gates and idle", () => {
  it("over Bluetooth the gate says to use a USB cable, not that the firmware is old", async () => {
    await mount(fakeDevice({ kind: "ble" }));
    const gate = screen.getByTestId("backup-firmware-gate");
    expect(gate).toHaveTextContent("Connect with a USB cable");
    expect(gate).not.toHaveTextContent("newer firmware");
    expect(screen.queryByTestId("backup-card")).toBeNull();
  });

  it("old firmware shows the gate and no backup cards", async () => {
    await mount(fakeDevice({ withoutBackupOps: true }));
    expect(screen.getByTestId("backup-firmware-gate")).toHaveTextContent("This function needs newer firmware");
    expect(screen.getByTestId("backup-firmware-gate")).toHaveTextContent("Update its firmware, then reload this page.");
    expect(screen.queryByTestId("backup-card")).toBeNull();
  });

  it("idle: both cards, exact copy, live board line", async () => {
    await mount(fakeDevice());
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Dongle");
    expect(screen.getByTestId("backup-card")).toHaveTextContent("Not included: Bluetooth pairings.");
    expect(screen.getByTestId("backup-card")).toHaveTextContent("No keys or passwords.");
    expect(screen.getByTestId("backup-board-line")).toHaveTextContent("This board: 1 sound profile, 1 pair of headphones.");
    expect(screen.getByTestId("restore-card")).toHaveTextContent("Nothing on this board is deleted.");
    expect(screen.getByTestId("restore-choose")).toHaveTextContent("Choose backup file...");
    expect(screen.getByTestId("restore-card")).toHaveTextContent("or drop it here");
  });
});

describe("Backup card", () => {
  it("downloads and confirms with counts from the file", async () => {
    const m = await mount(fakeDevice());
    fireEvent.click(screen.getByTestId("backup-download"));
    const saved = await screen.findByTestId("backup-saved");
    expect(saved).toHaveTextContent(/Saved pico-link-backup-pimoroni_pico_plus2_w-\d{8}\.json: 2 sound profiles, 2 headphones and settings\./);
    expect(m.downloads).toHaveLength(1);
    expect(saved).toHaveAttribute("role", "status");
  });
  it("shows a retryable error", async () => {
    await mount(fakeDevice({ image: undefined }));
    fireEvent.click(screen.getByTestId("backup-download"));
    const err = await screen.findByTestId("backup-error");
    expect(err).toHaveAttribute("role", "alert");
    expect(err).toHaveTextContent("The dongle is still starting up. Try again in a few seconds.");
    expect(screen.getByTestId("backup-download")).toBeEnabled();
  });
});

describe("Restore: file errors", () => {
  it.each([
    ["nope{", "This isn't a Pico Link backup file."],
    [JSON.stringify({ format: "pico-link-backup", version: 1, image: 5, sha256: "x" }), "This backup file is damaged and can't be read."],
  ])("%s", async (text, copy) => {
    await mount(fakeDevice());
    await pickFile(text);
    const err = await screen.findByTestId("restore-file-error");
    expect(err).toHaveTextContent(copy);
    expect(screen.getByTestId("restore-choose")).toHaveTextContent("Choose another file");
  });
  it("edited file -> sha copy; newer page version -> Reload button", async () => {
    await mount(fakeDevice());
    const obj = JSON.parse(await goldenFileText());
    await pickFile(JSON.stringify({ ...obj, sha256: "0".repeat(64) }));
    expect(await screen.findByTestId("restore-file-error")).toHaveTextContent("changed or cut short");
    await pickFile(JSON.stringify({ ...obj, version: 5 }));
    await waitFor(() => expect(screen.getByTestId("restore-file-error")).toHaveTextContent("newer version of this page"));
    expect(screen.getByTestId("restore-error-action")).toHaveTextContent("Reload page");
  });
});

describe("Restore: review", () => {
  it("lists changes, pairing note, merge + audio sentences, checkbox on, count on the button", async () => {
    await mount(fakeDevice());
    await pickFile();
    const r = await review();
    expect(screen.getByTestId("restore-filename")).toHaveTextContent("pico-link-backup-test.json");
    expect(screen.getByTestId("restore-made")).toHaveTextContent("on a Pimoroni Pico Plus 2 W · firmware 0.9.3");
    const list = screen.getByTestId("restore-list");
    expect(list).toHaveTextContent("3 changed");
    expect(list).toHaveTextContent("Warm replaces the one on this board");
    expect(list).toHaveTextContent("Bright new");
    expect(list).toHaveTextContent("XM5 added · needs pairing · profile Off");
    expect(list).toHaveTextContent("Pixel Buds added · needs pairing · profile Warm");
    expect(screen.getByTestId("restore-pairing-note")).toHaveTextContent("2 headphones will need pairing on this board: XM5, Pixel Buds.");
    expect(r).toHaveTextContent("Nothing on this board is deleted. Sound profiles and headphones that are only on this board stay as they are.");
    expect(r).toHaveTextContent("Audio may drop out for a moment while the board saves.");
    expect(screen.getByTestId("restore-backup-first")).toBeChecked();
    expect(screen.getByTestId("restore-confirm")).toHaveTextContent("Restore 7 changes");
    expect(screen.queryByTestId("restore-newer-fw")).toBeNull();
    expect(screen.getByRole("heading", { name: "Restore from backup" })).toHaveFocus();
  });
  it("newer-firmware note when items are skipped", async () => {
    await mount(fakeDevice({ planStatus: { payload: planPayload({ settings: 3, create: 1, overwrite: 1, devNew: 2, devUpd: 0, needPair: 2, skipped: 3, decisions: [1, 1] }) } }));
    await pickFile();
    await review();
    expect(screen.getByTestId("restore-newer-fw")).toHaveTextContent("made by newer firmware. 3 items in it aren't understood");
  });
  it("hides the back-up-first checkbox on an empty board (D2)", async () => {
    await mount(fakeDevice({ library: libraryWith([], 0) }));
    await pickFile();
    await review();
    expect(screen.queryByTestId("restore-backup-first")).toBeNull();
  });
  it("editor open disables Restore with the reason", async () => {
    await mount(fakeDevice(), { editorOpen: true });
    await pickFile();
    await review();
    expect(screen.getByTestId("restore-confirm")).toBeDisabled();
    expect(screen.getByTestId("restore-editor-open")).toHaveTextContent("A sound profile is being edited on the dongle. Close it there (press B) to continue.");
  });
  it("falls back to counts when per-name tags disagree with the plan", async () => {
    await mount(fakeDevice({ library: libraryWith(["Other"], 1) }));
    await pickFile();
    await review();
    expect(screen.getByTestId("restore-list")).toHaveTextContent("1 new, 1 replaced");
  });
  it("Cancel and Esc return to idle, send ABORT, and refocus Choose", async () => {
    const m = await mount(fakeDevice());
    await pickFile();
    await review();
    fireEvent.click(screen.getByTestId("restore-cancel"));
    await waitFor(() => expect(screen.getByTestId("restore-choose")).toBeInTheDocument());
    expect(screen.getByTestId("restore-choose")).toHaveFocus();
    expect(m.dev.requests.at(-1)![1]).toBe(19);
    await pickFile();
    fireEvent.keyDown(await review(), { key: "Escape" });
    await waitFor(() => expect(screen.getByTestId("restore-choose")).toBeInTheDocument());
  });
  it("up to date: nothing to restore + Done", async () => {
    await mount(fakeDevice({ planStatus: { payload: planPayload({ settings: 0, create: 0, overwrite: 0, devNew: 0, devUpd: 0, needPair: 0, decisions: [2, 2] }) } }));
    await pickFile();
    expect(await screen.findByTestId("restore-uptodate")).toHaveTextContent("This board already matches the backup. Nothing to restore.");
    fireEvent.click(screen.getByTestId("restore-done"));
    await waitFor(() => expect(screen.getByTestId("restore-choose")).toBeInTheDocument());
  });
});

describe("Restore: store full", () => {
  it("explains how much to free, links to Effects, can check again", async () => {
    const onGoEffects = vi.fn();
    await mount(fakeDevice({ planStatus: { error: OpError.StoreFull, payload: Uint8Array.of(2, 1) } }), { onGoEffects });
    await pickFile();
    const sf = await screen.findByTestId("restore-store-full");
    expect(sf).toHaveTextContent("This board doesn't have room for this backup.");
    expect(sf).toHaveTextContent("It holds up to 8 sound profiles and 8 headphones. To make room, delete 2 sound profiles and forget 1 pair of headphones, then try again.");
    expect(sf).toHaveTextContent("Forget headphones on the Headphones page, or on the dongle: Headphones, select them, press X.");
    fireEvent.click(screen.getByTestId("restore-go-effects"));
    expect(onGoEffects).toHaveBeenCalled();
    expect(screen.getByTestId("restore-check-again")).toBeEnabled();
  });
});

describe("Restore: apply", () => {
  it("done: count saved + how to pair", async () => {
    const m = await mount(fakeDevice({ restoreStatuses: [DONE] }));
    await pickFile();
    await review();
    fireEvent.click(screen.getByTestId("restore-backup-first")); // off
    fireEvent.click(screen.getByTestId("restore-confirm"));
    const done = await screen.findByTestId("restore-done-panel");
    expect(done).toHaveTextContent("Restore complete");
    expect(done).toHaveTextContent("7 changes saved on this board.");
    expect(screen.getByTestId("restore-pairing-after")).toHaveTextContent("2 headphones need pairing: XM5, Pixel Buds.");
    expect(screen.getByTestId("restore-pairing-after")).toHaveTextContent("press A");
    expect(m.downloads).toHaveLength(0);
  });
  it("checked checkbox downloads a backup first", async () => {
    const m = await mount(fakeDevice({ restoreStatuses: [DONE] }));
    await pickFile();
    await review();
    fireEvent.click(screen.getByTestId("restore-confirm"));
    await screen.findByTestId("restore-done-panel");
    expect(m.downloads).toHaveLength(1);
  });
  it("shows progress while applying", async () => {
    await mount(fakeDevice({ restoreStatuses: [Uint8Array.of(3, 3, 7, 0, 0, 0)] }));
    await pickFile();
    await review();
    fireEvent.click(screen.getByTestId("restore-backup-first"));
    fireEvent.click(screen.getByTestId("restore-confirm"));
    await waitFor(() => expect(screen.getByTestId("restore-progress-text")).toHaveTextContent("Restoring... 3 of 7"));
    expect(screen.getByTestId("restore-applying")).toHaveTextContent("Keep the dongle plugged in.");
    expect(screen.getByRole("progressbar")).toHaveAttribute("max", "7");
    expect(screen.getByTestId("backup-download")).toBeDisabled();
  });
  it("partial: names the failed record and offers Restore again", async () => {
    await mount(fakeDevice({ restoreStatuses: [Uint8Array.of(4, 7, 7, 1, 2, 1)] }));
    await pickFile();
    await review();
    fireEvent.click(screen.getByTestId("restore-confirm"));
    const p = await screen.findByTestId("restore-partial-panel");
    expect(p).toHaveTextContent("Restore partly finished");
    expect(screen.getByTestId("restore-partial-text")).toHaveTextContent('6 of 7 changes were saved. "Pixel Buds" couldn\'t be saved.');
    expect(p).toHaveTextContent("It's safe to repeat");
    expect(screen.getByTestId("restore-again")).toBeInTheDocument();
  });
});

describe("Restore: device failures", () => {
  it("busy device while staging: copy + Try again", async () => {
    await mount(fakeDevice({ planStatus: { error: OpError.DeviceBusy } }));
    await pickFile();
    const f = await screen.findByTestId("restore-failed");
    expect(f).toHaveTextContent("The dongle is busy pairing or connecting headphones. Wait for it to finish, then try again. Nothing was changed.");
    expect(screen.getByTestId("restore-error-action")).toHaveTextContent("Try again");
  });
  it("invalid content names the effect", async () => {
    await mount(fakeDevice({ planStatus: { error: OpError.GainRange, effectId: 2, line: 1 } }));
    await pickFile();
    expect(await screen.findByTestId("restore-failed")).toHaveTextContent('The sound profile "Bright" in this backup has a gain outside the allowed range, so it can\'t be restored. Nothing was changed.');
    expect(screen.getByTestId("restore-error-action")).toHaveTextContent("Choose another file");
  });
  it("backup-first failure offers Try again and Restore without a backup", async () => {
    const dev = fakeDevice({ restoreStatuses: [DONE] });
    await mount(dev);
    await pickFile();
    await review();
    (dev as unknown as { image: undefined }).image = undefined;
    fireEvent.click(screen.getByTestId("restore-confirm"));
    const f = await screen.findByTestId("restore-backup-failed");
    expect(f).toHaveTextContent("Couldn't save a backup of this board, so nothing was restored.");
    fireEvent.click(screen.getByTestId("restore-without-backup"));
    await screen.findByTestId("restore-done-panel");
  });
});


describe("Audio", () => {
  const connect = async (device: FakeTransport) => {
    const session = new Session(device, { now: () => 0, visibilityDocument: undefined });
    await session.start();
    sessions.push(session);
    const library = new LibraryController(session, { opStatusPollMs: 0 });
    library.start();
    await library.refreshLibrary();
    const controller = new BackupController(session, createFlowStore(), { eventTarget: { addEventListener() {}, removeEventListener() {} } });
    controllers.push(controller, library);
    render(<SettingsTab controller={controller} library={library} editorOpen={false} onGoEffects={() => {}} />);
    return library;
  };

  it("saves Buffer and the lowest Adaptive quality on the dongle", async () => {
    const library = await connect(new FakeTransport({ snapshot: () => homeSnapshot(), enableLibrary: true }));
    expect(screen.getByRole("button", { name: "Low latency" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "Stable" }));
    await waitFor(() => expect(library.store.getSnapshot().snapshot?.cushionPolicy).toBe(2));
    await waitFor(() => expect(screen.getByRole("button", { name: "198 kbps" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "198 kbps" }));
    await waitFor(() => expect(library.store.getSnapshot().snapshot?.abrFloor).toBe(3));
  });

  it("is hidden on firmware without the two ops", async () => {
    await connect(fakeDevice());
    expect(screen.queryByTestId("buffer-card")).toBeNull();
    expect(screen.queryByTestId("floor-card")).toBeNull();
  });

  it("shows a failed save", async () => {
    const library = await connect(new FakeTransport({ snapshot: () => homeSnapshot(), enableLibrary: true }));
    vi.spyOn(library, "setCushionPolicy").mockResolvedValue({ kind: "rejected" } as never);
    fireEvent.click(screen.getByRole("button", { name: "Stable" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("did not accept");
  });
});
