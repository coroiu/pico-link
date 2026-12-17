import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Gate, bleIssueNote } from "./Gate";

afterEach(cleanup);

describe("Gate over Bluetooth", () => {
  it("a phone browser sees only the Bluetooth button, and the issue note", () => {
    const onBle = vi.fn();
    render(<Gate screen={{ kind: "connect", note: "" }} onConnect={() => {}} onInstall={() => {}} onConnectBle={onBle} usbSupported={false} bleIssue={{ kind: "needsAllow", reason: "cooldown" }} />);
    expect(screen.queryByTestId("connect-button")).toBeNull();
    expect(screen.getByTestId("ble-issue")).toHaveTextContent("The dongle isn't taking new phones right now. Wait a minute or more, then try again.");
    fireEvent.click(screen.getByTestId("connect-ble-button"));
    expect(onBle).toHaveBeenCalledOnce();
  });

  it("a desktop browser keeps USB first and offers Bluetooth beside it", () => {
    render(<Gate screen={{ kind: "connect", note: "" }} onConnect={() => {}} onInstall={() => {}} onConnectBle={() => {}} />);
    expect(screen.getByTestId("connect-button")).toBeInTheDocument();
    expect(screen.getByTestId("connect-ble-button")).toBeInTheDocument();
  });

  it("no Bluetooth button when the browser has no Web Bluetooth", () => {
    render(<Gate screen={{ kind: "connect", note: "" }} onConnect={() => {}} onInstall={() => {}} />);
    expect(screen.queryByTestId("connect-ble-button")).toBeNull();
  });
});

describe("bleIssueNote copy", () => {
  it("says what to do, without blame", () => {
    expect(bleIssueNote({ kind: "needsAllow", reason: "cooldown" })).toBe("The dongle isn't taking new phones right now. Wait a minute or more, then try again.");
    expect(bleIssueNote({ kind: "needsAllow", reason: "oldFirmware" })).toBe("This dongle's firmware is too old to pair from a phone. Update it over USB.");
    expect(bleIssueNote({ kind: "declined", headless: true })).toBe("The dongle didn't give this phone access. Try again, and press the dongle's button within 15 seconds.");
    expect(bleIssueNote({ kind: "declined", headless: false })).toBe("The dongle didn't give this phone access. Try again, and choose Allow within 15 seconds.");
    expect(bleIssueNote({ kind: "phoneControlOff", headless: true })).toBe("Phone control is off, so this phone disconnected. Turn it on from a computer over USB.");
    expect(bleIssueNote({ kind: "phoneControlOff", headless: false })).toBe("Phone control is off, so this phone disconnected. Turn it on in the dongle's Settings or from a computer over USB.");
    expect(bleIssueNote({ kind: "needsAllow", reason: "full" })).toBe("The dongle already has 4 phones paired. Forget one first.");
    expect(bleIssueNote({ kind: "security" })).toBe("Pairing with the dongle did not finish. Try again and accept the pairing request if one appears.");
    expect(bleIssueNote({ kind: "incompatible" })).toBe("This page and the dongle's Bluetooth control do not match. Update the dongle over USB.");
    expect(bleIssueNote({ kind: "failed" })).toBe("Could not reach the dongle over Bluetooth. Is it powered and in range?");
  });
});

describe("Gate lead on a phone", () => {
  it("names the real button label, the Pair-then-confirm steps and the not-in-the-list hint; no 'press twice' text", () => {
    render(<Gate screen={{ kind: "connect", note: "" }} onConnect={() => {}} onInstall={() => {}} onConnectBle={() => {}} usbSupported={false} />);
    const lead = screen.getByTestId("connect-ble-lead");
    expect(lead).toHaveTextContent("Tap Connect over Bluetooth and pick Pico Link in the list. The first time, your phone asks to pair. Tap Pair, then confirm on the dongle.");
    expect(screen.getByTestId("connect-ble-button")).toHaveTextContent("Connect over Bluetooth");
    expect(screen.getByTestId("connect-ble-not-in-list")).toHaveTextContent("Not in the list? Phone control may be off. Turn it on from a computer over USB, or in Settings if the dongle has a screen.");
    expect(document.body.textContent).not.toMatch(/twice/);
  });

  it("waiting for the dongle: the headless line and the screen line, both buttons disabled", () => {
    const base = { screen: { kind: "connect", note: "" } as const, onConnect: () => {}, onInstall: () => {}, onConnectBle: () => {}, usbSupported: false };
    const { rerender } = render(<Gate {...base} progress={{ via: "ble", step: "confirming", headless: true }} />);
    expect(screen.getByTestId("connect-progress")).toHaveTextContent("Tap Pair on your phone, then press the button on the dongle within 15 seconds.");
    expect(screen.getByTestId("connect-ble-button")).toBeDisabled();
    rerender(<Gate {...base} progress={{ via: "ble", step: "confirming", headless: false }} />);
    expect(screen.getByTestId("connect-progress")).toHaveTextContent("Tap Pair on your phone, then choose Allow on the dongle's screen within 15 seconds.");
  });
});

describe("Gate while connecting", () => {
  const base = { screen: { kind: "connect", note: "" } as const, onConnect: () => {}, onInstall: () => {}, onConnectBle: () => {} };

  it("choosing: a status line, both buttons disabled, spinner on the pressed one", () => {
    render(<Gate {...base} progress={{ via: "ble", step: "choosing" }} />);
    expect(screen.getByRole("status")).toHaveTextContent("Pick Pico Link in your browser's list.");
    expect(screen.getByTestId("connect-button")).toBeDisabled();
    const ble = screen.getByTestId("connect-ble-button");
    expect(ble).toBeDisabled();
    expect(ble).toHaveAttribute("aria-busy", "true");
    expect(ble.querySelector(".pl-spinner")).not.toBeNull();
    expect(screen.getByTestId("connect-button")).toHaveAttribute("aria-busy", "false");
  });

  it.each([
    [{ via: "ble", step: "connecting" }, "Connecting. Accept the pairing request if one appears. This is slower while music plays."],
    [{ via: "ble", step: "reconnecting" }, "Reconnecting to the dongle."],
    [{ via: "usb", step: "connecting" }, "Connecting to the dongle."],
  ] as const)("%j says one line", (progress, line) => {
    render(<Gate {...base} progress={progress} />);
    expect(screen.getByTestId("connect-progress")).toHaveTextContent(line);
  });

  it("reconnecting disables only the Bluetooth button", () => {
    render(<Gate {...base} progress={{ via: "ble", step: "reconnecting" }} />);
    expect(screen.getByTestId("connect-button")).toBeEnabled();
    expect(screen.getByTestId("connect-ble-button")).toBeDisabled();
  });

  it("USB press spins the USB button only", () => {
    render(<Gate {...base} progress={{ via: "usb", step: "connecting" }} />);
    expect(screen.getByTestId("connect-button").querySelector(".pl-spinner")).not.toBeNull();
    expect(screen.getByTestId("connect-ble-button").querySelector(".pl-spinner")).toBeNull();
  });

  it("idle: buttons enabled, no status, issue note still shows", () => {
    render(<Gate {...base} bleIssue={{ kind: "failed" }} />);
    expect(screen.getByTestId("connect-button")).toBeEnabled();
    expect(screen.queryByTestId("connect-progress")).toBeNull();
    expect(screen.getByTestId("ble-issue")).toBeInTheDocument();
  });
});
