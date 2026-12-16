import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToastProvider } from "../../components/ui/Toast";
import { UsbModeCard, UsbModeToaster } from "./UsbModeCard";
import { COMMITTED_FULL, manualController, rig, stopRig } from "../../test/usbHarness";
import type { Rig } from "../../test/usbHarness";
import type { UsbClassInfo } from "../../proto/info";

const rigs: Rig[] = [];
afterEach(async () => {
  cleanup();
  for (const r of rigs.splice(0)) await stopRig(r);
});

async function mount(usb: UsbClassInfo | undefined, opts: { usbModesSupported?: number } = {}) {
  const m = manualController();
  const r = await rig(m.controller, usb, opts);
  rigs.push(r);
  render(
    <ToastProvider>
      <UsbModeToaster controller={m.controller} />
      <UsbModeCard controller={m.controller} />
    </ToastProvider>,
  );
  return { m, r };
}
const seg = (name: string) => screen.getByRole("button", { name: new RegExp(`^${name}`) });

describe("USB audio card", () => {
  it("shows nothing without the v6 fields", async () => {
    await mount(undefined);
    expect(screen.queryByTestId("usb-card")).toBeNull();
  });

  it("rest: Standard selected, technical names, help for the active mode", async () => {
    await mount(COMMITTED_FULL);
    const card = screen.getByTestId("usb-card");
    expect(within(card).getByRole("heading")).toHaveTextContent("USB audio");
    expect(seg("Standard")).toHaveAttribute("aria-pressed", "true");
    expect(seg("Compatible")).toHaveAttribute("aria-pressed", "false");
    expect(seg("Standard")).toHaveTextContent("For computers");
    expect(seg("Compatible")).toHaveTextContent("For game consoles and older devices");
    expect(card).toHaveTextContent("On a Mac, the volume slider follows volume changes made on the headphones. Sound quality is the same in both modes. Standard is also called UAC2, and Compatible is also called UAC1.");
    expect(screen.queryByTestId("usb-status")).toBeNull();
  });

  it("Compatible active: its own help", async () => {
    await mount({ active: 1, committed: 1, trial: 0, lastResult: 0 });
    expect(screen.getByTestId("usb-card")).toHaveTextContent(
      "Try this if a game console or older device doesn't play through the dongle. Sound quality is the same in both modes. Your computer's volume slider doesn't follow the headphones. Standard is also called UAC2, and Compatible is also called UAC1.",
    );
  });

  it("picking the active mode does nothing", async () => {
    const { r } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Standard"));
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    expect(r.asked).toEqual([]);
  });

  it("confirm dialog: exact copy for a switch to Compatible", async () => {
    await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    const d = screen.getByTestId("usb-confirm");
    expect(d).toHaveTextContent("Switch USB audio to Compatible?");
    expect(d).toHaveTextContent("Compatible: For game consoles and older devices.");
    expect(d).toHaveTextContent("The dongle restarts. Audio stops for a few seconds.");
    expect(d).toHaveTextContent("A connected computer may show the dongle as a new sound device. Afterwards, check its sound output and volume.");
    expect(d).toHaveTextContent("The dongle keeps Compatible once this computer starts using it. After two failed tries, it goes back to Standard.");
    expect(screen.getByTestId("usb-go")).toHaveTextContent("Switch and restart");
    expect(screen.getByTestId("usb-cancel")).toHaveTextContent("Cancel");
  });

  it("confirm dialog: names swap for a switch to Standard", async () => {
    await mount({ active: 1, committed: 1, trial: 0, lastResult: 0 });
    fireEvent.click(seg("Standard"));
    const d = screen.getByTestId("usb-confirm");
    expect(d).toHaveTextContent("Switch USB audio to Standard?");
    expect(d).toHaveTextContent("The dongle keeps Standard once this computer starts using it. After two failed tries, it goes back to Compatible.");
  });

  it("Cancel and Esc leave everything untouched", async () => {
    const { r, m } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-cancel"));
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    fireEvent.click(seg("Compatible"));
    fireEvent(screen.getByTestId("usb-confirm"), new Event("cancel", { cancelable: true }));
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    expect(r.asked).toEqual([]);
    expect(m.controller.store.getSnapshot().phase).toBe("rest");
    expect(seg("Standard")).toHaveAttribute("aria-pressed", "true");
  });

  it("Switch and restart sends the op and shows Restarting with the segments disabled", async () => {
    const { r } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await waitFor(() => expect(screen.getByTestId("usb-status")).toHaveTextContent("Restarting the dongle..."));
    expect(r.asked).toEqual([1]);
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    expect(seg("Standard")).toBeDisabled();
    expect(seg("Compatible")).toBeDisabled();
  });

  it("Checking, then Still waiting after the window", async () => {
    const { m } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await screen.findByText("Restarting the dongle...");
    const next = await rig(m.controller, {
      active: 1,
      committed: 2,
      trial: 1,
      lastResult: 0,
    });
    rigs.push(next);
    await waitFor(() => expect(screen.getByTestId("usb-status")).toHaveTextContent("Waiting for this computer to start using Compatible."));
    act(() => m.expireWindow());
    expect(screen.getByTestId("usb-status")).toHaveTextContent(
      "Still waiting for the dongle. If Chrome doesn't reconnect by itself, press Connect and pick Pico Link.",
    );
  });

  it("done: the card returns to rest and a toast says so", async () => {
    const { m } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await screen.findByText("Restarting the dongle...");
    rigs.push(
      await rig(m.controller, {
        active: 1,
        committed: 1,
        trial: 0,
        lastResult: 1,
      }),
    );
    await waitFor(() => expect(screen.getByTestId("toast")).toHaveTextContent("USB audio is now Compatible."));
    expect(screen.queryByTestId("usb-status")).toBeNull();
    expect(seg("Compatible")).toHaveAttribute("aria-pressed", "true");
    expect(seg("Compatible")).toBeEnabled();
  });

  it("reverted: a warning alert with OK, names as the design says", async () => {
    const { m } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await screen.findByText("Restarting the dongle...");
    rigs.push(
      await rig(m.controller, {
        active: 2,
        committed: 2,
        trial: 0,
        lastResult: 2,
      }),
    );
    const box = await screen.findByTestId("usb-reverted");
    const alert = within(box).getByRole("alert");
    expect(alert).toHaveTextContent("Compatible didn't work after two tries. The dongle is on Standard again (for computers).");
    expect(screen.queryByTestId("toast")).toBeNull();
    fireEvent.click(screen.getByTestId("usb-reverted-ok"));
    expect(screen.queryByTestId("usb-reverted")).toBeNull();
  });

  it("reverted from a switch this page did not start still shows on connect", async () => {
    await mount({ active: 1, committed: 1, trial: 0, lastResult: 2 });
    expect(screen.getByTestId("usb-reverted")).toHaveTextContent("Standard didn't work after two tries. The dongle is on Compatible again (for game consoles and older devices).");
  });

  it("a refused op shows the existing failure copy", async () => {
    const { m } = await mount(COMMITTED_FULL);
    await act(() => m.controller.switchTo(3));
    expect(screen.getByTestId("usb-failed")).toHaveTextContent("The dongle did not accept the change. Try again.");
    expect(screen.getByTestId("usb-failed")).toHaveAttribute("role", "alert");
  });

  it("a refusal for now over Bluetooth (just started) says try later, not did-not-accept", async () => {
    const { m, r } = await mount(COMMITTED_FULL);
    vi.spyOn(r.library, "setUsbClass").mockResolvedValue({ kind: "tryLater" });
    await act(() => m.controller.switchTo(1));
    expect(screen.getByTestId("usb-failed")).toHaveTextContent("The dongle can't do that right now. Try again later.");
  });

  it("a trial pending on connect: Checking line, segments stay enabled, committed mode cancels it", async () => {
    const { r } = await mount({
      active: 1,
      committed: 2,
      trial: 1,
      lastResult: 0,
    });
    expect(screen.getByTestId("usb-status")).toHaveTextContent("Waiting for this computer to start using Compatible.");
    expect(seg("Standard")).toBeEnabled();
    expect(seg("Compatible")).toBeEnabled();
    fireEvent.click(seg("Compatible"));
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    fireEvent.click(seg("Standard"));
    expect(screen.getByTestId("usb-confirm")).toHaveTextContent("Switch USB audio to Standard?");
    fireEvent.click(screen.getByTestId("usb-go"));
    await waitFor(() => expect(r.asked).toEqual([2]));
  });
});

