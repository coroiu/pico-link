import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Gate, bleIssueNote } from "./Gate";

afterEach(cleanup);

describe("Gate over Bluetooth", () => {
  it("a phone browser sees only the Bluetooth button, and the issue note", () => {
    const onBle = vi.fn();
    render(<Gate screen={{ kind: "connect", note: "" }} onConnect={() => {}} onInstall={() => {}} onConnectBle={onBle} usbSupported={false} bleIssue={{ kind: "needsAllow", reason: "closed" }} />);
    expect(screen.queryByTestId("connect-button")).toBeNull();
    expect(screen.getByTestId("ble-issue")).toHaveTextContent("Press the button twice");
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
    expect(bleIssueNote({ kind: "needsAllow", reason: "closed" })).toBe("This dongle is not letting new phones in. Press the button twice on the dongle, then try again.");
    expect(bleIssueNote({ kind: "needsAllow", reason: "full" })).toBe("This dongle already has all its phone places in use. Remove a phone over USB or from a phone that is already paired.");
    expect(bleIssueNote({ kind: "security" })).toBe("Pairing with the dongle did not finish. Try again and accept the pairing request on your phone.");
    expect(bleIssueNote({ kind: "incompatible" })).toBe("This page and the dongle's Bluetooth control do not match. Update the dongle over USB.");
    expect(bleIssueNote({ kind: "failed" })).toBe("Could not reach the dongle over Bluetooth. Is it powered and in range?");
  });
});
