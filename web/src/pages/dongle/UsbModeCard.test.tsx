import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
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

async function mount(usb: UsbClassInfo | undefined) {
  const m = manualController();
  const r = await rig(m.controller, usb);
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

  it("rest: Full selected, technical names, help for the active mode", async () => {
    await mount(COMMITTED_FULL);
    const card = screen.getByTestId("usb-card");
    expect(within(card).getByRole("heading")).toHaveTextContent("USB audio");
    expect(seg("Full")).toHaveAttribute("aria-pressed", "true");
    expect(seg("Compatible")).toHaveAttribute("aria-pressed", "false");
    expect(seg("Full")).toHaveTextContent("UAC2");
    expect(seg("Compatible")).toHaveTextContent("UAC1");
    expect(card).toHaveTextContent("On a Mac, the volume slider follows volume changes made on the headphones. Sound quality is the same in both modes.");
    expect(screen.queryByTestId("usb-status")).toBeNull();
  });

  it("Compatible active: its own help", async () => {
    await mount({ active: 1, committed: 1, trial: 0, lastResult: 0 });
    expect(screen.getByTestId("usb-card")).toHaveTextContent(
      "Try this if a game console or older device doesn't play through the dongle. Sound quality is the same in both modes. Your computer's volume slider doesn't follow the headphones.",
    );
  });

  it("picking the active mode does nothing", async () => {
    const { r } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Full"));
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    expect(r.asked).toEqual([]);
  });

  it("confirm dialog: exact copy for a switch to Compatible", async () => {
    await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    const d = screen.getByTestId("usb-confirm");
    expect(d).toHaveTextContent("Switch USB audio to Compatible?");
    expect(d).toHaveTextContent("The dongle restarts. Audio stops for a few seconds.");
    expect(d).toHaveTextContent("It may show up as a new sound device. Check your computer's sound output and volume afterwards.");
    expect(d).toHaveTextContent("If this computer can't use Compatible, the dongle goes back to Full within a minute.");
    expect(screen.getByTestId("usb-go")).toHaveTextContent("Switch and restart");
    expect(screen.getByTestId("usb-cancel")).toHaveTextContent("Cancel");
  });

  it("confirm dialog: names swap for a switch to Full", async () => {
    await mount({ active: 1, committed: 1, trial: 0, lastResult: 0 });
    fireEvent.click(seg("Full"));
    const d = screen.getByTestId("usb-confirm");
    expect(d).toHaveTextContent("Switch USB audio to Full?");
    expect(d).toHaveTextContent("If this computer can't use Full, the dongle goes back to Compatible within a minute.");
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
    expect(seg("Full")).toHaveAttribute("aria-pressed", "true");
  });

  it("Switch and restart sends the op and shows Restarting with the segments disabled", async () => {
    const { r } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await waitFor(() => expect(screen.getByTestId("usb-status")).toHaveTextContent("Restarting the dongle..."));
    expect(r.asked).toEqual([1]);
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    expect(seg("Full")).toBeDisabled();
    expect(seg("Compatible")).toBeDisabled();
  });

  it("Checking, then Still waiting after the window", async () => {
    const { m } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await screen.findByText("Restarting the dongle...");
    const next = await rig(m.controller, { active: 1, committed: 2, trial: 1, lastResult: 0 });
    rigs.push(next);
    await waitFor(() => expect(screen.getByTestId("usb-status")).toHaveTextContent("Checking that this computer can use Compatible..."));
    act(() => m.expireWindow());
    expect(screen.getByTestId("usb-status")).toHaveTextContent("Still waiting for the dongle. If Chrome doesn't reconnect by itself, press Connect and pick Pico Link.");
  });

  it("done: the card returns to rest and a toast says so", async () => {
    const { m } = await mount(COMMITTED_FULL);
    fireEvent.click(seg("Compatible"));
    fireEvent.click(screen.getByTestId("usb-go"));
    await screen.findByText("Restarting the dongle...");
    rigs.push(await rig(m.controller, { active: 1, committed: 1, trial: 0, lastResult: 1 }));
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
    rigs.push(await rig(m.controller, { active: 2, committed: 2, trial: 0, lastResult: 2 }));
    const box = await screen.findByTestId("usb-reverted");
    const alert = within(box).getByRole("alert");
    expect(alert).toHaveTextContent("USB audio went back to Full. This computer didn't start using Compatible.");
    expect(screen.queryByTestId("toast")).toBeNull();
    fireEvent.click(screen.getByTestId("usb-reverted-ok"));
    expect(screen.queryByTestId("usb-reverted")).toBeNull();
  });

  it("reverted from a switch this page did not start still shows on connect", async () => {
    await mount({ active: 1, committed: 1, trial: 0, lastResult: 2 });
    expect(screen.getByTestId("usb-reverted")).toHaveTextContent("USB audio went back to Compatible. This computer didn't start using Full.");
  });

  it("a refused op shows the existing failure copy", async () => {
    const { m } = await mount(COMMITTED_FULL);
    await act(() => m.controller.switchTo(3));
    expect(screen.getByTestId("usb-failed")).toHaveTextContent("The dongle did not accept the change. Try again.");
    expect(screen.getByTestId("usb-failed")).toHaveAttribute("role", "alert");
  });

  it("a trial pending on connect: Checking line, segments stay enabled, committed mode cancels it", async () => {
    const { r } = await mount({ active: 1, committed: 2, trial: 1, lastResult: 0 });
    expect(screen.getByTestId("usb-status")).toHaveTextContent("Checking that this computer can use Compatible...");
    expect(seg("Full")).toBeEnabled();
    expect(seg("Compatible")).toBeEnabled();
    fireEvent.click(seg("Compatible"));
    expect(screen.queryByTestId("usb-confirm")).toBeNull();
    fireEvent.click(seg("Full"));
    expect(screen.getByTestId("usb-confirm")).toHaveTextContent("Switch USB audio to Full?");
    fireEvent.click(screen.getByTestId("usb-go"));
    await waitFor(() => expect(r.asked).toEqual([2]));
  });
});
