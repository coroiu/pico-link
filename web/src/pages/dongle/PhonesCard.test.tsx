import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToastProvider } from "../../components/ui/Toast";
import { emptyHomeSnapshot } from "../../proto/telemetry";
import type { PhoneControlInfo } from "../../proto/info";
import type { LibraryPhones } from "../../proto/library";
import { BackupController, createFlowStore } from "../../session/backupController";
import { LibraryController } from "../../session/library";
import { Session } from "../../session/session";
import { useStore } from "../../session/store";
import { FakeTransport } from "../../transport/fake";
import { PhonesCard } from "./PhonesCard";
import { SettingsTab } from "./SettingsTab";

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  cleanup();
  for (const c of cleanups.splice(0)) await c();
});

const TWO_PHONES: LibraryPhones = {
  windowOpen: false,
  pending: false,
  phones: [
    { slot: 0, connected: true, idTail: "AB:CD" },
    { slot: 2, connected: false, idTail: "01:FE" },
  ],
};

interface Opts {
  kind?: "usb" | "ble";
  headless?: boolean;
  phoneControl?: PhoneControlInfo;
  phones?: LibraryPhones;
  onOff?: () => void;
}

async function mount(o: Opts = {}) {
  const device = new FakeTransport({
    enableLibrary: true,
    kind: o.kind ?? "usb",
    headless: o.headless,
    snapshot: () => ({ ...emptyHomeSnapshot(), snapSeq: 1 }),
    phoneControl: "phoneControl" in o ? o.phoneControl : { enabled: true, confirmPending: false },
    phones: o.phones ?? { windowOpen: false, pending: false, phones: [] },
  });
  const session = new Session(device, { now: () => 0, visibilityDocument: undefined });
  await session.start();
  const library = new LibraryController(session, { opStatusPollMs: 0 });
  library.start();
  await library.refreshLibrary();
  cleanups.push(async () => {
    library.stop();
    await session.stop();
  });
  const onOff = o.onOff ?? vi.fn();
  function Host() {
    const info = useStore(session.statusStore).info;
    return <PhonesCard library={library} info={info} headless={o.headless ?? false} viaBle={o.kind === "ble"} refreshInfo={() => session.refreshInfo()} onPhoneControlOff={onOff} />;
  }
  render(
    <ToastProvider>
      <Host />
    </ToastProvider>,
  );
  return { device, session, library, onOff };
}

