// The hero's state vocabulary (`core/src/render/hero.rs` and the web redesign).
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ClockOffsetEstimator } from "../../session/clock";
import { OutLevelBallistics } from "../../meter/ballistics";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import type { ConnectStep } from "../../proto/radio";
import type { RadioActivity } from "../../app/radioActivity";
import type { HomeSnapshot } from "../../proto/telemetry";
import { applyHomeKnobs, parseHomeKnobs } from "../../dev/homeKnobs";
import { HomeHero, NO_LINK_HINT, VOICE_HINT } from "./HomeHero";

function live(over: Partial<HomeSnapshot> = {}): HomeSnapshot {
  return { ...emptyHomeSnapshot(), uptimeMs: 100_000, linkConnected: true, codecWord: "LDAC", kbps: 990, kbpsIsLive: true, kbpsAdaptive: true, levelPresent: true, receivedMs: 100_000, deviceName: "Sony WH-1000XM5", volumePresent: true, volumeLevel: 100, ...over };
}

function show(text: HomeSnapshot, over: Partial<React.ComponentProps<typeof HomeHero>> = {}) {
  return render(<HomeHero snapshotRef={{ current: text }} ballistics={new OutLevelBallistics()} clock={new ClockOffsetEstimator()} text={text} controllerDown={false} saved={2} canManage onEditSound={() => {}} {...over} />);
}

function attempt(mode: "connecting" | "pairing" | "switching", step: ConnectStep): RadioActivity {
  return { kind: "attempt", mode, name: "Aster H9", attempt: { seq: 1, addr: "02:00:00:00:00:01", initiator: "device", step, retries: 0 } };
}

const t = (id: string) => screen.getByTestId(id).textContent;

