import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { CompanionApp } from "./CompanionApp";

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
});
const at = (qs: string) => window.history.replaceState(null, "", `/?fake=1&${qs}`);

describe("the Bluetooth connect screen for phone-initiated pairing (?bleGate= dev states)", () => {
  it.each([
    ["confirm", "Tap Pair on your phone, then press the button on the dongle within 15 seconds."],
    ["confirmScreen", "Tap Pair on your phone, then choose Allow on the dongle's screen within 15 seconds."],
  ])("waiting (%s)", async (gate, line) => {
    at(`nosession=1&nousb=1&bleGate=${gate}`);
    render(<CompanionApp />);
    expect(await screen.findByTestId("connect-progress")).toHaveTextContent(line);
    expect(screen.getByTestId("connect-ble-button")).toBeDisabled();
  });

  it.each([
    ["declined", "The dongle didn't give this phone access. Try again, and press the dongle's button within 15 seconds."],
    ["declinedScreen", "The dongle didn't give this phone access. Try again, and choose Allow within 15 seconds."],
    ["closed", "The dongle isn't taking new phones right now. Wait a minute or more, then try again."],
    ["oldfw", "This dongle's firmware is too old to pair from a phone. Update it over USB."],
    ["full", "The dongle already has 4 phones paired. Forget one first."],
    ["off", "Phone control is off, so this phone disconnected. Turn it on from a computer over USB."],
    ["offScreen", "Phone control is off, so this phone disconnected. Turn it on in the dongle's Settings or from a computer over USB."],
  ])("outcome note (%s)", async (gate, text) => {
    at(`nosession=1&nousb=1&bleGate=${gate}`);
    render(<CompanionApp />);
    expect(await screen.findByTestId("ble-issue")).toHaveTextContent(text);
    expect(screen.getByTestId("connect-ble-lead")).toHaveTextContent("Tap Connect over Bluetooth");
  });
});

describe("the Phones card in the app over a fake Bluetooth link", () => {
  it("shows on the Dongle tab with the phone list", async () => {
    at("ble=1&tab=dongle&phones=2");
    render(<CompanionApp />);
    expect(await screen.findByTestId("phones-card")).toBeInTheDocument();
    await waitFor(() => expect(screen.getAllByTestId(/^phone-row-/)).toHaveLength(2));
    fireEvent.click(screen.getByRole("switch", { name: "Phone control" }));
    expect(screen.getByTestId("phone-off-confirm")).toBeInTheDocument();
  });
});
