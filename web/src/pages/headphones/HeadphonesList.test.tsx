import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { HeadphonesList } from "./HeadphonesList";
import { emptyLibrarySnapshot } from "../../proto/library";
import type { LibraryDevice } from "../../proto/library";
import { ConnectFailureReason } from "../../proto/radio";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import type { AppValue } from "../../app/appContext";
import type { Session } from "../../session/session";
import type { FakeTransportOptions } from "../../transport/fake";
import { setup } from "./testApp";
import { UsbModeController } from "../../session/usbMode";

const CANS: LibraryDevice = { addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans", codecs: 0b1_1110 };

let session: Session | null = null;
afterEach(async () => {
  cleanup();
  await session?.stop();
  session = null;
});

async function mount(devices: LibraryDevice[], options: FakeTransportOptions = {}, app: Partial<AppValue> = {}) {
  const env = await setup(devices, options, app);
  session = env.session;
  render(
    <env.Wrapper>
      <HeadphonesList radio={env.radio} library={env.library} />
    </env.Wrapper>,
  );
  return env;
}

const button = (name: string) => screen.getByRole("button", { name });
const openSettings = () => fireEvent.click(button("Settings for Cans"));
const qualityButton = (name: string) => within(screen.getByRole("group", { name: "LDAC quality for Cans" })).getByRole("button", { name });
const savedCans = (env: Awaited<ReturnType<typeof mount>>) => env.transport.currentLibrarySnapshotForTest().devices[0];

describe("HeadphonesList connecting", () => {
  it("offers a retry only for a retryable failure", async () => {
    const { transport, radio } = await mount([CANS]);
    fireEvent.click(button("Connect Cans"));
    await screen.findByTestId("connect-progress");
    transport.resolveConnectAttempt("failed", ConnectFailureReason.Timeout);
    await radio.refreshRadio();
    expect(await screen.findByTestId("connect-outcome")).toHaveTextContent("The headphones did not respond.");
    await waitFor(() => expect(button("Try again")).toBeEnabled());

    fireEvent.click(button("Try again"));
    await screen.findByTestId("connect-progress");
    transport.resolveConnectAttempt("failed", ConnectFailureReason.NeedsPin);
    await radio.refreshRadio();
    expect(await screen.findByTestId("connect-outcome")).toHaveTextContent("These headphones need a PIN.");
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  });

  it("cancels a connect", async () => {
    await mount([CANS]);
    fireEvent.click(button("Connect Cans"));
    await screen.findByTestId("connect-progress");
    await waitFor(() => expect(button("Cancel")).toBeEnabled());
    fireEvent.click(button("Cancel"));
    expect(await screen.findByTestId("connect-outcome")).toHaveTextContent("Cancelled");
  });

  it("disconnects", async () => {
    await mount([{ ...CANS, connected: true }]);
    fireEvent.click(button("Disconnect Cans"));
    expect(await screen.findByRole("button", { name: "Connect Cans" })).toBeInTheDocument();
  });
});

describe("HeadphonesList per-headphone settings", () => {
  it("shows the saved LDAC quality, never chosen being 990, and saves a pick", async () => {
    const env = await mount([{ ...CANS, ldacQuality: 0 }]);
    openSettings();
    await waitFor(() => expect(qualityButton("990")).toHaveAttribute("aria-pressed", "true"));
    fireEvent.click(qualityButton("660"));
    await waitFor(() => expect(qualityButton("660")).toHaveAttribute("aria-pressed", "true"));
    expect(savedCans(env).ldacQuality).toBe(2);
  });

  it("presses nothing when the firmware does not report the saved quality", async () => {
    const env = await setup([CANS]);
    session = env.session;
    const snapshot = env.library.store.getSnapshot().snapshot!;
    env.library.store.set({ phase: "ready", snapshot: { ...snapshot, devices: [{ ...CANS, ldacQuality: undefined }] } });
    render(
      <env.Wrapper>
        <HeadphonesList radio={env.radio} library={env.library} />
      </env.Wrapper>,
    );
    openSettings();
    expect(within(screen.getByRole("group", { name: "LDAC quality for Cans" })).queryByRole("button", { pressed: true })).toBeNull();
    expect(screen.getByText(/doesn't report the saved choice/)).toBeInTheDocument();
  });

  it("assigns a sound profile", async () => {
    const effects = [{ id: 3, persistedSeq: 1, preset: { name: "Warm", crossfeed: "off" as const, bands: [], preamp: { kind: "auto" as const }, eqLocked: false } }];
    const env = await mount([CANS], { library: { ...emptyLibrarySnapshot(1), presetsReady: true, effects, devices: [CANS] } });
    openSettings();
    fireEvent.change(screen.getByLabelText("Sound profile"), { target: { value: "3" } });
    await waitFor(() => expect(savedCans(env).presetId).toBe(3));
  });

  it("pins a codec", async () => {
    const env = await mount([CANS]);
    openSettings();
    fireEvent.change(screen.getByLabelText("Codec"), { target: { value: "1" } });
    await waitFor(() => expect(savedCans(env).codecPin).toBe(1));
  });

  it("forgets only after confirming", async () => {
    const { transport } = await mount([CANS]);
    openSettings();
    fireEvent.click(button("Forget Cans"));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    expect(transport.currentLibrarySnapshotForTest().devices).toHaveLength(1);

    fireEvent.click(button("Forget Cans"));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Forget" }));
    await screen.findByText("No headphones saved yet");
  });
});

describe("HeadphonesList status", () => {
  it("reads codec and bitrate for the connected pair and never says a pair is off", async () => {
    await mount([{ ...CANS, connected: true }, { ...CANS, addr: "02:00:00:00:00:21", name: "Buds" }], {}, { text: { ...emptyHomeSnapshot(), codecWord: "LDAC", kbps: 990 } });
    expect(screen.getByTestId("paired-02:00:00:00:00:20")).toHaveTextContent("Connected · LDAC 990 kbps");
    const other = screen.getByTestId("paired-02:00:00:00:00:21");
    expect(other).toHaveTextContent("Saved · LDAC, aptX HD, aptX, SBC");
    expect(other).not.toHaveTextContent(/\boff\b/i);
  });
});

describe("HeadphonesList limits", () => {
  it("opens pairing from the button", async () => {
    const openPairing = vi.fn();
    await mount([CANS], {}, { openPairing });
    fireEvent.click(button("Pair new headphones"));
    expect(openPairing).toHaveBeenCalled();
  });

  it("waits while the dongle's own wizard is open", async () => {
    const { transport, radio } = await mount([CANS]);
    transport.patchRadio({ deviceWizardOpen: true });
    await radio.refreshRadio();
    expect(await screen.findByTestId("devices-in-use")).toBeInTheDocument();
    expect(button("Connect Cans")).toBeDisabled();
    expect(button("Pair new headphones")).toBeDisabled();
  });

  it("offers no pairing when 8 are saved", async () => {
    await mount(Array.from({ length: 8 }, (_, i) => ({ ...CANS, addr: `00:00:00:00:00:0${i}`, name: `Set ${i}` })));
    expect(screen.getByTestId("pair-full")).toBeInTheDocument();
    expect(button("Pair new headphones")).toBeDisabled();
  });

  it("says firmware is too old without the radio ops", async () => {
    await mount([], { enableRadio: false });
    expect(screen.getByTestId("devices-firmware-gate")).toBeInTheDocument();
  });
});

describe("HeadphonesList Max sample rate row", () => {
  const withHires = (): Partial<AppValue> => {
    const usbMode = new UsbModeController();
    usbMode.store.update((s) => ({ ...s, available: true, offered: [2, 1], hires: { supported: true, on: true, offered: true, pending: false, lastRevert: false } }));
    return { usbMode };
  };
  const row = () => screen.queryByTestId(`max-rate-${CANS.addr}`);

  it("96 kHz when the headphones advertised it", async () => {
    await mount([{ ...CANS, ldacCaps: 3 }], {}, withHires());
    openSettings();
    expect(row()).toHaveTextContent("Max sample rate 96 kHz");
  });

  it("48 kHz when LDAC was negotiated without 96 kHz", async () => {
    await mount([{ ...CANS, ldacCaps: 1 }], {}, withHires());
    openSettings();
    expect(row()).toHaveTextContent("Max sample rate 48 kHz");
  });

  it("no row when LDAC was never seen, or the firmware reports no caps", async () => {
    await mount([{ ...CANS, ldacCaps: 0 }], {}, withHires());
    openSettings();
    expect(row()).toBeNull();
    cleanup();
    await session?.stop();
    await mount([CANS], {}, withHires());
    openSettings();
    expect(row()).toBeNull();
  });

  it("no row when 96 kHz audio is not offered", async () => {
    await mount([{ ...CANS, ldacCaps: 3 }]);
    openSettings();
    expect(row()).toBeNull();
  });
});
