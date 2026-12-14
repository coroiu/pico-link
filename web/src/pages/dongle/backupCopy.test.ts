import { describe, expect, it } from "vitest";
import * as C from "./backupCopy";
import { OpError } from "../../proto/ops";
import type { BackupFailure } from "../../session/backup";
import { MIGRATE, loadedGolden, summaryOf } from "../../test/backupHarness";

describe("plural helpers", () => {
  it("singular and plural", () => {
    expect([C.effects(1), C.effects(2), C.effects(0)]).toEqual(["1 sound profile", "2 sound profiles", "0 sound profiles"]);
    expect([C.headphones(1), C.headphones(3)]).toEqual(["1 pair of headphones", "3 headphones"]);
    expect([C.changes(1), C.changes(7)]).toEqual(["1 change", "7 changes"]);
    expect([C.items(1), C.items(2)]).toEqual(["1 item", "2 items"]);
  });
});

describe("review strings", () => {
  it("board names, made line", () => {
    expect(C.boardName("pimoroni_pico_plus2_w")).toBe("a Pimoroni Pico Plus 2 W");
    expect(C.boardName("pico_link_hw")).toBe("a Pico Link board");
    expect(C.boardName("unknown")).toBe("an unknown board");
    expect(C.formatMade("2026-12-06T10:00:00Z", "0.9.3", "pico_link_hw")).toMatch(/^Made .+ on a Pico Link board · firmware 0\.9\.3$/);
    expect(C.formatMade("", "", "unknown")).toBe("Made on an unknown board");
    expect(C.formatMade("garbage", "1.0", "unknown")).toBe("Made on an unknown board · firmware 1.0");
  });
  it("settings, device tags, pairing notes", () => {
    expect(C.settingsChanged(0)).toBe("already the same");
    expect(C.settingsChanged(3)).toBe("3 changed");
    expect(C.deviceTag("newKeyless", null)).toEqual({ tag: "added · needs pairing", needsPairing: true, effect: "profile Off" });
    expect(C.deviceTag("updateBonded", "Warm")).toEqual({ tag: "updated · stays paired", needsPairing: false, effect: "profile Warm" });
    expect(C.deviceTag("updateKeyless", "Warm").tag).toBe("updated · needs pairing");
    expect(C.pairingNote(["XM5"])).toBe("XM5 will need pairing on this board. Pairings can't be copied between boards. Everything else about it is restored, so you only pair once.");
    expect(C.pairingNote(["A", "B"])).toContain("2 headphones will need pairing on this board: A, B.");
    expect(C.needsPairingAfter(["A"])).toBe("A needs pairing.");
    expect(C.needsPairingAfter(["A", "B"])).toBe("2 headphones need pairing: A, B.");
    expect(C.newerFirmwareNote(3)).toContain("3 items in it aren't understood");
    expect(C.restoreButton(1)).toBe("Restore 1 change");
    expect(C.progressText(2, 7)).toBe("Restoring... 2 of 7");
  });
  it("store-full detail", () => {
    expect(C.storeFullDetail(2, 1, 8, 8)).toBe("It holds up to 8 sound profiles and 8 headphones. To make room, delete 2 sound profiles and forget 1 pair of headphones, then try again.");
    expect(C.storeFullDetail(0, 3, 8, 8)).toContain("To make room, forget 3 headphones, then");
  });
  it("partial text names the failed record", async () => {
    const loaded = (await loadedGolden()).summary;
    const plan = summaryOf(MIGRATE);
    const st = { state: "complete" as const, done: 7, total: 7, failed: 1, failedKind: "device" as const, failedIndex: 1 };
    expect(C.partialText(st, 7, plan, loaded)).toBe('6 of 7 changes were saved. "Pixel Buds" couldn\'t be saved.');
    expect(C.partialText({ ...st, failed: 3, failedKind: "effect", failedIndex: 0 }, 7, plan, loaded)).toBe('4 of 7 changes were saved. "Warm" and 2 more couldn\'t be saved.');
    expect(C.partialText({ ...st, failedIndex: 9 }, 7, plan, loaded)).toBe("6 of 7 changes were saved. 1 item couldn't be saved.");
  });
});