describe("Home hero", () => {
  it("streaming: the bitrate number is the hero, under the name, the codec and Adaptive", () => {
    show(live({ fxPresetName: "Warm" }));
    expect(t("home-device-name")).toBe("Sony WH-1000XM5");
    expect(t("home-hero")).toBe("990");
    expect(t("home-unit")).toBe("kbps");
    expect(t("home-eyebrow-label")).toBe("LDAC");
    expect(screen.getByTestId("home-eyebrow-label").className).toContain("field-c-accent");
    expect(t("home-eyebrow-qualifier")).toBe("· Adaptive");
    expect(t("home-hint")).toBe("Volume 79%, set on this computer · Sound: Warm");
    expect(screen.getByTestId("home-hero").className).not.toContain("field-c-ink4");
  });

  it.each([
    ["LDAC", {}],
    ["aptX HD", { codecWord: "aptX HD", kbps: 576, kbpsIsLive: false, kbpsAdaptive: false }],
  ])("idle on %s: says nothing is playing, no number, and what to check", (codec, over) => {
    show(live({ ...over, receivedMs: 90_000 }));
    expect(t("home-hero")).toBe("Nothing playing");
    expect(screen.queryByTestId("home-unit")).toBeNull();
    expect(t("home-eyebrow-label")).toBe(codec);
    expect(t("home-hint")).toContain("choose Pico Link as this computer's sound output");
  });

  it("the level meter is drawn by default and absent with showMeter false (Bluetooth)", () => {
    const { unmount } = show(live());
    expect(screen.getByTestId("out-meter")).toBeTruthy();
    unmount();
    show(live(), { showMeter: false });
    expect(screen.queryByTestId("out-meter")).toBeNull();
    expect(t("home-hero")).toBe("990");
  });

  it("a codec without a live rate shows its nominal one while sound flows", () => {
    show(live({ codecWord: "aptX HD", kbps: 576, kbpsIsLive: false, kbpsAdaptive: false, fxPresetName: "Warm" }));
    expect(t("home-hero")).toBe("576");
    expect(t("home-unit")).toBe("kbps");
    expect(t("home-hint")).toBe("Volume 79%, set on this computer · Sound: Warm");
  });

  it("not connected is neutral, and never claims the headphones are off", () => {
    show(live({ linkConnected: false }));
    expect(t("home-eyebrow-label")).toBe("Not connected");
    expect(t("home-hero")).toBe("Headphones not connected");
    expect(t("home-hint")).toContain("Or pick a saved pair below.");
    expect(screen.getByTestId("home-hero-section").innerHTML).not.toMatch(/field-c-(warn|err|accent)/);
    expect(screen.getByTestId("home-hero-section").textContent).not.toMatch(/\boff\b/i);
  });

  it("nothing saved: Pair headphones", () => {
    show(live({ linkConnected: false }), { saved: 0 });
    expect(t("home-hero")).toBe("Pair headphones");
  });

  it("firmware this page cannot manage points at the board", () => {
    show(live({ linkConnected: false }), { canManage: false, saved: null });
    expect(t("home-hint")).toBe(NO_LINK_HINT);
  });

  it("muted: warn eyebrow, dimmed number, remedy, no qualifier", () => {
    show(live({ volumeMuted: true, volumeSource: "host" }));
    expect(t("home-eyebrow-label")).toBe("MUTED ON THE COMPUTER");
    expect(screen.getByTestId("home-eyebrow-label").className).toContain("field-c-warn");
    expect(screen.getByTestId("home-hero").className).toContain("field-c-ink4");
    expect(t("home-hint")).toBe("Unmute on the computer to hear audio.");
    expect(screen.queryByTestId("home-eyebrow-qualifier")).toBeNull();
  });

  it("volume at 0", () => {
    show(live({ volumeLevel: 0 }));
    expect(t("home-eyebrow-label")).toBe("VOLUME AT 0");
    expect(t("home-hint")).toBe("Turn up the headphones to hear audio.");
  });

  it("voice on: codec and Voice, the quality words, the mic mark", () => {
    show(live({ voice: { state: "on", codec: "CVSD" } }));
    expect(t("home-eyebrow-label")).toBe("CVSD");
    expect(t("home-eyebrow-qualifier")).toBe("· Voice");
    expect(t("home-hero")).toBe("Voice 8 kHz");
    expect(t("home-hint")).toBe(VOICE_HINT);
    expect(t("home-mic")).toBe("MIC");
  });

  it("marks the mic only while it could be listening", () => {
    show(live({ voice: { state: "stopping" } }));
    expect(screen.getByTestId("home-mic")).toBeTruthy();
  });

  it("connecting: the pair's name, the steps, Cancel", () => {
    const onCancel = vi.fn();
    show(live({ linkConnected: false }), { activity: attempt("connecting", "settingUpAudio"), onCancel });
    expect(t("home-hero")).toBe("Aster H9");
    expect(screen.getByRole("list", { name: "Connection steps" }).querySelector("[aria-current=step]")!.textContent).toBe("Audio");
    screen.getByRole("button", { name: "Cancel" }).click();
    expect(onCancel).toHaveBeenCalled();
  });

  it("a switch names the new pair while the old one is dropped", () => {
    show(live(), { activity: attempt("switching", "disconnecting") });
    expect(t("home-eyebrow-label")).toBe("Switching to");
    expect(t("home-hero")).toBe("Aster H9");
  });

  it("a new pair is being paired with, and says to leave it in pairing mode", () => {
    show(live({ linkConnected: false }), { activity: attempt("pairing", "pairing") });
    expect(t("home-eyebrow-label")).toBe("Pairing with");
    expect(t("home-hint")).toContain("pairing mode");
  });

  it("searching from the button: says so instead of 'Nothing playing', and that sound is paused", () => {
    show(live({ receivedMs: 90_000 }), { activity: { kind: "searching", by: "device" }, headless: true, searchPausesSound: true });
    expect(t("home-hero")).toBe("Searching for headphones");
    expect(t("home-hint")).toContain("Press the button to stop.");
    expect(t("home-hint")).toContain("Sound is paused while it searches, for up to 30 seconds.");
    expect(screen.getByTestId("home-hero-section").textContent).not.toContain("sound output");
  });

  it("searching with nothing connected, on a screen board: no pause to mention", () => {
    show(live({ linkConnected: false }), { activity: { kind: "searching", by: "device" }, searchPausesSound: true });
    expect(t("home-hint")).toBe("Put the new headphones in pairing mode, then pick them on the Pico Link's screen.");
  });

  it("chip down says so", () => {
    show(live(), { controllerDown: true });
    expect(t("home-eyebrow-label")).toBe("Bluetooth is off");
    expect(t("home-hero")).toBe("Chip not responding");
  });
});

describe("dev home knobs", () => {
  it("parse only known knobs and bend the snapshot", () => {
    expect(parseHomeKnobs("nolink,bogus,mute")).toEqual(["nolink", "mute"]);
    expect(applyHomeKnobs(live(), ["nolink"]).linkConnected).toBe(false);
    const m = applyHomeKnobs(live(), ["mutehp"]);
    expect([m.volumeMuted, m.volumeSource]).toEqual([true, "sink"]);
    expect(applyHomeKnobs(live(), ["vol0"]).volumeLevel).toBe(0);
    expect(applyHomeKnobs(live(), ["faults"]).faults.buf_starved?.count).toBe(3);
  });
});
