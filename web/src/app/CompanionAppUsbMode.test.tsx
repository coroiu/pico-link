import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { CompanionApp } from "./CompanionApp";
import { FakeTransport } from "../transport/fake";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

it("keeps the unplugged overlay off while the dongle restarts for a USB audio switch", async () => {
  window.history.replaceState(null, "", "/?fake=1&tab=dongle");
  vi.stubGlobal("navigator", { usb: { getDevices: async () => [] } });
  const open = vi.spyOn(FakeTransport.prototype, "open");
  render(<CompanionApp />);
  await screen.findByTestId("usb-card");
  const device = open.mock.contexts[0] as FakeTransport;
  fireEvent.click(await screen.findByRole("button", { name: /^Compatible/ }));
  fireEvent.click(screen.getByTestId("usb-go"));
  await screen.findByText("Restarting the dongle...");
  act(() => device.simulateDisconnect());
  await screen.findByText("Unplugged");
  expect(screen.queryByTestId("unplugged-overlay")).not.toBeInTheDocument();
  expect(screen.getByTestId("usb-status")).toHaveTextContent("Restarting the dongle...");
});
