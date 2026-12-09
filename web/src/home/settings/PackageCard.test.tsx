import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { PackageCard } from "./PackageCard";
import type { BoardContext } from "../../session/packageController";
import { buildFakePackage, type PkgScenario } from "../../dev/fakePackage";

afterEach(cleanup);

async function shown(scenario: PkgScenario) {
  const f = await buildFakePackage(scenario);
  const ctx = scenario === "resume" ? f.ctx : { ...f.ctx, version: "v0.1.0" };
  render(<PackageCard controller={f.pkg} ctx={ctx} release="v0.2.0" supported />);
  return f;
}

describe("PackageCard", () => {
  it("offers one button, states the plan, and runs both steps", async () => {
    const f = await shown("done");
    expect(screen.getByTestId("package-plan")).toHaveTextContent("Step 1: the main firmware");
    fireEvent.click(screen.getByTestId("package-start"));
    await waitFor(() => expect(screen.getByTestId("package-switching")).toBeInTheDocument());
    expect(screen.getByTestId("package-switching")).toHaveTextContent("Step 1 of 2");
    // the board comes back
    f.rp.boardReturned();
    f.esp.boardReturned();
    await f.pkg.boardReturned({ ...f.ctx, version: "v0.2.0" });
    await waitFor(() => expect(screen.getByTestId("package-done")).toBeInTheDocument());
    expect(screen.getByTestId("package-controller-outcome")).toHaveAttribute("data-outcome", "updated");
  });

  it("says honestly when the controller image is not offered", async () => {
    await shown("unapproved");
    fireEvent.click(screen.getByTestId("package-start"));
    await waitFor(() => expect(screen.getByTestId("package-done")).toBeInTheDocument());
    expect(screen.getByTestId("package-controller-outcome")).toHaveAttribute("data-outcome", "not-offered");
    expect(screen.getByTestId("package-controller-outcome")).toHaveTextContent("not offered");
  });

  it("a board with no Bluetooth chip is told only the main firmware is updated", async () => {
    await shown("pimoroni");
    expect(screen.getByTestId("package-plan")).toHaveTextContent("only the main firmware");
    fireEvent.click(screen.getByTestId("package-start"));
    await waitFor(() => expect(screen.getByTestId("package-done")).toBeInTheDocument());
    expect(screen.getByTestId("package-controller-outcome")).toHaveAttribute("data-outcome", "no-updater");
  });

  it("old firmware, board unknown: does not claim there is no Bluetooth chip", async () => {
    const f = await buildFakePackage("done");
    const ctx: BoardContext = { connected: true, espSupported: false, board: "unknown", version: "v0.1.0" };
    render(<PackageCard controller={f.pkg} ctx={ctx} release="v0.2.0" supported />);
    const t = screen.getByTestId("package-plan");
    expect(t).toHaveTextContent("This firmware cannot update the Bluetooth chip. If your board has one, update the main firmware first");
    expect(t).not.toHaveTextContent("no separate Bluetooth chip");
  });

  it("old firmware, custom board known: says so and promises the controller step", async () => {
    const f = await buildFakePackage("done");
    const ctx: BoardContext = { connected: true, espSupported: false, board: "custom", version: "v0.9.0" };
    render(<PackageCard controller={f.pkg} ctx={ctx} release="v0.2.0" supported />);
    const t = screen.getByTestId("package-plan");
    expect(t).toHaveTextContent("too old to update it");
    expect(t).not.toHaveTextContent("no separate Bluetooth chip");
  });

  it("offers Continue update after a reload", async () => {
    await shown("resume");
    expect(screen.getByTestId("package-resume")).toHaveTextContent("Bluetooth controller step did not finish");
    fireEvent.click(screen.getByTestId("package-resume-go"));
    await waitFor(() => expect(screen.getByTestId("package-done")).toBeInTheDocument());
  });
});