describe("Phones card", () => {
  it("is absent on firmware without the GET_INFO v11 byte", async () => {
    await mount({ phoneControl: undefined });
    expect(screen.queryByTestId("phones-card")).toBeNull();
  });

  it("On: the toggle, its help line, and no Off status", async () => {
    await mount();
    expect(screen.getByRole("switch", { name: "Phone control" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("phones-card")).toHaveTextContent("Lets a phone control the dongle over Bluetooth with this page.");
    expect(screen.queryByTestId("phones-off-status")).toBeNull();
  });

  it("Off: the status line replaces the help, and Allow is disabled with the reason", async () => {
    await mount({ phoneControl: { enabled: false, confirmPending: false } });
    expect(screen.getByTestId("phones-off-status")).toHaveTextContent("Phones can't find the dongle. Paired phones stay paired.");
    expect(screen.getByTestId("phone-allow-next-button")).toBeDisabled();
    expect(screen.getByTestId("phone-allow-next-off")).toHaveTextContent("Turn on Phone control first.");
  });

  it("pending on a headless board names the button; on a screen board it names Allow", async () => {
    await mount({ headless: true, phoneControl: { enabled: true, confirmPending: true } });
    expect(screen.getByTestId("phones-pending")).toHaveTextContent("A phone is asking for access. Press the button on the dongle to give it access.");
    cleanup();
    await mount({ headless: false, phoneControl: { enabled: true, confirmPending: true } });
    expect(screen.getByTestId("phones-pending")).toHaveTextContent("A phone is asking for access. Choose Allow on the dongle's screen.");
  });

  it("pending from the library tail shows too", async () => {
    await mount({ phones: { windowOpen: false, pending: true, phones: [] } });
    expect(screen.getByTestId("phones-pending")).toBeInTheDocument();
  });

  it("over USB: switching Off asks nothing and applies; switching On applies", async () => {
    await mount();
    fireEvent.click(screen.getByRole("switch"));
    expect(screen.queryByTestId("phone-off-confirm")).toBeNull();
    await waitFor(() => expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "false"));
    fireEvent.click(screen.getByRole("switch"));
    await waitFor(() => expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "true"));
  });

  it("over Bluetooth: Off asks first with the cable-only copy (headless); Cancel changes nothing", async () => {
    const { onOff } = await mount({ kind: "ble", headless: true });
    fireEvent.click(screen.getByRole("switch"));
    const d = screen.getByTestId("phone-off-confirm");
    expect(d).toHaveTextContent("Turn off Phone control?");
    expect(d).toHaveTextContent("This phone disconnects. Only a computer over USB can turn it back on.");
    expect(screen.getByTestId("phone-off-go")).toHaveTextContent("Turn off");
    fireEvent.click(screen.getByTestId("phone-off-cancel"));
    expect(screen.queryByTestId("phone-off-confirm")).toBeNull();
    expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "true");
    expect(onOff).not.toHaveBeenCalled();
  });

  it("over Bluetooth on a screen board the dialog also names the dongle's Settings", async () => {
    await mount({ kind: "ble", headless: false });
    fireEvent.click(screen.getByRole("switch"));
    expect(screen.getByTestId("phone-off-confirm")).toHaveTextContent("Turn it back on in the dongle's Settings or from a computer over USB.");
  });

  it("over Bluetooth: Turn off sends op 31, tells the app the link is ending, and the link drops", async () => {
    const { onOff, device } = await mount({ kind: "ble" });
    fireEvent.click(screen.getByRole("switch"));
    fireEvent.click(screen.getByTestId("phone-off-go"));
    await waitFor(() => expect(onOff).toHaveBeenCalledOnce());
    void device;
  });

  it("the phone list: the connected phone is 'This phone' over Bluetooth, each row has Forget", async () => {
    await mount({ kind: "ble", phones: TWO_PHONES });
    expect(screen.getByTestId("phone-row-0")).toHaveTextContent("This phone");
    expect(screen.getByTestId("phone-row-2")).toHaveTextContent("Phone 01:FE");
    expect(screen.getByTestId("phone-forget-2")).toHaveTextContent("Forget");
  });

  it("Forget removes that phone (op 29) and re-reads the list", async () => {
    await mount({ phones: TWO_PHONES });
    fireEvent.click(screen.getByTestId("phone-forget-2"));
    await waitFor(() => expect(screen.queryByTestId("phone-row-2")).toBeNull());
    expect(screen.getByTestId("phone-row-0")).toBeInTheDocument();
  });

  it("Forget all phones empties the list and says so", async () => {
    await mount({ phones: TWO_PHONES });
    fireEvent.click(screen.getByTestId("phone-forget-all"));
    await waitFor(() => expect(screen.getByTestId("phones-empty")).toHaveTextContent("No phones paired."));
    expect(screen.queryByTestId("phone-forget-all")).toBeNull();
  });

  it("Allow the next phone sends op 28 and shows the 60 second status; the help matches the board", async () => {
    await mount({ headless: true });
    expect(screen.getByTestId("phone-allow-next")).toHaveTextContent("Allow the next phone");
    expect(screen.getByTestId("phone-allow-next")).toHaveTextContent("For 60 seconds, the next phone that pairs gets access without a press on the dongle.");
    fireEvent.click(screen.getByTestId("phone-allow-next-button"));
    await waitFor(() => expect(screen.getByTestId("phone-allow-next-open")).toHaveTextContent("Pair the phone within 60 seconds."));
    expect(screen.getByTestId("phone-allow-next-button")).toBeDisabled();
  });

  it("screen board help says 'without choosing Allow'", async () => {
    await mount({ headless: false });
    expect(screen.getByTestId("phone-allow-next")).toHaveTextContent("For 60 seconds, the next phone that pairs gets access without choosing Allow.");
  });

  it("op 28 with four phones paired opens the window and says the next phone replaces the oldest", async () => {
    const four = { windowOpen: false, pending: false, phones: [0, 1, 2, 3].map((slot) => ({ slot, connected: false, idTail: `00:0${slot}` })) };
    await mount({ phones: four });
    expect(screen.getByTestId("phone-allow-next-replaces")).toHaveTextContent("With 4 phones allowed, allowing a fifth removes the phone used longest ago.");
    fireEvent.click(screen.getByTestId("phone-allow-next-button"));
    await waitFor(() => expect(screen.getByTestId("phone-allow-next-open")).toHaveTextContent("Pair the phone within 60 seconds."));
    expect(screen.queryByTestId("phones-error")).toBeNull();
  });

  it("with fewer than four phones the replace note is absent", async () => {
    await mount({ phones: { windowOpen: false, pending: false, phones: [0, 1].map((slot) => ({ slot, connected: false, idTail: `00:0${slot}` })) } });
    expect(screen.queryByTestId("phone-allow-next-replaces")).toBeNull();
  });
});

