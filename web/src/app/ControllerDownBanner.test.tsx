import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { decodeHomeSnapshot, emptyHomeSnapshot, encodeHomeSnapshotForTest } from "../proto/telemetry";
import { ControllerDownBanner } from "./ControllerDownBanner";

describe("controller down", () => {
  it("round-trips flags2 bit3 through the telemetry codec", () => {
    const extras = { libraryRev: 1, hostPreviewActive: false, deviceEditorOpen: false, deviceEditorEffectId: 0, presetsReady: true, codecFallbackReason: 0, radioRev: 0, batteryPercent: null };
    const down = decodeHomeSnapshot(encodeHomeSnapshotForTest({ ...emptyHomeSnapshot(), snapSeq: 1, extras: { ...extras, controllerUnresponsive: true } }))!;
    const up = decodeHomeSnapshot(encodeHomeSnapshotForTest({ ...emptyHomeSnapshot(), snapSeq: 1, extras }))!;
    expect(down.extras?.controllerUnresponsive).toBe(true);
    expect(up.extras?.controllerUnresponsive).toBe(false);
  });

  it("offers the repair, not a Settings path", () => {
    const go = vi.fn();
    render(<ControllerDownBanner onRepair={go} />);
    expect(screen.getByRole("alert").textContent).toContain("Bluetooth chip not responding");
    expect(screen.getByRole("alert").textContent).not.toContain("Settings");
    fireEvent.click(screen.getByRole("button", { name: "Repair Bluetooth" }));
    expect(go).toHaveBeenCalledTimes(1);
  });
});
