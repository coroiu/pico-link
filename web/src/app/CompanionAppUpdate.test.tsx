import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { CompanionApp } from "./CompanionApp";
import { FakeTransport } from "../transport/fake";
import { fakeRelease } from "../update/testRelease";
import { patternUf2 } from "../update/testUf2";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

async function onSettings(): Promise<FakeTransport> {
  window.history.replaceState(null, "", "/?fake=1&tab=dongle");
  vi.stubGlobal("navigator", { usb: { getDevices: async () => [] } });
  vi.stubGlobal("fetch", await fakeRelease({ pico_link_hw: patternUf2(4096, false, "pico_link_hw") }));
  const open = vi.spyOn(FakeTransport.prototype, "open");
  render(<CompanionApp />);
  await screen.findByTestId("software-card");
  return open.mock.contexts[0] as FakeTransport;
}

it("shows the unplugged overlay for a real unplug", async () => {
  const device = await onSettings();
  act(() => device.simulateDisconnect());
  expect(await screen.findByTestId("unplugged-overlay")).toBeInTheDocument();
});

it("keeps the overlay off the updater's next step while it waits for a click", async () => {
  const device = await onSettings();
  // The fake transport is not a WebUSB device, so the flow goes straight to "Continue".
  fireEvent.click(await screen.findByTestId("open-wizard"));
  fireEvent.click(await screen.findByTestId("wizard-action-start"));
  await screen.findByTestId("wizard-action-allowBootrom");
  act(() => device.simulateDisconnect());
  await screen.findByText("Unplugged");
  expect(screen.queryByTestId("unplugged-overlay")).not.toBeInTheDocument();
  expect(screen.getByTestId("wizard-action-allowBootrom")).toBeEnabled();
});