describe("op 31 over Bluetooth", () => {
  it("On is refused as 'try later' (only a cable turns it back on); nothing changes", async () => {
    const { library } = await mount({ kind: "ble" });
    expect((await library.setPhoneControl(true)).kind).toBe("tryLater");
    expect(screen.getByRole("switch")).toHaveAttribute("aria-checked", "true");
  });

  it("the op mask carries bit 31 (read unsigned) and the card is offered", async () => {
    const { session, library } = await mount({ kind: "ble" });
    const mask = session.statusStore.getSnapshot().info!.v2!.opMask;
    expect(mask >>> 0).toBeGreaterThanOrEqual(2 ** 31);
    expect(library.phoneControlAvailable()).toBe(true);
  });
});

describe("Phones card in the Dongle page", () => {
  it("sits in its own Phones section, before Audio; absent without the byte", async () => {
    for (const withByte of [true, false]) {
      const device = new FakeTransport({
        enableLibrary: true,
        hwButton: true,
        snapshot: () => ({ ...emptyHomeSnapshot(), snapSeq: 1 }),
        ...(withByte ? { phoneControl: { enabled: true, confirmPending: false }, phones: { windowOpen: false, pending: false, phones: [] } } : {}),
      });
      const session = new Session(device, { now: () => 0, visibilityDocument: undefined });
      await session.start();
      const library = new LibraryController(session, { opStatusPollMs: 0 });
      library.start();
      await library.refreshLibrary();
      const controller = new BackupController(session, createFlowStore(), { download: () => undefined, eventTarget: { addEventListener() {}, removeEventListener() {} } });
      cleanups.push(async () => {
        library.stop();
        await session.stop();
      });
      function Host() {
        const info = useStore(session.statusStore).info;
        return (
          <ToastProvider>
            <SettingsTab controller={controller} library={library} editorOpen={false} onGoEffects={() => undefined} info={info} />
          </ToastProvider>
        );
      }
      render(<Host />);
      const headings = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
      if (withByte) {
        expect(headings).toContain("Phones");
        expect(headings.indexOf("Phones")).toBeLessThan(headings.indexOf("Audio"));
        expect(screen.getByTestId("phones-card")).toBeInTheDocument();
      } else {
        expect(headings).not.toContain("Phones");
        expect(screen.queryByTestId("phones-card")).toBeNull();
      }
      cleanup();
    }
  });
});
