import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConnectScreens } from "./ConnectScreens";
import { HomeApp } from "./HomeApp";
import { InstallScreen } from "./InstallScreen";
import { UpdateController } from "../session/updateController";
import type { UpdateEnv } from "../session/updateController";
import { FakePicoboot } from "../update/fakePicoboot";
import { patternUf2 } from "../update/testUf2";
import { fakeRelease } from "../update/testRelease";
import { UpdateCard } from "./settings/UpdateCard";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("Install firmware entry", () => {
  it.each([{ kind: "nochromium" }, { kind: "connect", note: "" }, { kind: "busy" }, { kind: "oldfw" }] as const)("is on the $kind screen", (s) => {
    const onInstall = vi.fn();
    render(<ConnectScreens screen={s} onConnect={() => {}} onInstall={onInstall} />);
    fireEvent.click(screen.getByTestId("install-firmware"));
    expect(onInstall).toHaveBeenCalledOnce();
  });

  it("opens the installer without WebUSB (manual instructions) and goes back", () => {
    render(<HomeApp />);
    fireEvent.click(screen.getByTestId("install-firmware"));
    expect(screen.getByTestId("update-unsupported")).toHaveTextContent("drag the .uf2");
    fireEvent.click(screen.getByTestId("install-back"));
    expect(screen.getByTestId("state-nochromium")).toBeInTheDocument();
  });

  it("opens the installer from the connect screen with no device", () => {
    vi.stubGlobal("navigator", { usb: { getDevices: async () => [], addEventListener() {}, removeEventListener() {} } });
    render(<HomeApp />);
    fireEvent.click(screen.getByTestId("install-firmware"));
    expect(screen.getByTestId("update-card")).toHaveTextContent("Install firmware");
    expect(screen.getByTestId("update-bootsel-help")).toHaveTextContent("hold the BOOTSEL button while plugging it in");
    expect(screen.getByTestId("update-bootsel-help")).toHaveTextContent("hold the encoder knob while plugging it in");
  });
});

const bootrom = {} as USBDevice;
const running = {} as USBDevice;
const cancelled = async (): Promise<USBDevice> => {
  throw new DOMException("none", "NotFoundError");
};

function mount(over: Partial<UpdateEnv> = {}, fetchFn?: typeof fetch) {
  const fake = new FakePicoboot(); // blank flash
  const env: UpdateEnv = {
    runningDevice: () => null,
    requestBootsel: vi.fn(async () => {}),
    chooseRunning: vi.fn(async () => running),
    findBootrom: async () => null,
    chooseBootrom: vi.fn(async () => bootrom),
    openPicoboot: async () => fake,
    ...over,
  };
  const controller = new UpdateController(env, { bootromPollMs: 1, bootromPollTries: 2, fetchFn });
  render(<InstallScreen controller={controller} supported onBack={() => {}} />);
  return { fake, env, controller };
}

async function pick(image = patternUf2(4096)) {
  const file = new File([], "fw.uf2");
  Object.defineProperty(file, "arrayBuffer", { value: async () => image.slice().buffer });
  fireEvent.change(screen.getByTestId("update-file"), { target: { files: [file] } });
  await screen.findByTestId("update-from-bootsel");
}

