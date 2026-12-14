// Home hierarchy and state vocabulary against the device (`core/src/render/hero.rs`), bead pico-link-d5fv.
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ClockOffsetEstimator } from "../../session/clock";
import { OutLevelBallistics } from "../../meter/ballistics";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import type { HomeSnapshot } from "../../proto/telemetry";
import { applyHomeKnobs, parseHomeKnobs } from "../../dev/homeKnobs";
import { HomeStack, NO_LINK_HINT } from "./HomeStack";
import { ControllerDownBanner } from "../../app/ControllerDownBanner";

function live(over: Partial<HomeSnapshot> = {}): HomeSnapshot {
  return { ...emptyHomeSnapshot(), uptimeMs: 100_000, linkConnected: true, codecWord: "LDAC", kbps: 990, kbpsIsLive: true, kbpsAdaptive: true, deviceName: "Sony WH-1000XM5", volumePresent: true, volumeLevel: 100, ...over };
}

function show(text: HomeSnapshot) {
  return render(<HomeStack snapshotRef={{ current: text }} ballistics={new OutLevelBallistics()} clock={new ClockOffsetEstimator()} text={text} onEditFx={() => {}} />);
}

const t = (id: string) => screen.getByTestId(id).textContent;

describe("Home hero", () => {
  it("streaming: the bitrate number is the hero, the codec is the accent eyebrow with ADAPTIVE beside it", () => {
    show(live());
    expect(t("home-hero")).toBe("990");
    expect(t("home-unit")).toBe("kbps");
    expect(t("home-eyebrow-label")).toBe("LDAC");
    expect(screen.getByTestId("home-eyebrow-label").className).toContain("field-c-accent");
    expect(t("home-eyebrow-qualifier")).toBe("ADAPTIVE");
    expect(screen.getByTestId("home-hero").className).not.toContain("field-c-ink4");
  });

  it("hero order in the DOM: device name, eyebrow, hero, hint, FX", () => {
    show(live({ fxPresetName: "Warm" }));
    const order = ["home-device-name", "home-eyebrow", "home-hero", "home-hint", "home-fx"].map((id) => screen.getByTestId(id));
    for (let i = 1; i < order.length; i++) {
      expect(order[i - 1].compareDocumentPosition(order[i]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
  });

  it("idle: a dimmed dash with the word idle, codec eyebrow stays", () => {
    show(live({ kbpsIsLive: false }));
    expect(t("home-hero")).toBe("–");
    expect(t("home-unit")).toBe("idle");
    expect(screen.getByTestId("home-hero").className).toContain("field-c-ink4");
    expect(t("home-eyebrow-label")).toBe("LDAC");
  });

  it("no link is neutral: NOT CONNECTED, Pair headphones, a hint, nothing red or amber", () => {
    show(live({ linkConnected: false, kbpsIsLive: false, deviceName: "" }));
    expect(t("home-eyebrow-label")).toBe("NOT CONNECTED");
    expect(t("home-hero")).toBe("Pair headphones");
    expect(t("home-hint")).toBe(NO_LINK_HINT);
    const cls = screen.getByTestId("home-stack").innerHTML;
    expect(cls).not.toContain("field-c-err");
    expect(cls).not.toContain("field-home-nolink");
    expect(screen.getByTestId("home-eyebrow-label").className).not.toMatch(/field-c-(warn|err|accent)/);
    expect(screen.queryByText("NO LINK")).toBeNull();
  });

  it("muted on the computer: warn eyebrow, dimmed number, remedy hint, no qualifier", () => {
    show(live({ volumeMuted: true, volumeSource: "host" }));
    expect(t("home-eyebrow-label")).toBe("MUTED ON THE COMPUTER");
    expect(screen.getByTestId("home-eyebrow-label").className).toContain("field-c-warn");
    expect(screen.getByTestId("home-hero").className).toContain("field-c-ink4");
    expect(t("home-hero")).toBe("990");
    expect(t("home-hint")).toBe("Unmute on the computer to hear audio.");
    expect(t("home-eyebrow-qualifier")).toBe("");
  });

  it("muted on the headphones", () => {
    show(live({ volumeMuted: true, volumeSource: "sink" }));
    expect(t("home-eyebrow-label")).toBe("MUTED ON THE HEADPHONES");
    expect(t("home-hint")).toBe("Unmute on the headphones to hear audio.");
  });

  it("volume at 0: label, dimmed number, remedy", () => {
    show(live({ volumeLevel: 0 }));
    expect(t("home-eyebrow-label")).toBe("VOLUME AT 0");
    expect(screen.getByTestId("home-hero").className).toContain("field-c-ink4");
    expect(t("home-hint")).toBe("Turn up the headphones to hear audio.");
  });

  it("voice on: codec eyebrow with VOICE, quality words as the hero", () => {
    show(live({ voice: { state: "on", codec: "mSBC" } }));
    expect(t("home-eyebrow-label")).toBe("mSBC");
    expect(t("home-eyebrow-qualifier")).toBe("VOICE");
    expect(t("home-hero")).toBe("Voice 16 kHz");
  });
});

describe("fault count", () => {
  it("uses the multiplication sign (hero.rs:931-932), capped 99+", () => {
    const base = live();
    const f = (count: number) => ({ count, firstSeenMs: 90_000, lastSeenMs: 95_000, value: { kind: "none" as const } });
    show({ ...base, faults: { ...base.faults, buf_starved: f(3), buf_overflow: f(150) } });
    expect(screen.getByTestId("fault-row-buf_starved").textContent).toContain("×3");
    expect(screen.getByTestId("fault-row-buf_overflow").textContent).toContain("×99+");
    expect(screen.getByTestId("fault-strip").textContent).not.toMatch(/x\d/);
  });
});

describe("chip-down alert", () => {
  it("shares the stack's 920 px column", () => {
    render(<ControllerDownBanner onRepair={() => {}} />);
    expect(screen.getByTestId("controller-down-banner").className).toContain("max-w-[920px]");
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
