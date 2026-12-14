import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { DevicesTab } from "./DevicesTab";
import { LibraryController } from "../../session/library";
import { RadioController } from "../../session/radio";
import { Session } from "../../session/session";
import { emptyLibrarySnapshot } from "../../proto/library";
import type { LibraryDevice } from "../../proto/library";
import { ConnectFailureReason } from "../../proto/radio";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import { FakeTransport } from "../../transport/fake";
import type { FakeTransportOptions } from "../../transport/fake";

const CANS: LibraryDevice = { addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans", codecs: 0b1_1110 };
const FOUND = { addr: "02:00:00:00:01:01", bars: 3, alreadyPaired: false, name: "Fresh Buds" };

let session: Session | null = null;
afterEach(async () => {
  cleanup();
  await session?.stop();
  session = null;
});

async function mount(devices: LibraryDevice[], options: FakeTransportOptions = {}, text = emptyHomeSnapshot()) {
  const transport = new FakeTransport({ enableLibrary: true, enableRadio: true, library: { ...emptyLibrarySnapshot(1), presetsReady: true, devices }, ...options });
  transport.setScanCandidates([FOUND]);
  session = new Session(transport);
  await session.start();
  const library = new LibraryController(session);
  const radio = new RadioController(session);
  await library.refreshLibrary();
  await radio.refreshRadio();
  render(<DevicesTab radio={radio} library={library} text={text} onUpdate={() => undefined} />);
  return { transport, radio, library };
}

const button = (name: string) => screen.getByRole("button", { name });

describe("DevicesTab first-time pairing", () => {
  it("searches, pairs, shows progress and ends with the headphones saved and connected", async () => {
    const { transport, radio, library } = await mount([]);
    expect(screen.getByText("Pair your first headphones")).toBeInTheDocument();

    fireEvent.click(button("Search"));
    fireEvent.click(await screen.findByRole("button", { name: "Pair Fresh Buds" }));
    const progress = await screen.findByTestId("connect-progress");
    expect(progress).toHaveTextContent("Fresh Buds");

    transport.resolveConnectAttempt("ok");
    await radio.refreshRadio();
    await library.refreshLibrary();
    expect(await screen.findByTestId("connect-outcome")).toHaveTextContent("Connected to Fresh Buds");
    expect(await screen.findByRole("button", { name: "Disconnect Fresh Buds" })).toBeInTheDocument();
  });

  it("offers a retry only for a retryable failure", async () => {
    const { transport, radio } = await mount([CANS]);
    fireEvent.click(button("Connect Cans"));
    await screen.findByTestId("connect-progress");
    transport.resolveConnectAttempt("failed", ConnectFailureReason.Timeout);
    await radio.refreshRadio();
    const card = await screen.findByTestId("connect-outcome");
    expect(card).toHaveTextContent("The headphones did not respond.");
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
});

describe("DevicesTab search while audio plays", () => {
  const playing = { ...emptyHomeSnapshot(), linkConnected: true, levelPresent: true, uptimeMs: 5000, receivedMs: 4900 };

  it("asks first, and only searches when told to", async () => {
    const { radio } = await mount([CANS], {}, playing);
    fireEvent.click(button("Search"));
    expect(screen.getByRole("dialog")).toHaveTextContent("Pause the audio to search?");
    fireEvent.click(button("Cancel"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(radio.store.getSnapshot().ownScanSeq).toBeNull();

    fireEvent.click(button("Search"));
    fireEvent.click(button("Search anyway"));
    await waitFor(() => expect(radio.store.getSnapshot().ownScanSeq).not.toBeNull());
  });

  it("does not ask when the last level is old", async () => {
    await mount([CANS], {}, { ...playing, uptimeMs: 60_000 });
    fireEvent.click(button("Search"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByRole("button", { name: "Pair Fresh Buds" })).toBeInTheDocument();
  });
});

describe("DevicesTab search", () => {
  it("is searching, not empty-handed, before the inquiry has started", async () => {
    let t = 0;
    const { radio } = await mount([], { radioScript: { now: () => t, startDelayMs: 500, foundEveryMs: 100, scanMs: 1000, stepMs: 100 } });
    fireEvent.click(button("Search"));
    expect(await screen.findByTestId("pair-searching")).toHaveTextContent("Searching...");
    await waitFor(() => expect(radio.store.getSnapshot().snapshot).toMatchObject({ discovering: false, scanOwner: "host" }));
    expect(screen.queryByTestId("pair-nothing")).toBeNull();
    expect(screen.getByRole("button", { name: "Stop" })).toBeInTheDocument();

    t = 600;
    await radio.refreshRadio();
    expect(radio.store.getSnapshot().snapshot.discovering).toBe(true);
    expect(await screen.findByRole("button", { name: "Pair Fresh Buds" })).toBeInTheDocument();
  });
});

describe("DevicesTab saved headphones", () => {
  it("forgets only after confirming", async () => {
    const { transport } = await mount([CANS]);
    fireEvent.click(button("Forget Cans"));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    expect(transport.currentLibrarySnapshotForTest().devices).toHaveLength(1);

    fireEvent.click(button("Forget Cans"));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Forget" }));
    await screen.findByText("No headphones saved yet.");
  });

  it("disconnects", async () => {
    await mount([{ ...CANS, connected: true }]);
    fireEvent.click(button("Disconnect Cans"));
    expect(await screen.findByRole("button", { name: "Connect Cans" })).toBeInTheDocument();
  });

  it("sets LDAC quality and marks the pick", async () => {
    await mount([CANS]);
    fireEvent.click(button("Audio options for Cans"));
    const group = screen.getByRole("group", { name: "LDAC quality for Cans" });
    expect(within(group).queryByRole("button", { pressed: true })).toBeNull();
    fireEvent.click(within(group).getByRole("button", { name: "660" }));
    await waitFor(() => expect(within(group).getByRole("button", { name: "660" })).toHaveAttribute("aria-pressed", "true"));
  });
});

describe("DevicesTab limits", () => {
  it("waits while the dongle's own wizard is open", async () => {
    const { transport, radio } = await mount([CANS]);
    transport.patchRadio({ deviceWizardOpen: true });
    await radio.refreshRadio();
    expect(await screen.findByTestId("devices-in-use")).toBeInTheDocument();
    expect(button("Connect Cans")).toBeDisabled();
    expect(button("Search")).toBeDisabled();
    expect(button("Forget Cans")).toBeEnabled();
  });

  it("offers no search when 8 are saved", async () => {
    await mount(Array.from({ length: 8 }, (_, i) => ({ ...CANS, addr: `00:00:00:00:00:0${i}`, name: `Set ${i}` })));
    expect(screen.getByTestId("pair-full")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Search" })).toBeNull();
  });

  it("says firmware is too old without the radio ops", async () => {
    await mount([], { enableRadio: false });
    expect(screen.getByTestId("devices-firmware-gate")).toBeInTheDocument();
  });
});
