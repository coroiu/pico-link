// Which state Home and the pill show, from `GET_RADIO`.
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { emptyRadioSnapshot, type RadioSnapshot } from "../proto/radio";
import { emptyLibrarySnapshot } from "../proto/library";
import { emptyHomeSnapshot, type HomeSnapshot } from "../proto/telemetry";
import type { RadioState } from "../session/radio";
import type { LibraryState } from "../session/library";
import { radioActivity } from "./radioActivity";
import { StatusPill } from "./StatusPill";

const radio = (over: Partial<RadioSnapshot>): RadioState => ({ phase: "ready", snapshot: { ...emptyRadioSnapshot(1), ...over }, outcome: undefined, ownScanSeq: null, scanPending: false });
const library = { phase: "ready", snapshot: { ...emptyLibrarySnapshot(1), devices: [{ addr: "AA", name: "Saved", presetId: 0, connected: false, codecs: 0, codecPin: 0 }] } } as LibraryState;
const text: HomeSnapshot = { ...emptyHomeSnapshot(), linkConnected: true, deviceName: "Saved", codecWord: "LDAC" };
const attempt = (addr: string, step: "connecting" | "disconnecting") => ({ seq: 1, addr, initiator: "device" as const, step, retries: 0 });

describe("radioActivity", () => {
  it("is searching from the moment the board claims the scan", () => {
    expect(radioActivity(radio({ scanOwner: "device" }), library, text)).toEqual({ kind: "searching", by: "device" });
    expect(radioActivity(radio({}), library, text)).toBeUndefined();
  });

  it("tells pairing, connecting and switching apart", () => {
    const mode = (addr: string, step: "connecting" | "disconnecting") => {
      const a = radioActivity(radio({ attempt: attempt(addr, step), scan: [{ addr: "BB", bars: 3, alreadyPaired: false, name: "New" }] }), library, text);
      return a?.kind === "attempt" ? [a.mode, a.name] : undefined;
    };
    expect(mode("AA", "connecting")).toEqual(["connecting", "Saved"]);
    expect(mode("BB", "connecting")).toEqual(["pairing", "New"]);
    expect(mode("BB", "disconnecting")).toEqual(["switching", "New"]);
  });

  it("an open pairing screen counts only while no music plays", () => {
    expect(radioActivity(radio({ deviceWizardOpen: true }), library, text)).toEqual({ kind: "choosing" });
    expect(radioActivity(radio({ deviceWizardOpen: true }), library, { ...text, levelPresent: true })).toBeUndefined();
  });

  it("the pill says what the radio is doing, not the old link", () => {
    render(<StatusPill text={text} controllerDown={false} activity={{ kind: "searching", by: "device" }} onClick={() => {}} />);
    expect(screen.getByTestId("status-pill").textContent).toBe("Searching for headphones");
  });
});
