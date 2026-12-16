import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { PairingFlow } from "./PairingFlow";
import type { LibraryDevice } from "../../proto/library";
import { ConnectFailureReason } from "../../proto/radio";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import type { AppValue } from "../../app/appContext";
import type { Session } from "../../session/session";
import type { FakeTransportOptions } from "../../transport/fake";
import { setup } from "./testApp";

const CANS: LibraryDevice = { addr: "02:00:00:00:00:20", presetId: 0, connected: false, name: "Cans", codecs: 0b1_1110 };
const FOUND = { addr: "02:00:00:00:01:01", bars: 3, alreadyPaired: false, name: "Fresh Buds" };
const PLAYING = { ...emptyHomeSnapshot(), linkConnected: true, levelPresent: true, uptimeMs: 5000, receivedMs: 4900 };

let session: Session | null = null;
afterEach(async () => {
  cleanup();
  await session?.stop();
  session = null;
});

async function mount(devices: LibraryDevice[], options: FakeTransportOptions = {}, app: Partial<AppValue> = {}, firstRun = false) {
  const env = await setup(devices, options, app);
  env.transport.setScanCandidates([FOUND]);
  session = env.session;
  const view = render(
    <env.Wrapper>
      <PairingFlow firstRun={firstRun} />
    </env.Wrapper>,
  );
  return { ...env, view };
}

const button = (name: string) => screen.getByRole("button", { name });
/** A button can show up while it is still disabled by the action that revealed it, and a click then does nothing. */
async function clickWhenEnabled(name: string) {
  const found = await screen.findByRole("button", { name });
  await waitFor(() => expect(found).toBeEnabled());
  fireEvent.click(button(name));
}

