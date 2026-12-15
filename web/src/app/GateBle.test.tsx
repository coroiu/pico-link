import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Gate } from "./Gate";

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
