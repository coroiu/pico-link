import "@testing-library/jest-dom/vitest";
import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { INFO_FEATURE_ESP_UPDATER } from "../../proto/info";
import type { DeviceInfo } from "../../proto/info";
import { ControllerCard } from "./ControllerCard";
import { EspController } from "../../session/espController";
import type { EspEnv } from "../../session/espController";
import { parseApproved } from "../../update/esp/approved";
import { FakeEspRom } from "../../update/esp/fakeEspRom";
import { FakeUpdaterPipe } from "../../update/esp/fakeUpdaterPipe";
import { checkRelease, parseEsp32Entry } from "../../update/esp/manifest";
import { approvedText, makeApp, makeRelease } from "../../update/esp/testImages";
import { UpdaterLink } from "../../update/esp/updaterLink";

afterEach(cleanup);

async function controllerFor(installedVersion: string | null) {
  const { files, json } = await makeRelease();
  const entry = parseEsp32Entry(json)!;
  const segments = await checkRelease(entry, files);
  const rom = new FakeEspRom();
  if (installedVersion !== null) {
    for (const s of segments) rom.flash.set(s.data, s.offset);
    if (installedVersion !== entry.version) rom.flash.set(await makeApp(installedVersion), 0x10000);
  }
  const pipe = new FakeUpdaterPipe(rom);
  const dev = {} as USBDevice;
  let entered = false;
  const env: EspEnv = {
    runningDevice: () => dev,
    enterUpdater: async () => void (entered = true),
    findUpdater: async () => (entered ? dev : null),
    chooseUpdater: async () => dev,
    isUpdater: () => true,
    openUpdater: async () => ({ link: new UpdaterLink(pipe, { sleep: async () => {} }), close: async () => {} }),
    loadRelease: async () => segments,
    loadApproved: async () => parseApproved(await approvedText(segments)),
  };
  return new EspController(env, () => ({ entry, rpHciBaud: 3_000_000 }), { pollMs: 0, pollTries: 2 });
}