describe("PairingFlow", () => {
  it("searches, pairs, shows the steps and ends saved and connected", async () => {
    const closeFlow = vi.fn();
    const { transport, radio, library } = await mount([], {}, { closeFlow }, true);
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Pair your first headphones");

    fireEvent.click(button("Search for headphones"));
    await clickWhenEnabled("Pair Fresh Buds");
    expect(await screen.findByTestId("connect-progress")).toHaveTextContent("Connecting to Fresh Buds");

    await waitFor(() => expect(radio.store.getSnapshot().snapshot.attempt).toBeDefined());
    transport.resolveConnectAttempt("ok");
    await radio.refreshRadio();
    await library.refreshLibrary();
    expect(await screen.findByTestId("pair-done")).toHaveTextContent("Fresh Buds is connected");
    expect(screen.getByTestId("pair-done")).toHaveTextContent("choose Pico Link as the output");

    fireEvent.click(button("Open Pico Link"));
    expect(closeFlow).toHaveBeenCalled();
  });

  it("marks the failed step and retries", async () => {
    const { transport, radio } = await mount([]);
    fireEvent.click(button("Search for headphones"));
    await clickWhenEnabled("Pair Fresh Buds");
    await waitFor(() => expect(radio.store.getSnapshot().snapshot.attempt).toBeDefined());
    transport.resolveConnectAttempt("failed", ConnectFailureReason.Timeout);
    await radio.refreshRadio();
    expect(await screen.findByTestId("connect-outcome")).toHaveTextContent("The headphones did not respond.");
    expect(screen.getByTestId("step-connecting")).toHaveAttribute("data-status", "failed");
    await clickWhenEnabled("Try again");
    expect(await screen.findByTestId("connect-progress")).toBeInTheDocument();
  });

  it("goes back to the list when the connect is cancelled", async () => {
    await mount([]);
    fireEvent.click(button("Search for headphones"));
    await clickWhenEnabled("Pair Fresh Buds");
    await clickWhenEnabled("Cancel");
    expect(await screen.findByRole("button", { name: "Pair Fresh Buds" })).toBeInTheDocument();
  });

  it("warns before searching while audio plays", async () => {
    const { radio } = await mount([{ ...CANS, connected: true }], {}, { text: PLAYING });
    fireEvent.click(button("Search for headphones"));
    expect(screen.getByRole("dialog")).toHaveTextContent("Sound to Cans stops");
    fireEvent.click(button("Cancel"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(radio.store.getSnapshot().ownScanSeq).toBeNull();

    fireEvent.click(button("Search for headphones"));
    fireEvent.click(button("Search anyway"));
    await waitFor(() => expect(radio.store.getSnapshot().ownScanSeq).not.toBeNull());
  });

  it("does not warn when the last level is old", async () => {
    await mount([CANS], {}, { text: { ...PLAYING, uptimeMs: 60_000 } });
    fireEvent.click(button("Search for headphones"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByRole("button", { name: "Pair Fresh Buds" })).toBeInTheDocument();
  });

  it("is searching, not empty-handed, before the inquiry has started, and stops on leaving", async () => {
    let t = 0;
    const { radio, view } = await mount([], { radioScript: { now: () => t, startDelayMs: 500, foundEveryMs: 100, scanMs: 1000, stepMs: 100 } });
    fireEvent.click(button("Search for headphones"));
    expect(await screen.findByTestId("pair-searching")).toHaveTextContent("Found so far: 0");
    await waitFor(() => expect(radio.store.getSnapshot().snapshot).toMatchObject({ discovering: false, scanOwner: "host" }));
    expect(screen.queryByTestId("pair-nothing")).toBeNull();

    t = 600;
    await radio.refreshRadio();
    expect(await screen.findByRole("button", { name: "Pair Fresh Buds" })).toBeInTheDocument();
    view.unmount();
    await waitFor(() => expect(radio.store.getSnapshot().snapshot.scanOwner).toBe("none"));
  });

  it("says nothing was found once the search ends empty", async () => {
    let t = 0;
    const { radio, transport } = await mount([], { radioScript: { now: () => t, foundEveryMs: 100, scanMs: 1000, stepMs: 100 } });
    transport.setScanCandidates([]);
    fireEvent.click(button("Search for headphones"));
    await screen.findByRole("button", { name: "Stop" });
    await waitFor(() => expect(radio.store.getSnapshot().ownScanSeq).not.toBeNull());
    t = 2000;
    await radio.refreshRadio();
    expect(await screen.findByTestId("pair-nothing")).toHaveTextContent("No headphones found");
  });

  it("does not trap setup on firmware without device management", async () => {
    const closeFlow = vi.fn();
    await mount([], { enableRadio: false }, { closeFlow }, true);
    expect(closeFlow).toHaveBeenCalled();
  });

  describe("leaving", () => {
    const EXIT = { name: /^(Back|Skip for now)$/ };

    it("has a visible way out in every state, setup or not", async () => {
      for (const firstRun of [false, true]) {
        const closeFlow = vi.fn();
        const { transport, radio } = await mount([], {}, { closeFlow }, firstRun);
        const exits = () => screen.getAllByRole("button", EXIT);
        expect(exits().length).toBeGreaterThan(0); // prep
        fireEvent.click(button("Search for headphones"));
        await screen.findByTestId("scan-results"); // searching or picking
        expect(exits().length).toBeGreaterThan(0);
        await clickWhenEnabled("Pair Fresh Buds");
        await waitFor(() => expect(radio.store.getSnapshot().snapshot.attempt).toBeDefined());
        expect(exits().length).toBeGreaterThan(0); // connecting
        transport.resolveConnectAttempt("failed", ConnectFailureReason.Timeout);
        await radio.refreshRadio();
        await screen.findByTestId("connect-outcome");
        expect(exits().length).toBeGreaterThan(0); // failed
        fireEvent.click(exits()[0]);
        await waitFor(() => expect(closeFlow).toHaveBeenCalledTimes(1));
        cleanup();
        await session?.stop();
        session = null;
      }
    });

    it("leaves from the done page", async () => {
      const closeFlow = vi.fn();
      const { transport, radio, library } = await mount([], {}, { closeFlow });
      fireEvent.click(button("Search for headphones"));
      await clickWhenEnabled("Pair Fresh Buds");
      await waitFor(() => expect(radio.store.getSnapshot().snapshot.attempt).toBeDefined());
      transport.resolveConnectAttempt("ok");
      await radio.refreshRadio();
      await library.refreshLibrary();
      await screen.findByTestId("pair-done");
      fireEvent.click(button("Done"));
      expect(closeFlow).toHaveBeenCalledTimes(1);
    });

    it("Escape leaves, and does not when the search warning is open", async () => {
      const closeFlow = vi.fn();
      await mount([{ ...CANS, connected: true }], {}, { closeFlow, text: PLAYING });
      fireEvent.click(button("Search for headphones"));
      expect(screen.getByRole("dialog")).toBeInTheDocument();
      fireEvent.keyDown(window, { key: "Escape" });
      expect(closeFlow).not.toHaveBeenCalled();
      fireEvent.click(button("Cancel"));
      fireEvent.keyDown(window, { key: "Escape" });
      await waitFor(() => expect(closeFlow).toHaveBeenCalledTimes(1));
    });

    it("the back gesture leaves", async () => {
      const closeFlow = vi.fn();
      await mount([], {}, { closeFlow });
      expect(window.history.state?.plFlow).toBe(true);
      window.history.back();
      await waitFor(() => expect(closeFlow).toHaveBeenCalledTimes(1));
    });

    it("cancels a connect in flight before leaving", async () => {
      const closeFlow = vi.fn();
      const { radio } = await mount([], {}, { closeFlow });
      const cancel = vi.spyOn(radio, "cancelConnect");
      fireEvent.click(button("Search for headphones"));
      await clickWhenEnabled("Pair Fresh Buds");
      await waitFor(() => expect(radio.store.getSnapshot().snapshot.attempt).toBeDefined());
      fireEvent.click(button("Back"));
      await waitFor(() => expect(closeFlow).toHaveBeenCalledTimes(1));
      expect(cancel).toHaveBeenCalledTimes(1);
    });

    it("shows a refused cancel, then leaves on the next try", async () => {
      const closeFlow = vi.fn();
      const { radio } = await mount([], {}, { closeFlow });
      const cancel = vi.spyOn(radio, "cancelConnect").mockResolvedValue({ kind: "timeout" });
      fireEvent.click(button("Search for headphones"));
      await clickWhenEnabled("Pair Fresh Buds");
      await waitFor(() => expect(radio.store.getSnapshot().snapshot.attempt).toBeDefined());
      fireEvent.click(button("Back"));
      expect(await screen.findByTestId("devices-error")).toBeInTheDocument();
      expect(closeFlow).not.toHaveBeenCalled();
      fireEvent.click(button("Back"));
      await waitFor(() => expect(closeFlow).toHaveBeenCalledTimes(1));
      expect(cancel).toHaveBeenCalledTimes(1);
    });

    it("ends a search it started when leaving mid-scan", async () => {
      let t = 0;
      const closeFlow = vi.fn();
      const { radio, view } = await mount([], { radioScript: { now: () => t, startDelayMs: 500, foundEveryMs: 100, scanMs: 1000, stepMs: 100 } }, { closeFlow });
      fireEvent.click(button("Search for headphones"));
      await waitFor(() => expect(radio.store.getSnapshot().snapshot.scanOwner).toBe("host"));
      fireEvent.click(button("Back"));
      await waitFor(() => expect(closeFlow).toHaveBeenCalledTimes(1));
      view.unmount();
      t = 600;
      await waitFor(async () => {
        await radio.refreshRadio();
        expect(radio.store.getSnapshot().snapshot.scanOwner).toBe("none");
      });
    });
  });
});
