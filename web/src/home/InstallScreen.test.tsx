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
    choose("pimoroni_plus2w");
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

  it("asks for a board only when unidentified, with no default; ESP32 note for the custom board", async () => {
    const { fake } = mount();
    expect(screen.queryByTestId("update-board")).toBeNull();
    await pick();
    expect(screen.queryByTestId("update-board")).toBeNull();
    fireEvent.click(screen.getByTestId("update-from-bootsel"));
    await screen.findByTestId("update-confirm");
    expect(screen.getByTestId("update-board")).toHaveValue("");
    expect(screen.getByTestId("update-confirm-install")).toBeDisabled();
    expect(screen.getByTestId("update-wrong-board-warning")).toHaveTextContent("unrecoverable");
    expect(screen.queryByTestId("update-esp32-note")).toBeNull();
    fireEvent.change(screen.getByTestId("update-board"), { target: { value: "pico_link_hw" } });
    expect(screen.getByTestId("update-esp32-note")).toHaveTextContent("ESP32");
    expect(fake.ops.some((o) => o.op === "erase")).toBe(false);
  });
});

function choose(board: string) {
  fireEvent.change(screen.getByTestId("update-board"), { target: { value: board } });
  fireEvent.click(screen.getByTestId("update-confirm-install"));
}

describe("latest release buttons", () => {
  const release = () => fakeRelease({ pimoroni_plus2w: patternUf2(4096), pico_link_hw: patternUf2(4096, false, "pico_link_hw") });

  it("blank board: one 'Install latest version' click, then a board choice, no file", async () => {
    const { fake } = mount({}, await release());
    const button = await screen.findByTestId("update-latest-bootsel");
    expect(button).toHaveTextContent("Install latest version (v0.2.0)");
    expect(screen.getByTestId("update-latest-running")).toHaveTextContent("Update a running Pico Link to latest version (v0.2.0)");
    fireEvent.click(button);
    await screen.findByTestId("update-confirm");
    choose("pimoroni_plus2w");
    await screen.findByTestId("update-done");
    expect(fake.rebooted).toBe(true);
  });

  it("identified custom board: one click, no dropdown, ESP32 note", async () => {
    const fake = new FakePicoboot();
    fake.installBoardName("pico_link_hw");
    const env = { runningDevice: () => running, requestBootsel: async () => {}, findBootrom: async () => bootrom, openPicoboot: async () => fake } as unknown as UpdateEnv;
    const controller = new UpdateController(env, { fetchFn: await release() });
    render(<UpdateCard controller={controller} supported installedVersion="v0.1.0" />);
    const button = await screen.findByTestId("update-latest");
    expect(button).toHaveTextContent("Update to latest version (v0.2.0)");
    expect(screen.getByTestId("update-installed")).toHaveTextContent("v0.1.0");
    expect(screen.queryByTestId("update-board")).toBeNull();
    fireEvent.click(button);
    await screen.findByTestId("update-done");
    expect(screen.queryByTestId("update-board")).toBeNull();
    expect(screen.getByTestId("update-esp32-note")).toBeInTheDocument();
  });

  it("no manifest: file picker only", async () => {
    const gone = vi.fn(async () => new Response("", { status: 404 })) as unknown as typeof fetch;
    mount({}, gone);
    await waitFor(() => expect(gone).toHaveBeenCalled());
    expect(screen.queryByTestId("update-latest-bootsel")).toBeNull();
    await pick();
  });
});
