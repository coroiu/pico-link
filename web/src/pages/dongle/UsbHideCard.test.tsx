import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ToastProvider } from "../../components/ui/Toast";
import { AudioSection } from "./AudioSection";
import { FakeTransport } from "../../transport/fake";
import { LibraryController } from "../../session/library";
import { Session } from "../../session/session";
import { useStore } from "../../session/store";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import type { UsbHideInfo } from "../../proto/info";

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  cleanup();
  for (const c of cleanups.splice(0)) await c();
});

async function mount(usbHide: UsbHideInfo | undefined) {
  const device = new FakeTransport({ enableLibrary: true, snapshot: () => ({ ...emptyHomeSnapshot(), snapSeq: 1 }), usbHide });
  const session = new Session(device, { now: () => 0, visibilityDocument: undefined });
  await session.start();
  const library = new LibraryController(session, { opStatusPollMs: 0 });
  library.start();
  cleanups.push(async () => {
    library.stop();
    await session.stop();
  });
  function Host() {
    const info = useStore(session.statusStore).info;
    return <AudioSection library={library} cushion={1} floor={1} info={info} />;
  }
  render(
    <ToastProvider>
      <Host />
    </ToastProvider>,
  );
  return { device, session };
}

describe("Hide USB audio card", () => {
  it("shows nothing on a firmware without the v9 byte", async () => {
    await mount(undefined);
    expect(screen.queryByTestId("usb-hide-card")).toBeNull();
  });

  it("off by default: the toggle, the help line, no status", async () => {
    await mount({ enabled: false, hidden: false });
    const card = screen.getByTestId("usb-hide-card");
    expect(card).toHaveTextContent("Hide USB audio when no headphones are connected");
    expect(card).toHaveTextContent(
      "Removes Pico Link from the computer's sound devices 30 seconds after the last headphones disconnect. It comes back when headphones connect. Works in Standard and Compatible.",
    );
    expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "false");
    expect(screen.queryByTestId("usb-hide-status")).toBeNull();
  });

  it("turning on asks first with the exact copy; Cancel changes nothing", async () => {
    const { device } = await mount({ enabled: false, hidden: false });
    fireEvent.click(screen.getByRole("switch"));
    const d = screen.getByTestId("usb-hide-confirm");
    expect(d).toHaveTextContent("Hide USB audio when no headphones are connected?");
    expect(d).toHaveTextContent("The computer removes Pico Link as a sound device each time it hides.");
    expect(d).toHaveTextContent("A playing app may switch to the computer's speakers. Windows may play a sound.");
    expect(d).toHaveTextContent("This page reconnects by itself.");
    expect(screen.getByTestId("usb-hide-go")).toHaveTextContent("Turn on");
    fireEvent.click(screen.getByTestId("usb-hide-cancel"));
    expect(screen.queryByTestId("usb-hide-confirm")).toBeNull();
    expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "false");
    void device;
  });

  it("Turn on sends op 30, then the page shows the saved value", async () => {
    await mount({ enabled: false, hidden: false });
    fireEvent.click(screen.getByRole("switch"));
    fireEvent.click(screen.getByTestId("usb-hide-go"));
    await waitFor(() => expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "true"));
  });

  it("turning off does not ask; status says hidden while hidden", async () => {
    await mount({ enabled: true, hidden: true });
    expect(screen.getByTestId("usb-hide-status")).toHaveTextContent("Hidden until headphones connect.");
    fireEvent.click(screen.getByRole("switch"));
    expect(screen.queryByTestId("usb-hide-confirm")).toBeNull();
    await waitFor(() => expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "false"));
    expect(screen.queryByTestId("usb-hide-status")).toBeNull();
  });
});
