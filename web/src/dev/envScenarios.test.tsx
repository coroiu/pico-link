import "@testing-library/jest-dom/vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CompanionApp } from "../app/CompanionApp";
import { parseEnvScenario, UNPLUG_AFTER_MS } from "./envScenarios";
import { parseScenario } from "./backupScenarios";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

function open(query: string) {
  window.history.replaceState(null, "", `/?${query}`);
  vi.stubGlobal("navigator", { usb: { getDevices: async () => [] } });
  render(<CompanionApp />);
}

describe("dev env knobs (pico-link-e5td.3)", () => {
  it("parses only known scenarios", () => {
    expect(parseEnvScenario("busy")).toBe("busy");
    expect(parseEnvScenario("nope")).toBeNull();
    expect(parseEnvScenario(null)).toBeNull();
    expect(parseScenario("cards")).toBe("cards");
  });

  it("fakeEnv=busy shows the busy Connect screen", async () => {
    open("fake=1&fakeEnv=busy");
    expect(await screen.findByTestId("state-busy")).toBeInTheDocument();
  });

  it("fakeEnv=oldfw shows the firmware-too-old screen", async () => {
    open("fake=1&fakeEnv=oldfw");
    expect(await screen.findByTestId("state-oldfw")).toBeInTheDocument();
  });

  it("fakeEnv=unplugged shows Home, then the unplugged overlay", async () => {
    open("fake=1&fakeEnv=unplugged");
    expect(await screen.findByTestId("dongle-card")).toHaveTextContent("USB");
    expect(screen.queryByTestId("unplugged-overlay")).not.toBeInTheDocument();
    expect(await screen.findByTestId("unplugged-overlay", {}, { timeout: UNPLUG_AFTER_MS + 3000 })).toBeInTheDocument();
  }, 10000);

  it("fakeBackup=cards: the Dongle page has no codec or screen settings", async () => {
    open("fakeBackup=cards");
    expect(await screen.findByTestId("backup-board-line", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.queryByTestId("codec-card")).toBeNull();
    expect(screen.queryByTestId("screen-card")).toBeNull();
    expect(screen.queryByText(/brightness|screensaver/i)).toBeNull();
  });
});