describe("fileErrorCopy", () => {
  it("one message and button per kind", () => {
    expect(C.fileErrorCopy({ kind: "notBackup" })).toEqual({ text: "This isn't a Pico Link backup file.", action: "chooseAnother", button: "Choose another file" });
    expect(C.fileErrorCopy({ kind: "unsupportedVersion", version: 2 })).toMatchObject({ action: "reload", button: "Reload page", text: expect.stringContaining("newer version of this page") });
    expect(C.fileErrorCopy({ kind: "corrupt" }).text).toBe("This backup file is damaged and can't be read.");
    expect(C.fileErrorCopy({ kind: "shaMismatch" }).text).toContain("changed or cut short");
    expect(C.fileErrorCopy({ kind: "badImage", code: "unsupportedProto" }).text).toContain("newer firmware");
    expect(C.fileErrorCopy({ kind: "badImage", code: "badCrc" }).text).toBe("This backup file is damaged and can't be read.");
  });
});

describe("failureCopy", () => {
  const f = (failure: BackupFailure, phase: C.FailurePhase = "before") => C.failureCopy(failure, phase, null, null);
  it("appends 'Nothing was changed.' before apply, never during", () => {
    expect(f({ kind: "notReady" }).text).toBe("The dongle is still starting up. Try again in a few seconds. Nothing was changed.");
    expect(f({ kind: "busy", reason: "editor" }).text).toContain("sound profile is being edited on the dongle. Close it there (press B), then try again. Nothing was changed.");
    expect(f({ kind: "busy", reason: "device" }).text).toContain("busy pairing or connecting headphones");
    expect(f({ kind: "rejected", error: OpError.Conflict }, "during").text).toBe("The dongle refused the restore (error Conflict).");
    expect(f({ kind: "rejected", error: OpError.Conflict }).text).toBe("The dongle refused the restore (error Conflict). Nothing was changed.");
  });
  it("noSession / conflict by phase", () => {
    expect(f({ kind: "noSession" }).text).toBe("The dongle dropped the upload. Try again. Nothing was changed.");
    expect(f({ kind: "conflict" }, "applyRefused").text).toBe("The dongle's contents keep changing. Close any open screens on the dongle, then try again. Nothing was changed.");
    expect(f({ kind: "noSession" }, "during")).toMatchObject({ action: "restoreAgain", button: "Restore again", text: expect.stringContaining("Lost contact with the dongle during the restore") });
  });
  it("transport / timeout by phase", () => {
    expect(f({ kind: "timeout" }).text).toBe("Lost contact with the dongle. Check it's plugged in, then try again. Nothing was changed.");
    expect(f({ kind: "transport", message: "x" }, "during").action).toBe("restoreAgain");
  });
  it("crc, badReply, unavailable, storeFull", () => {
    expect(f({ kind: "crcMismatch" })).toMatchObject({ text: "The backup got garbled on its way from the dongle. Try again.", action: "retry" });
    expect(f({ kind: "badReply" })).toMatchObject({ action: "reload", button: "Reload page" });
    expect(f({ kind: "unavailable" }).text).toBe(C.COPY.gateBody);
    expect(f({ kind: "storeFull", effectsOver: 1, devicesOver: 0 }).text).toBe(C.COPY.storeFullTitle);
  });
  it("invalidContent names the record and the problem for every error", async () => {
    const loaded = (await loadedGolden()).summary;
    const plan = summaryOf(MIGRATE);
    const inv = (error: number, section: "effects" | "devices" | null, index: number) => C.failureCopy({ kind: "invalidContent", error: error as never, section, index, band: 0, value: 0 }, "before", plan, loaded);
    expect(inv(OpError.GainRange, "effects", 1).text).toBe('The sound profile "Bright" in this backup has a gain outside the allowed range, so it can\'t be restored. Nothing was changed.');
    expect(inv(OpError.FreqRange, "devices", 0).text).toContain('The headphones "XM5" in this backup has a frequency outside the allowed range');
    expect(inv(OpError.QRange, null, 0).text).toMatch(/^Something in this backup has a Q value/);
    expect(inv(OpError.PreampRange, "effects", 99).text).toMatch(/^Something .* a preamp outside/);
    expect(inv(OpError.BandCount, "effects", 0).text).toContain("too many bands");
    expect(inv(OpError.ReservedBandKind, "effects", 0).text).toContain("a band type this firmware doesn't know");
    expect(inv(OpError.NameInvalid, "effects", 0).text).toContain("a name that isn't allowed");
    expect(inv(OpError.NameTaken, "effects", 0).text).toContain("the same name as another sound profile in the backup");
    expect(inv(OpError.InvalidRequest, null, 0).text).toContain("damaged data");
    expect(inv(OpError.BlobVersion, "effects", 0).text).toContain("newer firmware");
  });
  it("exportFailureCopy never says nothing was changed", () => {
    expect(C.exportFailureCopy({ kind: "notReady" }).text).toBe("The dongle is still starting up. Try again in a few seconds.");
    expect(C.exportFailureCopy({ kind: "transport", message: "x" }).text).toContain("Lost contact");
  });
});
