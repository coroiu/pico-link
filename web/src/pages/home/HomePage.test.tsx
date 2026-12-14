// Home through the whole app over the fake dongle: which cards show, and that each change reaches the dongle.
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CompanionApp } from "../../app/CompanionApp";
import { buildFaultRows } from "./faults";
import { encodeSetVoiceModeRequest } from "../../proto/ops";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import { VoiceCard } from "./VoiceCard";
import { ConnectionCard } from "./ConnectionCard";
import { DongleCard } from "./DongleCard";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.history.replaceState(null, "", "/");
});
const open = (qs = "") => {
  window.history.replaceState(null, "", `/?fake=1&${qs}`);
  render(<CompanionApp />);
};
const card = (id: string) => screen.findByTestId(id, undefined, { timeout: 3000 });

describe("Home cards", () => {
  it("playing LDAC: Quality, Sound, Switch and Connection; no mic or dongle card", async () => {
    open();
    await card("quality-card");
    expect(screen.getByTestId("sound-card")).toBeTruthy();
    expect(await card("switch-card")).toHaveTextContent("Office Speaker");
    expect(screen.getByTestId("connection-card")).toHaveTextContent("No skips or slowdowns recently.");
    expect(screen.queryByTestId("voice-card")).toBeNull();
    expect(screen.queryByTestId("dongle-home-card")).toBeNull();
  });

  it("a quality pick is sent, shown, and confirmed", async () => {
    open();
    const quality = await card("quality-card");
    fireEvent.click(within(quality).getByRole("button", { name: "660" }));
    await waitFor(() => expect(screen.getByTestId("toast")).toHaveTextContent("Saved on the dongle"), { timeout: 3000 });
    expect(within(quality).getByRole("button", { name: "660" })).toHaveAttribute("aria-pressed", "true");
  });

  it("a sound profile pick is saved on the pair", async () => {
    open();
    const select = within(await card("sound-card")).getByRole("combobox") as HTMLSelectElement;
    expect(select.value).toBe("1");
    fireEvent.change(select, { target: { value: "2" } });
    await waitFor(() => expect(screen.getByTestId("toast")).toBeTruthy(), { timeout: 3000 });
    expect(select.value).toBe("2");
  });

  it("Connect on a saved pair starts an attempt", async () => {
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Office Speaker" }, { timeout: 3000 }));
    await waitFor(() => expect(screen.getByTestId("home-eyebrow-label")).toHaveTextContent("Connecting"), { timeout: 3000 });
    expect(screen.queryByTestId("quality-card")).toBeNull();
  });

  it("not connected: no Quality or Sound, saved pairs instead", async () => {
    open("home=nolink");
    await waitFor(() => expect(screen.getByTestId("home-hero")).toHaveTextContent("Headphones not connected"), { timeout: 3000 });
    expect(await card("switch-card")).toHaveTextContent("Saved headphones");
    expect(screen.queryByTestId("quality-card")).toBeNull();
    expect(screen.queryByTestId("sound-card")).toBeNull();
    expect(screen.queryByTestId("connection-card")).toBeNull();
  });

  it("a board without a screen explains its light and button", async () => {
    open("headless=1");
    const dongle = await card("dongle-home-card");
    await waitFor(() => expect(dongle).toHaveTextContent("Solid: playing."), { timeout: 3000 });
  });

  it("offers no screen settings", async () => {
    open("headless=1");
    await card("dongle-home-card");
    expect(screen.getByTestId("home-page").textContent).not.toMatch(/brightness|screensaver|on-screen/i);
  });
});

describe("dongle card", () => {
  it("lists the button's actions and offers to change them", () => {
    const onChange = vi.fn();
    render(<DongleCard led="voice" buttons={{ single: 1, double: 3, hold: 4 }} onChange={onChange} />);
    const card = screen.getByTestId("dongle-home-card");
    expect(card).toHaveTextContent("Double blink: microphone is live.");
    expect(card).toHaveTextContent("PressPlay / pauseDouble pressVoice mode on / offHoldPair new headphones");
    fireEvent.click(screen.getByRole("button", { name: "Change" }));
    expect(onChange).toHaveBeenCalled();
  });
});

describe("microphone card", () => {
  it("never sends without a click, and sends an explicit state on one", async () => {
    const send = vi.fn().mockResolvedValue(true);
    const { rerender } = render(<VoiceCard voice={{ state: "off" }} onSetVoice={send} />);
    rerender(<VoiceCard voice={{ state: "on", codec: "mSBC" }} onSetVoice={send} />);
    rerender(<VoiceCard voice={{ state: "off" }} onSetVoice={send} />);
    expect(send).not.toHaveBeenCalled();
    await act(async () => void fireEvent.click(screen.getByRole("switch")));
    rerender(<VoiceCard voice={{ state: "on", codec: "mSBC" }} onSetVoice={send} />);
    await act(async () => void fireEvent.click(screen.getByRole("switch")));
    expect(send.mock.calls).toEqual([[true], [false]]);
    expect(Array.from(encodeSetVoiceModeRequest(7, true))).toEqual([1, 22, 7, 0, 1]);
  });

  it("is disabled while switching and says when the dongle refuses", async () => {
    const { rerender } = render(<VoiceCard voice={{ state: "starting" }} onSetVoice={vi.fn()} />);
    expect(screen.getByRole("switch")).toBeDisabled();
    rerender(<VoiceCard voice={{ state: "off" }} onSetVoice={vi.fn().mockResolvedValue(false)} />);
    await act(async () => void fireEvent.click(screen.getByRole("switch")));
    expect(screen.getByTestId("voice-caption")).toHaveTextContent("didn't switch");
  });
});

describe("Connection card", () => {
  const fault = (count: number) => ({ count, firstSeenMs: 90_000, lastSeenMs: 95_000, value: { kind: "none" as const } });
  const faults = (over: Record<string, ReturnType<typeof fault>>) => ({ ...emptyHomeSnapshot().faults, ...over });

  it("a plain sentence with the technical line under it, count capped at 99+", () => {
    render(<ConnectionCard faults={faults({ air_congested: fault(3), buf_overflow: fault(150) })} nowMs={100_000} linked context={{ ldac: true, adaptive: true }} />);
    expect(screen.getByTestId("fault-row-air_congested")).toHaveTextContent("Busy airwaves");
    expect(screen.getByTestId("fault-row-air_congested")).toHaveTextContent("Air congested · ×3 · 5 s ago");
    expect(screen.getByTestId("fault-row-buf_overflow")).toHaveTextContent("×99+");
  });

  it("still reports a dropped link with no headphones connected", () => {
    render(<ConnectionCard faults={faults({ air_link_lost: fault(1) })} nowMs={100_000} linked={false} context={{ ldac: false, adaptive: false }} />);
    expect(screen.getByTestId("fault-row-air_link_lost")).toHaveTextContent("Connection dropped");
  });

  it("carries the two mic faults", () => {
    expect(buildFaultRows(faults({ mic_start_failed: fault(1), mic_link_dropped: fault(2) }), 100_000).map((r) => r.name)).toEqual(["Mic didn't start", "Mic link dropped"]);
  });
});