describe("ControllerCard", () => {
  it("runs the check and shows the installed version and verdict", async () => {
    render(<ControllerCard controller={await controllerFor("pl-ctrl 1.1.0 b3000000 sco1")} supported />);
    expect(screen.getByTestId("controller-card")).toHaveTextContent("Nothing is changed on the chip");
    fireEvent.click(screen.getByTestId("controller-check"));
    await waitFor(() => expect(screen.getByTestId("controller-result")).toBeInTheDocument());
    expect(screen.getByTestId("controller-installed")).toHaveTextContent("Installed controller: pl-ctrl 1.1.0 b3000000 sco1");
    expect(screen.getByTestId("controller-verdict")).toHaveAttribute("data-verdict", "current");
    expect(screen.getByTestId("controller-check")).toHaveTextContent("Check again");
  });

  it("shows an older controller as unknown (MD5 cannot read its version)", async () => {
    render(<ControllerCard controller={await controllerFor("pl-ctrl 1.0.0 b3000000 sco0")} supported />);
    fireEvent.click(screen.getByTestId("controller-check"));
    await waitFor(() => expect(screen.getByTestId("controller-verdict")).toHaveAttribute("data-verdict", "unknown"));
    expect(screen.getByTestId("controller-verdict")).toHaveTextContent("not the bundled");
  });

  it("shows a blank chip, and a failure as an alert", async () => {
    const blank = await controllerFor(null);
    render(<ControllerCard controller={blank} supported />);
    fireEvent.click(screen.getByTestId("controller-check"));
    await waitFor(() => expect(screen.getByTestId("controller-verdict")).toHaveAttribute("data-verdict", "empty"));
    cleanup();
    const broken = await controllerFor("pl-ctrl 1.1.0 b3000000 sco1");
    broken.state.set({ kind: "failed", message: "Could not check the controller: boom", rebooting: false });
    render(<ControllerCard controller={broken} supported />);
    expect(screen.getByTestId("controller-failed")).toHaveTextContent("boom");
  });

  it("offers Update controller after a check, asks first, then updates", async () => {
    render(<ControllerCard controller={await controllerFor(null)} supported />);
    expect(screen.queryByTestId("controller-update")).toBeNull();
    fireEvent.click(screen.getByTestId("controller-check"));
    await waitFor(() => expect(screen.getByTestId("controller-update")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("controller-update"));
    expect(screen.getByTestId("controller-update-confirm")).toHaveTextContent("Keep the board plugged in");
    fireEvent.click(screen.getByText("Cancel"));
    expect(screen.queryByTestId("controller-update-confirm")).toBeNull();
    fireEvent.click(screen.getByTestId("controller-update"));
    fireEvent.click(screen.getByTestId("controller-update-go"));
    await waitFor(() => expect(screen.getByTestId("controller-updated")).toBeInTheDocument());
  });

  it("offers no update for an up-to-date controller", async () => {
    render(<ControllerCard controller={await controllerFor("pl-ctrl 1.1.0 b3000000 sco1")} supported />);
    fireEvent.click(screen.getByTestId("controller-check"));
    await waitFor(() => expect(screen.getByTestId("controller-result")).toBeInTheDocument());
    expect(screen.queryByTestId("controller-update")).toBeNull();
  });

  it("offers Finish update for a board found in updater mode, hides Check, and finishes", async () => {
    const c = await controllerFor(null);
    c.state.set({ kind: "recovery" });
    render(<ControllerCard controller={c} supported />);
    expect(screen.getByTestId("controller-recovery")).toHaveTextContent("Bluetooth is not running");
    expect(screen.getByTestId("controller-recovery")).toHaveTextContent("hold B");
    expect(screen.queryByTestId("controller-check")).toBeNull();
    fireEvent.click(screen.getByTestId("controller-finish"));
    await waitFor(() => expect(screen.getByTestId("controller-updated")).toBeInTheDocument());
    expect(screen.queryByTestId("controller-recovery")).toBeNull();
  });

  it("offers no check without WebUSB, and links the esptool-js licence that ships in dist", () => {
    return controllerFor(null).then((c) => {
      render(<ControllerCard controller={c} supported={false} />);
      expect(screen.queryByTestId("controller-check")).toBeNull();
      expect(screen.getByTestId("controller-licence")).toHaveAttribute("href", expect.stringContaining("LICENSE.esptool-js"));
      // vite copies public/ into dist; it must be the notice that lives with the code.
      const src = readFileSync("src/update/esp/LICENSE.esptool-js", "utf8");
      const shipped = readFileSync("public/LICENSE.esptool-js", "utf8");
      expect(shipped).toBe(src);
    });
  });
});

const reportedInfo = (esp: DeviceInfo["esp"], features: number | undefined = INFO_FEATURE_ESP_UPDATER): DeviceInfo => ({
  infoVer: 8, importProto: 1, statusVer: 1, telemetryProto: 1, telemetryPageMask: 1, version: "v0.2.0", v2: undefined, features, esp,
});

describe("ControllerCard reported version (l9py.4)", () => {
  it("shows the reported version for state 2, sanitised", async () => {
    render(<ControllerCard controller={await controllerFor(null)} supported info={reportedInfo({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1\0garbage" })} />);
    expect(screen.getByTestId("controller-reported")).toHaveTextContent("Installed controller: pl-ctrl 1.1.0 b3000000 sco1");
    expect(screen.getByTestId("controller-reported")).not.toHaveTextContent("garbage");
  });

  it("shows nothing for old firmware, state 0 and a missing feature bit", async () => {
    const c = await controllerFor(null);
    for (const i of [null, reportedInfo(undefined), reportedInfo({ state: 0, version: "" }), reportedInfo({ state: 2, version: "pl-ctrl 1.1.0" }, 0)]) {
      render(<ControllerCard controller={c} supported info={i} />);
      expect(screen.queryByTestId("controller-reported")).toBeNull();
      cleanup();
    }
  });

  it("state 3 and unknown states show one not-reported line", async () => {
    const c = await controllerFor(null);
    for (const state of [3, 4, 9, 255]) {
      render(<ControllerCard controller={c} supported info={reportedInfo({ state, version: "" })} />);
      expect(screen.getByTestId("controller-reported")).toHaveAttribute("data-state", "unreported");
      expect(screen.getAllByTestId("controller-reported")).toHaveLength(1);
      cleanup();
    }
  });

  it("state 1 re-reads GET_INFO once after 2 s, then settles on not-reported", async () => {
    vi.useFakeTimers();
    try {
      const refresh = vi.fn(async () => {});
      const c = await controllerFor(null);
      const { rerender } = render(<ControllerCard controller={c} supported info={reportedInfo({ state: 1, version: "" })} refreshInfo={refresh} />);
      expect(screen.getByTestId("controller-reported")).toHaveAttribute("data-state", "pending");
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      expect(refresh).toHaveBeenCalledTimes(1);
      // Still 1 after the re-read: settle, never poll again.
      rerender(<ControllerCard controller={c} supported info={reportedInfo({ state: 1, version: "" })} refreshInfo={refresh} />);
      expect(screen.getByTestId("controller-reported")).toHaveAttribute("data-state", "unreported");
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10_000);
      });
      expect(refresh).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("state 1 then 2 after the re-read shows the version", async () => {
    vi.useFakeTimers();
    try {
      const c = await controllerFor(null);
      const refresh = vi.fn(async () => {});
      const { rerender } = render(<ControllerCard controller={c} supported info={reportedInfo({ state: 1, version: "" })} refreshInfo={refresh} />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      rerender(<ControllerCard controller={c} supported info={reportedInfo({ state: 2, version: "pl-ctrl 1.1.0 b3000000 sco1" })} refreshInfo={refresh} />);
      expect(screen.getByTestId("controller-reported")).toHaveTextContent("pl-ctrl 1.1.0 b3000000 sco1");
    } finally {
      vi.useRealTimers();
    }
  });
});