describe("USB audio card: offered modes and late", () => {
  it("hidden when the firmware lists only one mode", async () => {
    await mount(COMMITTED_FULL, { usbModesSupported: 1 << 2 });
    expect(screen.queryByTestId("usb-card")).toBeNull();
  });

  it("an active class outside the offered set is named, with no control and no help", async () => {
    await mount({ active: 3, committed: 3, trial: 0, lastResult: 0 }, { usbModesSupported: (1 << 1) | (1 << 2) | (1 << 3) });
    const card = screen.getByTestId("usb-card");
    expect(screen.getByTestId("usb-active-only")).toHaveTextContent("Mode 3");
    expect(within(card).queryAllByRole("button")).toHaveLength(0);
    expect(card).not.toHaveTextContent("Sound quality");
  });

  it("help sits below the control", async () => {
    await mount(COMMITTED_FULL);
    const group = screen.getByRole("group", { name: "USB audio" });
    const help = screen.getByText(/On a Mac, the volume slider/);
    expect(group.compareDocumentPosition(help) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("late: segments are live for a retry, the waiting line stays", async () => {
    const { m, r } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await screen.findByText("Restarting the dongle...");
    act(() => m.expireWindow());
    expect(screen.getByTestId("usb-status")).toHaveTextContent("Still waiting for the dongle.");
    expect(seg("Compatible")).toBeEnabled();
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await waitFor(() => expect(screen.getByTestId("usb-status")).toHaveTextContent("Restarting the dongle..."));
    expect(r.asked).toEqual([1, 1]);
  });

  it("late: after the give-up the card is at rest with the plain failure line", async () => {
    const { m } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await screen.findByText("Restarting the dongle...");
    act(() => m.expireWindow());
    act(() => m.expireGiveUp());
    expect(screen.queryByTestId("usb-status")).toBeNull();
    expect(screen.getByTestId("usb-failed")).toHaveTextContent("The dongle did not accept the change. Try again.");
    expect(seg("Standard")).toBeEnabled();
  });
});
