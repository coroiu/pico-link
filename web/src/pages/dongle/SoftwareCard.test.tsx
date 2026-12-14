import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SoftwareCard, softwareView } from "./SoftwareCard";
import { IdentityCard } from "./IdentityCard";
import type { BoardContext } from "../../session/packageController";
import type { FirmwareManifest } from "../../update/sources";
import { SOFTWARE_COPY } from "./softwareCopy";

afterEach(cleanup);

const img = (version: string) => ({ file: "x.uf2", sha256: "0".repeat(64), size: 1, version }) as unknown as NonNullable<FirmwareManifest["boards"]["pico_link_hw"]>;
const manifest: FirmwareManifest = { release: "v0.2.0", boards: { pico_link_hw: img("v0.2.0"), pimoroni_plus2w: img("v0.2.0") } };
const custom = (version: string | undefined): BoardContext => ({ connected: true, espSupported: true, board: "custom", version });
const none: BoardContext = { connected: false, espSupported: false };

function show(ctx: BoardContext, m: FirmwareManifest | null, down = false, onOpen = vi.fn()) {
  render(
    <>
      <IdentityCard board={ctx.board ?? "unknown"} ctx={ctx} manifest={m} controllerDown={down} onOpen={onOpen} />
      <SoftwareCard ctx={ctx} manifest={m} controllerDown={down} />
    </>,
  );
  return onOpen;
}

describe("Identity and Software card states", () => {
  it("current: version, 'latest', and the chip is never called up to date", () => {
    show(custom("v0.2.0"), manifest);
    expect(screen.getByTestId("software-version")).toHaveTextContent("v0.2.0");
    expect(screen.getByTestId("software-status")).toHaveTextContent("latest");
    expect(screen.getByTestId("identity-status")).toHaveTextContent("Firmware is up to date");
    expect(screen.getByTestId("software-chip")).toHaveTextContent("version not read yet");
    expect(screen.getByTestId("software-chip")).not.toHaveTextContent(/up to date/i);
    expect(screen.getByTestId("open-wizard")).toHaveTextContent("Check Bluetooth chip");
  });

  it("update available: names the release and the button says Update", () => {
    const open = show(custom("v0.1.0"), manifest);
    expect(screen.getByTestId("software-status")).toHaveTextContent("v0.2.0 available");
    fireEvent.click(screen.getByTestId("open-wizard"));
    expect(screen.getByTestId("open-wizard")).toHaveTextContent("Update to v0.2.0...");
    expect(open).toHaveBeenCalledWith("settings");
  });

  it("chip unknown on an unreleased build: version unknown, chip not claimed", () => {
    show(custom("dev"), manifest);
    expect(screen.getByTestId("software-version")).toHaveTextContent("unknown (development or older firmware)");
    expect(screen.getByTestId("software-chip")).not.toHaveTextContent(/up to date/i);
  });

  it("controller down: warns and the button is Repair Bluetooth, opened as the banner entry", () => {
    const open = show(custom("v0.2.0"), manifest, true);
    expect(screen.getByTestId("software-chip")).toHaveTextContent("not responding");
    expect(screen.getByTestId("open-wizard")).toHaveTextContent("Repair Bluetooth");
    fireEvent.click(screen.getByTestId("open-wizard"));
    expect(open).toHaveBeenCalledWith("banner");
  });

  it("no session: not connected, nothing claimed, a plain check button", () => {
    show(none, manifest);
    expect(screen.getByTestId("software-version")).toHaveTextContent("not connected");
    expect(screen.queryByTestId("software-status")).toBeNull();
    expect(screen.getByTestId("software-chip")).toHaveTextContent("not known for this board");
    expect(screen.getByTestId("open-wizard")).toHaveTextContent("Check for updates");
  });

  it("Pimoroni: built-in radio line, no Bluetooth-chip check button", () => {
    show({ connected: true, espSupported: false, board: "other", version: "v0.2.0" }, manifest);
    expect(screen.getByTestId("software-board")).toHaveTextContent("Pimoroni");
    expect(screen.getByTestId("software-chip")).toHaveTextContent("built in");
    expect(screen.getByTestId("open-wizard")).toHaveTextContent("Check for updates");
  });

  it("release list not loaded: says so instead of 'latest'", () => {
    expect(softwareView(custom("v0.2.0"), null, false).status).toBe("latest release not loaded");
  });
});

describe("softwareView on a Pico 2 W", () => {
  it("names the board, claims no separate chip and compares against its own image", () => {
    const img = (version: string) => ({ file: "x.uf2", sha256: "0".repeat(64), size: 1, version });
    const manifest = { release: "v0.18.0", boards: { pico2_w: img("v0.18.0"), pico_link_hw: img("v0.99.0") } };
    const view = softwareView({ connected: true, espSupported: false, board: "pico2w", version: "v0.17.0" }, manifest, false);
    expect(view.board).toBe("Raspberry Pi Pico 2 W");
    expect(view.status).toContain("0.18.0");
    expect(view.status).not.toContain("0.99.0");
    expect(view.chip).toBe(SOFTWARE_COPY.chipBuiltIn);
  });
});
