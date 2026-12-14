import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { emptyHomeSnapshot } from "../proto/telemetry";
import type { HomeSnapshot } from "../proto/telemetry";
import { batteryFillWidth, batteryLabel, batteryTier } from "./BatteryGlyph";
import { TopBar } from "./TopBar";

function snap(batteryPercent: number | null): HomeSnapshot {
  const base = emptyHomeSnapshot();
  return { ...base, linkConnected: true, extras: { ...base.extras!, batteryPercent } };
}

function bar(s: HomeSnapshot | null) {
  return render(<TopBar connected usbLabel="USB" tab="home" onTabChange={() => {}} snapshot={s} />);
}

describe("battery helpers", () => {
  it("tiers: amber <=20, red <=10", () => {
    expect(batteryTier(80)).toBe("normal");
    expect(batteryTier(21)).toBe("normal");
    expect(batteryTier(20)).toBe("low");
    expect(batteryTier(11)).toBe("low");
    expect(batteryTier(10)).toBe("critical");
    expect(batteryTier(0)).toBe("critical");
  });
  it("fill width rounds, min 2 when >0", () => {
    expect(batteryFillWidth(0)).toBe(0);
    expect(batteryFillWidth(1)).toBe(2);
    expect(batteryFillWidth(50)).toBe(8);
    expect(batteryFillWidth(100)).toBe(15);
  });
  it("label carries the exact number", () => {
    expect(batteryLabel(83)).toBe("Headphones battery 83%");
  });
});

describe("TopBar battery", () => {
  it("renders nothing when null or no snapshot", () => {
    bar(snap(null));
    expect(screen.queryByTestId("chrome-battery")).toBeNull();
  });
  it("renders nothing without a snapshot", () => {
    bar(null);
    expect(screen.queryByTestId("chrome-battery")).toBeNull();
  });
  it("normal: muted, labelled, leftmost in the volume cluster", () => {
    bar(snap(80));
    const b = screen.getByTestId("chrome-battery");
    expect(b).toHaveAttribute("aria-label", "Headphones battery 80%");
    expect(b.querySelector("title")?.textContent).toBe("Headphones battery 80%");
    expect(b.getAttribute("class")).toContain("field-c-ink2");
    expect(b.nextElementSibling).toBe(screen.getByTestId("chrome-volume"));
    expect(b.parentElement?.firstElementChild).toBe(b);
  });
  it("low is amber, critical is red", () => {
    const { unmount } = bar(snap(15));
    expect(screen.getByTestId("chrome-battery").getAttribute("class")).toContain("field-c-warn");
    unmount();
    bar(snap(5));
    expect(screen.getByTestId("chrome-battery").getAttribute("class")).toContain("field-c-err");
  });
  it("0% draws an outline with no fill", () => {
    bar(snap(0));
    expect(screen.getByTestId("chrome-battery")).toHaveAttribute("aria-label", "Headphones battery 0%");
    expect(screen.queryByTestId("chrome-battery-fill")).toBeNull();
  });
});

describe("TopBar VOL label (device status_bar.rs:126, not when muted)", () => {
  const withVolume = (over: Partial<HomeSnapshot>): HomeSnapshot => ({ ...snap(null), volumePresent: true, volumeLevel: 127, ...over });
  it("labels the percent so it is not read as battery", () => {
    bar(withVolume({}));
    expect(screen.getByTestId("chrome-volume-label").textContent).toBe("VOL");
    expect(screen.getByTestId("chrome-volume-label").nextElementSibling).toBe(screen.getByTestId("chrome-volume"));
    expect(screen.getByTestId("chrome-volume").textContent).toBe("100%");
  });
  it("no label when muted (reads MUTE) or when there is no volume reading", () => {
    const { unmount } = bar(withVolume({ volumeMuted: true, volumeSource: "host" }));
    expect(screen.queryByTestId("chrome-volume-label")).toBeNull();
    expect(screen.getByTestId("chrome-volume").textContent).toBe("MUTE");
    unmount();
    bar(snap(null));
    expect(screen.queryByTestId("chrome-volume-label")).toBeNull();
  });
});
