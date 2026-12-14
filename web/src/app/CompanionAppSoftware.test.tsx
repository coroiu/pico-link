// Integration (bead pico-link-hzhp.6, W5): the Settings Software card, the Advanced disclosure and the connect-screen retarget in HomeApp.
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CompanionApp } from "./CompanionApp";
import { patternUf2 } from "../update/testUf2";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});
const at = (qs: string) => window.history.replaceState(null, "", `/?fake=1&${qs}`);
/** The fake board's context arrives a tick after the card first renders. */
const settled = async () => {
  await screen.findByTestId("software-card");
  await waitFor(() => expect(screen.getByTestId("software-version")).toHaveTextContent(/v0\./));
};
const screenKind = () => screen.getByTestId("update-wizard").getAttribute("data-screen");

describe("Settings Software card", () => {
  it("update available: one card, one primary button that opens the update plan; the old cards are gone", async () => {
    at("pkg=idle&tab=dongle");
    render(<CompanionApp />);
    await settled();
    expect(screen.getByTestId("software-card")).toHaveTextContent("v0.2.0 available");
    expect(screen.queryByTestId("update-card")).toBeNull();
    expect(screen.queryByTestId("update-entry")).toBeNull();
    fireEvent.click(screen.getByTestId("open-wizard"));
    await waitFor(() => expect(screenKind()).toBe("plan"));
  });

  it("current: offers the chip check", async () => {
    at("pkg=current&tab=dongle");
    render(<CompanionApp />);
    await settled();
    expect(screen.getByTestId("open-wizard")).toHaveTextContent("Check Bluetooth chip");
    expect(screen.getByTestId("software-chip")).not.toHaveTextContent(/up to date/i);
  });

  it("controller down: Repair Bluetooth opens the repair plan", async () => {
    at("pkg=repair&tab=dongle");
    render(<CompanionApp />);
    await settled();
    fireEvent.click(screen.getByTestId("open-wizard"));
    await waitFor(() => expect(screenKind()).toBe("plan"));
    expect(screen.getByTestId("wizard-action-start")).toHaveTextContent("Repair Bluetooth");
  });

  it("Advanced is closed, holds the file install and the chip card, and a chosen file opens the wizard on it", async () => {
    at("pkg=current&tab=dongle");
    render(<CompanionApp />);
    await settled();
    const adv = screen.getByTestId("settings-advanced") as HTMLDetailsElement;
    expect(adv.open).toBe(false);
    expect(adv).toContainElement(screen.getByTestId("advanced-file"));
    expect(adv).toContainElement(screen.getByTestId("controller-card"));
    expect(screen.getByTestId("controller-card")).toHaveTextContent("Bluetooth chip");
    const f = new File([new Uint8Array(patternUf2(4096, false, "pico_link_hw"))], "mine.uf2");
    fireEvent.change(screen.getByTestId("advanced-file-input"), { target: { files: [f] } });
    await waitFor(() => expect(screenKind()).toBe("fileReady"));
    expect(screen.getByTestId("wizard-file-line")).toHaveTextContent("mine.uf2");
  });
});

describe("connect screens point at the wizard", () => {
  it.each([["nosession=1"], ["nousb=1"]])("%s: the link reads 'Install or update firmware' and opens the wizard", async (qs) => {
    at(qs);
    render(<CompanionApp />);
    const link = await screen.findByTestId("install-firmware");
    expect(link).toHaveTextContent("Install or update firmware");
    fireEvent.click(link);
    await waitFor(() => expect(screen.getByTestId("update-wizard")).toBeInTheDocument());
  });

  it("no copy on the page still sends people to removed cards", async () => {
    at("nosession=1");
    render(<CompanionApp />);
    await screen.findByTestId("install-firmware");
    expect(document.body.textContent).not.toMatch(/Update everything|Settings > Bluetooth controller/);
  });
});