describe("InstallScreen entry states", () => {
  it("blank board in BOOTSEL: chooser, confirm, install, no running-firmware step", async () => {
    const { fake, env } = mount();
    await pick();
    fireEvent.click(screen.getByTestId("update-from-bootsel"));
    await screen.findByTestId("update-confirm");
    expect(fake.ops.some((o) => o.op === "erase")).toBe(false);
    expect(env.chooseBootrom).toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("update-confirm-install"));
    await screen.findByTestId("update-done");
    expect(fake.rebooted).toBe(true);
    expect(env.chooseRunning).not.toHaveBeenCalled();
    expect(env.requestBootsel).not.toHaveBeenCalled();
  });

  it("running Pico Link: chooses it, sends the reset, then asks to Continue", async () => {
    const { env } = mount();
    await pick();
    fireEvent.click(screen.getByTestId("update-from-running"));
    await screen.findByTestId("update-continue");
    expect(env.requestBootsel).toHaveBeenCalledWith(running);
    fireEvent.click(screen.getByTestId("update-continue"));
    await screen.findByTestId("update-confirm");
  });

  it("running Pico Link with the bootrom already permitted continues by itself", async () => {
    const { env } = mount({ findBootrom: async () => bootrom });
    await pick();
    fireEvent.click(screen.getByTestId("update-from-running"));
    await screen.findByTestId("update-confirm");
    expect(env.chooseBootrom).not.toHaveBeenCalled();
  });

  it.each(["update-from-bootsel", "update-from-running"])("%s: cancelled chooser keeps the file", async (button) => {
    const { env } = mount({ chooseBootrom: cancelled, chooseRunning: cancelled });
    await pick();
    fireEvent.click(screen.getByTestId(button));
    expect(await screen.findByTestId("update-error")).toHaveTextContent("No board was chosen");
    expect(screen.getByTestId("update-file-line")).toBeInTheDocument();
    expect(env.requestBootsel).not.toHaveBeenCalled();
  });

  it.each(["update-from-bootsel", "update-from-running"])("%s: a file for another board touches nothing", async (button) => {
    const { env } = mount();
    await pick(patternUf2(4096, false, "pico_link_hw"));
    fireEvent.click(screen.getByTestId(button));
    expect(await screen.findByTestId("update-error")).toHaveTextContent("different board");
    expect(env.chooseBootrom).not.toHaveBeenCalled();
    expect(env.chooseRunning).not.toHaveBeenCalled();
  });

  it("says the ESP32 is not updated only when the custom board is selected", async () => {
    mount();
    expect(screen.queryByTestId("update-esp32-note")).toBeNull();
    fireEvent.change(screen.getByTestId("update-board"), { target: { value: "pico_link_hw" } });
    await waitFor(() => expect(screen.getByTestId("update-esp32-note")).toHaveTextContent("ESP32"));
  });
});

describe("latest release buttons", () => {
  it("blank board: one 'Install latest version' click, confirm kept, no file", async () => {
    const { fake } = mount({}, await fakeRelease(patternUf2(4096)));
    const button = await screen.findByTestId("update-latest-bootsel");
    expect(button).toHaveTextContent("Install latest version (v0.2.0)");
    expect(screen.getByTestId("update-latest-running")).toHaveTextContent("Update a running Pico Link to latest version (v0.2.0)");
    fireEvent.click(button);
    await screen.findByTestId("update-confirm");
    fireEvent.click(screen.getByTestId("update-confirm-install"));
    await screen.findByTestId("update-done");
    expect(fake.rebooted).toBe(true);
  });

  it("connected board shows installed and latest versions; no entry for the other board", async () => {
    const env = {} as UpdateEnv;
    const controller = new UpdateController(env, { fetchFn: await fakeRelease(patternUf2(4096)) });
    render(<UpdateCard controller={controller} supported installedVersion="v0.1.0" />);
    expect(await screen.findByTestId("update-latest")).toHaveTextContent("Update to latest version (v0.2.0)");
    expect(screen.getByTestId("update-installed")).toHaveTextContent("v0.1.0");
    fireEvent.change(screen.getByTestId("update-board"), { target: { value: "pico_link_hw" } });
    expect(screen.queryByTestId("update-latest")).toBeNull();
    expect(screen.getByTestId("update-file")).toBeInTheDocument();
  });

  it("no manifest: file picker only", async () => {
    const gone = vi.fn(async () => new Response("", { status: 404 })) as unknown as typeof fetch;
    mount({}, gone);
    await waitFor(() => expect(gone).toHaveBeenCalled());
    expect(screen.queryByTestId("update-latest-bootsel")).toBeNull();
    await pick();
  });
});
