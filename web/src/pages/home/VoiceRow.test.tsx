// The microphone pill, row and switch (`pico-link-1q4u.14`).
import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ClockOffsetEstimator } from "../../session/clock";
import { OutLevelBallistics } from "../../meter/ballistics";
import { decodeHomeSnapshot, emptyHomeSnapshot, encodeHomeSnapshotForTest, HOME_SNAPSHOT_EXTRAS_LEN } from "../../proto/telemetry";
import type { HomeSnapshot, VoiceStatus } from "../../proto/telemetry";
import { encodeSetVoiceModeRequest } from "../../proto/ops";
import { buildFaultRows } from "./faults";
import { HomeStack } from "./HomeStack";
import { StatusPill } from "../../app/StatusPill";
import { HomeStatus } from "./HomeStatus";

function snapshot(voice?: VoiceStatus): HomeSnapshot {
  const s = { ...emptyHomeSnapshot(), linkConnected: true, codecWord: "LDAC", kbps: 990, kbpsIsLive: true, kbpsAdaptive: true };
  return voice ? { ...s, voice } : s;
}

function stack(text: HomeSnapshot, onSetVoice?: (on: boolean) => Promise<boolean>) {
  return <HomeStack snapshotRef={{ current: text }} ballistics={new OutLevelBallistics()} clock={new ClockOffsetEstimator()} text={text} onEditFx={() => {}} onSetVoice={onSetVoice} />;
}

function chrome(text: HomeSnapshot) {
  return (
    <>
      <HomeStatus text={text} />
      <StatusPill text={text} controllerDown={false} onClick={() => {}} />
    </>
  );
}

describe("HD voice on the web", () => {
  it("shows nothing for a board without voice or firmware that predates it", () => {
    const extras = { libraryRev: 1, hostPreviewActive: false, deviceEditorOpen: false, deviceEditorEffectId: 0, presetsReady: true, codecFallbackReason: 0, radioRev: 0, batteryPercent: null };
    const notOffered = decodeHomeSnapshot(encodeHomeSnapshotForTest({ ...snapshot(), extras }))!;
    const older = decodeHomeSnapshot(encodeHomeSnapshotForTest({ ...snapshot({ state: "on", codec: "mSBC" }), extras }).slice(0, HOME_SNAPSHOT_EXTRAS_LEN))!;
    for (const s of [notOffered, older]) {
      expect(s.voice).toBeUndefined();
      const { unmount } = render(
        <>
          {chrome(s)}
          {stack(s, vi.fn())}
        </>,
      );
      expect(screen.queryByTestId("voice-row")).toBeNull();
      expect(screen.queryByTestId("home-mic")).toBeNull();
      expect(screen.queryByTestId("pill-mic")).toBeNull();
      unmount();
    }
  });

  it("shows the MIC mark, on Home and in the pill, only while the mic could be listening", () => {
    const { rerender } = render(chrome(snapshot({ state: "off" })));
    expect(screen.queryByTestId("home-mic")).toBeNull();
    rerender(chrome(snapshot({ state: "starting" })));
    expect(screen.queryByTestId("home-mic")).toBeNull();
    rerender(chrome(snapshot({ state: "on", codec: "mSBC" })));
    expect(screen.getByTestId("home-mic").textContent).toBe("MIC");
    expect(screen.getByTestId("pill-mic").textContent).toBe("MIC");
    rerender(chrome(snapshot({ state: "stopping" })));
    expect(screen.getByTestId("home-mic")).toBeTruthy();
  });

  it("never sends without a click, and sends an explicit state on one", async () => {
    const send = vi.fn().mockResolvedValue(true);
    const { rerender } = render(stack(snapshot({ state: "off" }), send));
    rerender(stack(snapshot({ state: "on", codec: "mSBC" }), send));
    rerender(stack(snapshot(), send)); // headset gone
    rerender(stack(snapshot({ state: "off" }), send)); // and back
    expect(send).not.toHaveBeenCalled();

    await act(async () => void fireEvent.click(screen.getByTestId("voice-switch")));
    expect(send.mock.calls).toEqual([[true]]);
    rerender(stack(snapshot({ state: "on", codec: "mSBC" }), send));
    await act(async () => void fireEvent.click(screen.getByTestId("voice-switch")));
    expect(send.mock.calls).toEqual([[true], [false]]);
  });

  it("disables the switch while switching and follows the voice codec", () => {
    const { rerender } = render(stack(snapshot({ state: "starting" }), vi.fn()));
    expect((screen.getByTestId("voice-switch") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("voice-caption").textContent).toBe("Starting mic...");
    rerender(stack(snapshot({ state: "on", codec: "CVSD" }), vi.fn()));
    expect(screen.getByTestId("home-eyebrow-label").textContent).toBe("CVSD");
    expect(screen.getByTestId("home-eyebrow-qualifier").textContent).toBe("VOICE");
    expect(screen.getByTestId("home-hero").textContent).toBe("Voice 8 kHz");
    expect(screen.getByTestId("voice-switch").getAttribute("aria-checked")).toBe("true");
  });

  it("says so when the dongle refuses", async () => {
    render(stack(snapshot({ state: "off" }), vi.fn().mockResolvedValue(false)));
    await act(async () => void fireEvent.click(screen.getByTestId("voice-switch")));
    expect(screen.getByTestId("voice-caption").textContent).toContain("didn't switch");
  });

  it("carries the two mic fault rows and encodes the op", () => {
    const s = snapshot({ state: "failed", reason: "didNotStart" });
    s.faults = { ...s.faults, mic_start_failed: { count: 1, firstSeenMs: 10, lastSeenMs: 10, value: { kind: "none" } }, mic_link_dropped: { count: 2, firstSeenMs: 5, lastSeenMs: 5, value: { kind: "none" } } };
    expect(buildFaultRows(s.faults, 20).map((r) => r.name)).toEqual(["Mic didn't start", "Mic link dropped"]);
    expect(Array.from(encodeSetVoiceModeRequest(7, true))).toEqual([1, 22, 7, 0, 1]);
  });
});
