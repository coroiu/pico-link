import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToastProvider } from "../../components/ui/Toast";
import { UsbModeCard, UsbModeToaster } from "./UsbModeCard";
import { COMMITTED_FULL, manualController, rig, stopRig } from "../../test/usbHarness";
import type { Rig } from "../../test/usbHarness";
import type { UsbClassInfo, UsbHiresInfo } from "../../proto/info";
import type { FakeTransportOptions } from "../../transport/fake";
import { TRY_LATER } from "../tryLater";

const rigs: Rig[] = [];
afterEach(async () => {
  cleanup();
  for (const r of rigs.splice(0)) await stopRig(r);
});

async function mount(usb: UsbClassInfo | undefined, opts: FakeTransportOptions = {}) {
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
    expect(card).toHaveTextContent("On a Mac, the volume slider follows volume changes made on the headphones. Standard and Compatible sound the same. Standard is also called UAC2, and Compatible is also called UAC1.");
    expect(screen.queryByTestId("usb-status")).toBeNull();
  });

  it("Compatible active: its own help", async () => {
    await mount({ active: 1, committed: 1, trial: 0, lastResult: 0 });
    expect(screen.getByTestId("usb-card")).toHaveTextContent(
      "Try this if a game console or older device doesn't play through the dongle. Standard and Compatible sound the same. Your computer's volume slider doesn't follow the headphones. Standard is also called UAC2, and Compatible is also called UAC1.",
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
    await mount({ active: 4, committed: 4, trial: 0, lastResult: 0 }, { usbModesSupported: (1 << 1) | (1 << 2) | (1 << 4) });
    const card = screen.getByTestId("usb-card");
    expect(screen.getByTestId("usb-active-only")).toHaveTextContent("Mode 4");
    expect(within(card).queryAllByRole("button")).toHaveLength(0);
    expect(card).not.toHaveTextContent("sound the same");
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

const OFF: UsbHiresInfo = { supported: true, on: false, offered: false, pending: false, lastRevert: false };
const ON: UsbHiresInfo = { ...OFF, on: true, offered: true };
const sw = () => screen.getByRole("switch", { name: "96 kHz audio" });

async function mountHires(hires: UsbHiresInfo | undefined, usb: UsbClassInfo = COMMITTED_FULL, extra: FakeTransportOptions = {}) {
  const asked: boolean[] = [];
  const out = await mount(usb, { usbHires: hires, onUsbHires: (on) => asked.push(on), ...extra });
  return { ...out, asked };
}

describe("USB audio card: 96 kHz audio", () => {
  it("no switch on firmware before info_ver 12, and the card keeps Standard / Compatible", async () => {
    await mountHires(undefined);
    expect(screen.queryByRole("switch")).toBeNull();
    const names = within(screen.getByRole("group", { name: "USB audio" })).getAllByRole("button").map((b) => b.textContent);
    expect(names).toEqual(["StandardFor computers", "CompatibleFor game consoles and older devices"]);
    expect(screen.getByTestId("usb-card")).not.toHaveTextContent("Hi-res");
  });

  it("no switch when the dongle reports the byte but not the setting", async () => {
    await mountHires({ ...OFF, supported: false });
    expect(screen.queryByRole("switch")).toBeNull();
  });

  it("a bit for the old Hi-res class does not add an option", async () => {
    await mountHires(OFF, COMMITTED_FULL, { usbModesSupported: (1 << 1) | (1 << 2) | (1 << 3) });
    expect(screen.queryByRole("button", { name: /^Hi-res/ })).toBeNull();
  });

  it("shows the switch Off with its label and help", async () => {
    await mountHires(OFF);
    expect(sw()).toHaveAttribute("aria-checked", "false");
    expect(screen.getByTestId("usb-hires")).toHaveTextContent("96 kHz audio");
    expect(screen.getByTestId("usb-hires")).toHaveTextContent(
      "Offers 96 kHz to your computer, which picks 48 or 96 kHz. Only helps with 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz. Works with Standard and Compatible.",
    );
  });

  it("turning on: confirm copy, then op 32 on and Restarting with the controls disabled", async () => {
    const { asked } = await mountHires(OFF);
    fireEvent.click(sw());
    const d = screen.getByTestId("usb-hires-confirm");
    expect(d).toHaveTextContent("Turn on 96 kHz audio?");
    expect(d).toHaveTextContent("Only helps with 96 kHz music. Headphones that can't play 96 kHz get 48 kHz.");
    expect(d).toHaveTextContent("The dongle restarts. Audio stops for a few seconds.");
    expect(d).toHaveTextContent("96 kHz audio stays on once this computer starts using it. After two failed tries, the dongle turns it off.");
    expect(d).not.toHaveTextContent("new sound device");
    expect(screen.getByTestId("usb-hires-go")).toHaveTextContent("Turn on and restart");
    fireEvent.click(screen.getByTestId("usb-hires-go"));
    await waitFor(() => expect(screen.getByTestId("usb-status")).toHaveTextContent("Restarting the dongle..."));
    expect(asked).toEqual([true]);
    expect(sw()).toBeDisabled();
    expect(seg("Compatible")).toBeDisabled();
    expect(sw()).toHaveAttribute("aria-checked", "true");
  });

  it("turning off: shorter confirm, sends off", async () => {
    const { asked } = await mountHires(ON);
    expect(sw()).toHaveAttribute("aria-checked", "true");
    fireEvent.click(sw());
    const d = screen.getByTestId("usb-hires-confirm");
    expect(d).toHaveTextContent("Turn off 96 kHz audio?");
    expect(d).not.toHaveTextContent("Only helps with 96 kHz music. Headphones");
    expect(d).not.toHaveTextContent("stays on once");
    expect(screen.getByTestId("usb-hires-go")).toHaveTextContent("Turn off and restart");
    fireEvent.click(screen.getByTestId("usb-hires-go"));
    await waitFor(() => expect(asked).toEqual([false]));
  });

  it("Cancel sends nothing", async () => {
    const { asked, m } = await mountHires(OFF);
    fireEvent.click(sw());
    fireEvent.click(screen.getByTestId("usb-hires-cancel"));
    expect(screen.queryByTestId("usb-hires-confirm")).toBeNull();
    expect(asked).toEqual([]);
    expect(m.controller.store.getSnapshot().phase).toBe("rest");
  });

  it("trial after the restart: waiting line without a class, then done toast on commit", async () => {
    const { m } = await mountHires(OFF);
    fireEvent.click(sw());
    fireEvent.click(screen.getByTestId("usb-hires-go"));
    await screen.findByText("Restarting the dongle...");
    const trial = await rig(m.controller, { active: 2, committed: 2, trial: 2, lastResult: 0 }, { usbHires: { ...OFF, pending: true } });
    rigs.push(trial);
    await waitFor(() => expect(screen.getByTestId("usb-status")).toHaveTextContent("Waiting for this computer to start using the dongle again."));
    expect(screen.getByTestId("usb-status")).not.toHaveTextContent("Standard");
    const done = await rig(m.controller, { active: 2, committed: 2, trial: 0, lastResult: 1 }, { usbHires: ON });
    rigs.push(done);
    await waitFor(() => expect(screen.getByText("96 kHz audio is now on.")).toBeInTheDocument());
    expect(screen.queryByTestId("usb-status")).toBeNull();
    expect(sw()).toHaveAttribute("aria-checked", "true");
  });

  it("a trial the page did not start (device, restore) shows the waiting line too", async () => {
    await mountHires({ ...OFF, pending: true }, { active: 2, committed: 2, trial: 2, lastResult: 0 });
    expect(screen.getByTestId("usb-status")).toHaveTextContent("Waiting for this computer to start using the dongle again.");
  });

  it("reverted (bit 4): the 96 kHz notice, not the class one; OK dismisses it", async () => {
    await mountHires({ ...OFF, lastRevert: true }, { active: 2, committed: 2, trial: 0, lastResult: 2 });
    expect(screen.getByTestId("usb-hires-reverted")).toHaveTextContent("96 kHz audio didn't work after two tries. It's off again.");
    expect(screen.queryByTestId("usb-reverted")).toBeNull();
    fireEvent.click(screen.getByTestId("usb-hires-reverted-ok"));
    expect(screen.queryByTestId("usb-hires-reverted")).toBeNull();
  });

  it("a class revert without bit 4 still names the class", async () => {
    await mountHires(OFF, { active: 2, committed: 2, trial: 0, lastResult: 2, lastTrial: 1 });
    expect(screen.getByTestId("usb-reverted")).toHaveTextContent("Compatible didn't work");
    expect(screen.queryByTestId("usb-hires-reverted")).toBeNull();
  });

  it("this page's own toggle that comes back unchanged after a restart reads as reverted", async () => {
    const { m } = await mountHires(OFF);
    fireEvent.click(sw());
    fireEvent.click(screen.getByTestId("usb-hires-go"));
    await screen.findByText("Restarting the dongle...");
    const back = await rig(m.controller, COMMITTED_FULL, { usbHires: OFF });
    rigs.push(back);
    await waitFor(() => expect(screen.getByTestId("usb-hires-reverted")).toBeInTheDocument());
    expect(m.controller.store.getSnapshot().phase).toBe("rest");
  });

  it("over Bluetooth a refusal for now says try later and leaves the switch usable", async () => {
    const { asked } = await mountHires(OFF, COMMITTED_FULL, { kind: "ble", refuseUsbSwitchOverBle: true });
    fireEvent.click(sw());
    fireEvent.click(screen.getByTestId("usb-hires-go"));
    await waitFor(() => expect(screen.getByTestId("usb-failed")).toHaveTextContent(TRY_LATER));
    expect(asked).toEqual([]);
    expect(sw()).toBeEnabled();
    expect(screen.queryByTestId("usb-status")).toBeNull();
  });

  it("a v0.19.0 dongle running the Hi-res class: one line, no controls", async () => {
    await mountHires(undefined, { active: 3, committed: 3, trial: 0, lastResult: 0 }, { usbModesSupported: (1 << 1) | (1 << 2) | (1 << 3) });
    expect(screen.getByTestId("usb-class3")).toHaveTextContent("96 kHz audio is on. Update the dongle to change it.");
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByRole("button", { name: /^Standard/ })).toBeNull();
    expect(screen.getByTestId("usb-card")).not.toHaveTextContent("Hi-res");
  });
});
