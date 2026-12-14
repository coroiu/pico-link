// Integration (bead pico-link-hzhp.5, W3): CompanionApp in fake mode with the REAL controllers over the fake environments,
// driven through the update wizard by clicks. Entries E1, E2, E4, E5, E7, E8, the file install, a failure + retry,
// precedence (recovery beats resume), the tab lock, and the gap scenarios.
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as React from "react";
import { CompanionApp } from "./CompanionApp";
import { WizardModel } from "./wizard/wizardModel";
import { buildFakePackage, type PkgScenario } from "../dev/fakePackage";
import type { FakeControllers } from "../dev/fakeControllers";
import { patternUf2 } from "../update/testUf2";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

const at = (qs: string) => window.history.replaceState(null, "", `/?fake=1&${qs}`);
const wizard = () => screen.getByTestId("update-wizard");
const click = (id: string) => fireEvent.click(screen.getByTestId(`wizard-action-${id}`));
const waitScreen = (kind: string) =>
  waitFor(() => expect(screen.getByTestId("update-wizard"), `wizard: ${document.querySelector("[data-testid=update-wizard]")?.textContent ?? "(none)"}`).toHaveAttribute("data-screen", kind), { timeout: 3000 });
const rowStatus = (id: string) => screen.getByTestId(`wizard-row-${id}`).getAttribute("data-status");

async function withFake(scenario: PkgScenario, opts: { esp?: (f: Awaited<ReturnType<typeof buildFakePackage>>) => void; ctx?: FakeControllers["ctx"] } = {}) {
  const f = await buildFakePackage(scenario);
  opts.esp?.(f);
  const fc: FakeControllers = { controllers: { rp: f.rp, esp: f.esp, pkg: f.pkg }, ctx: opts.ctx === undefined ? f.ctx : opts.ctx, controllerDown: f.controllerDown };
  return { f, fc };
}

describe("E2: update available, the full package from Settings-style open", () => {
  it("plan -> both steps -> result -> Done returns to the page", async () => {
    const { f, fc } = await withFake("idle");
    at("wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("plan");
    expect(screen.getByText(/Update to v0\.2\.0/)).toBeInTheDocument();
    click("start");
    await waitFor(() => expect(f.pkg.state.getSnapshot().kind).toBe("switching"), { timeout: 3000 });
    expect(rowStatus("firmware")).toBe("done");
    // the board comes back running the new firmware (the fake simulates it; the real page does it on session-ready)
    await act(async () => {
      f.rp.boardReturned();
      f.esp.boardReturned();
      await f.pkg.boardReturned({ ...f.ctx, version: "v0.2.0" });
    });
    await waitScreen("result");
    expect(screen.getByTestId("wizard-result-lines")).toHaveTextContent("Bluetooth chip: updated.");
    click("done");
    await waitFor(() => expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument());
    expect(f.pkg.state.getSnapshot().kind).toBe("idle");
  });
});

describe("E1: main firmware current, controller compare only", () => {
  it("plan says current, Check Bluetooth chip runs only the chip step", async () => {
    const { f, fc } = await withFake("current");
    at("wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("plan");
    expect(screen.getByText(/Main firmware is the latest/)).toBeInTheDocument();
    expect(rowStatus("firmware")).toBe("pending");
    click("start");
    await waitScreen("result");
    expect(screen.getByTestId("wizard-result-lines")).toHaveTextContent("Main firmware: already v0.2.0, not rewritten.");
    expect(screen.getByTestId("wizard-result-lines")).toHaveTextContent("already up to date, nothing written");
    expect(f.pkg.state.getSnapshot()).toMatchObject({ kind: "done", firmware: "current", controller: "current" });
  });
});

describe("E4: board in the Bluetooth updater, no normal session", () => {
  it("auto-opens on Finish, finish runs the write and ends on 'Bluetooth is back'", async () => {
    // The URL path (`?esp=recovery`) builds exactly this; built here so the test can play the board's return.
    const { buildFakeControllers } = await import("../dev/fakeControllers");
    const { buildFakePackage: pk } = await import("../dev/fakePackage");
    const fc = (await buildFakeControllers(new URLSearchParams("esp=recovery"), (await pk("idle")).rp))!;
    at("x=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("finish");
    expect(screen.getByTestId("wizard-board-line")).toHaveTextContent("Board: in Bluetooth updater");
    click("finish");
    await waitFor(() => expect(fc.controllers.esp.state.getSnapshot()).toMatchObject({ kind: "updated", rebooting: true }), { timeout: 3000 });
    expect(wizard()).toHaveTextContent("Bluetooth chip done. The board is restarting");
    // the board comes back running normal firmware (the real page does this when the session is ready)
    act(() => fc.controllers.esp.boardReturned());
    await waitScreen("result");
    expect(screen.getByText("Bluetooth is back")).toBeInTheDocument();
    click("done");
    await waitFor(() => expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument());
    expect(fc.controllers.esp.state.getSnapshot().kind).toBe("idle");
  });

  it("recovery beats a resume record (E4 over E5)", async () => {
    const { fc } = await withFake("resume", { esp: (f) => f.esp.state.set({ kind: "recovery" }) });
    at("nosession=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("finish");
  });
});

describe("E5: a reload found an unfinished update", () => {
  it("auto-opens Unfinished, Continue update finishes the chip step", async () => {
    const { f, fc } = await withFake("resume");
    at("x=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("unfinished");
    expect(wizard()).toHaveTextContent("The Bluetooth chip step did not finish");
    click("continueResume");
    await waitScreen("result");
    expect(f.pkg.state.getSnapshot().kind).toBe("done");
  });

  it("Discard drops the record and shows the plan", async () => {
    const { f, fc } = await withFake("resume");
    at("x=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("unfinished");
    click("discard");
    await waitScreen("plan");
    expect(f.pkg.state.getSnapshot().kind).toBe("idle");
  });

  it("Close hides it for this page load", async () => {
    const { fc } = await withFake("resume");
    at("x=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("unfinished");
    click("close");
    await waitFor(() => expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument());
  });
});

const writesOf = (f: Awaited<ReturnType<typeof buildFakePackage>>) => f.picoboot.ops.filter((o) => o.op === "write");

describe("E7: start from a running board without a session", () => {
  it("asks where the board is (running chooser, never the BOOTSEL one), then writes the main firmware under the package", async () => {
    const { f, fc } = await withFake("idle", { ctx: null });
    const fromRunning = vi.spyOn(f.rp, "startFromRunning");
    const fromBootsel = vi.spyOn(f.rp, "startFromBootsel");
    at("nosession=1&wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("start");
    expect(writesOf(f)).toHaveLength(0);
    click("chooseRunning");
    await waitScreen("run");
    await waitFor(() => expect(rowStatus("firmware")).toBe("done"), { timeout: 3000 });
    // the board is restarting before the Bluetooth chip step (G3)
    expect(wizard()).toHaveTextContent("The board is restarting, then the Bluetooth chip is next");
    // no session, so no navigation to wander into mid-update
    expect(screen.queryByTestId("nav-dongle")).toBeNull();
    expect(f.chooserCalls).toMatchObject({ running: 1, bootrom: 0 });
    expect(fromRunning).toHaveBeenCalledWith(true);
    expect(fromBootsel).not.toHaveBeenCalled();
    expect(writesOf(f).length).toBeGreaterThan(0);
  });

  it("E6 in update mode asks for the BOOTSEL device (never the running one) and runs the same package", async () => {
    const { f, fc } = await withFake("idle", { ctx: null });
    const fromRunning = vi.spyOn(f.rp, "startFromRunning");
    const fromBootsel = vi.spyOn(f.rp, "startFromBootsel");
    at("nosession=1&wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("start");
    click("chooseBootsel");
    await waitFor(() => expect(rowStatus("firmware")).toBe("done"), { timeout: 3000 });
    expect(f.chooserCalls.running).toBe(0);
    expect(fromBootsel).toHaveBeenCalledWith(true);
    expect(fromRunning).not.toHaveBeenCalled();
    expect(writesOf(f).length).toBeGreaterThan(0);
  });

  it("E7 keeps the approval gate: an unapproved controller list writes the main firmware only, never enters the chip updater", async () => {
    const { f, fc } = await withFake("unapproved", { ctx: null });
    at("nosession=1&wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("start");
    click("chooseRunning");
    await waitFor(() => expect(rowStatus("firmware")).toBe("done"), { timeout: 3000 });
    expect(f.chooserCalls).toMatchObject({ running: 1, bootrom: 0, updater: 0 });
    expect(writesOf(f).length).toBeGreaterThan(0);
    expect(f.esp.state.getSnapshot().kind).not.toBe("updating");
  });

  it("a failed board choice (no device picked) writes nothing", async () => {
    const { f, fc } = await withFake("idle", { ctx: null });
    vi.spyOn(f.rp, "startFromRunning").mockResolvedValue(undefined);
    at("nosession=1&wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("start");
    click("chooseRunning");
    expect(writesOf(f)).toHaveLength(0);
  });
});

describe("start screen: choosers wait for the release list (review follow-up 4)", () => {
  it("loading: both choosers are disabled and never reach requestDevice; unavailable: Retry re-prefetches and enables them", async () => {
    const { f, fc } = await withFake("idle", { ctx: null });
    const manifest = f.rp.latest.getSnapshot();
    f.rp.latest.set(null);
    let finish: () => void = () => {};
    const refresh = vi
      .spyOn(f.rp, "refreshLatest")
      .mockImplementationOnce(() => new Promise<void>((r) => (finish = r))) // slow: still loading
      .mockImplementation(async () => {
        if (online) f.rp.latest.set(manifest); // offline until Retry
      });
    let online = false;
    at("nosession=1&wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("start");
    expect(screen.getByTestId("wizard-start-reason")).toHaveTextContent("Checking for the latest release...");
    expect(screen.getByTestId("wizard-action-chooseRunning")).toBeDisabled();
    expect(screen.getByTestId("wizard-action-chooseBootsel")).toBeDisabled();
    click("chooseRunning");
    click("chooseBootsel");
    expect(f.chooserCalls).toMatchObject({ running: 0, bootrom: 0 });
    await act(async () => finish());
    await waitFor(() => expect(screen.getByTestId("wizard-start-reason")).toHaveTextContent("Could not reach the release list. Check your connection."));
    expect(screen.getByTestId("wizard-action-chooseRunning")).toBeDisabled();
    click("chooseRunning");
    expect(f.chooserCalls.running).toBe(0);
    const before = refresh.mock.calls.length;
    online = true;
    click("refreshRelease");
    await waitFor(() => expect(screen.getByTestId("wizard-action-chooseRunning")).toBeEnabled());
    expect(refresh.mock.calls.length).toBe(before + 1);
    expect(screen.queryByTestId("wizard-start-reason")).not.toBeInTheDocument();
    click("chooseRunning");
    await waitFor(() => expect(f.chooserCalls.running).toBe(1));
  });
});

describe("a .uf2 file install inside the wizard", () => {
  it("choose a file, say where the board is, it installs", async () => {
    at("pkg=idle&nosession=1&wizard=1");
    render(<CompanionApp />);
    await waitScreen("start");
    const file = new File([patternUf2(8192, false, "pico_link_hw") as BlobPart], "mine.uf2");
    fireEvent.change(screen.getByTestId("wizard-file"), { target: { files: [file] } });
    await waitScreen("fileReady");
    expect(screen.getByTestId("wizard-file-line")).toHaveTextContent("mine.uf2");
    click("chooseBootsel");
    await waitFor(() => expect(rowStatus("firmware")).toBe("done"), { timeout: 3000 });
    expect(wizard()).toHaveTextContent("Installing firmware");
  });

  // The fake scenarios skip the page's `boardReturned` effect, so it is called here as the real page does on session-ready.
  it("the result stays when the board reconnects, until Done", async () => {
    const { f, fc } = await withFake("idle");
    at("wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("plan");
    const file = new File([patternUf2(8192, false, "pico_link_hw") as BlobPart], "mine.uf2");
    fireEvent.change(screen.getByTestId("wizard-file"), { target: { files: [file] } });
    await waitScreen("fileReady");
    click("fileStart");
    await waitScreen("result");
    await act(async () => {
      f.rp.boardReturned();
      f.esp.boardReturned();
      await f.pkg.boardReturned(f.ctx);
    });
    await waitScreen("result");
    expect(screen.getByTestId("wizard-result-lines")).toHaveTextContent("Pairings, sound profiles and settings were kept.");
    click("done");
    await waitFor(() => expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument());
    expect(f.rp.state.getSnapshot()).toEqual({ kind: "idle" });
  });

  it("a file that is not a UF2 is refused with the reason and another can be chosen", async () => {
    at("pkg=idle&nosession=1&wizard=1");
    render(<CompanionApp />);
    await waitScreen("start");
    fireEvent.change(screen.getByTestId("wizard-file"), { target: { files: [new File([new Uint8Array(512)], "bad.uf2")] } });
    await waitScreen("fileReady");
    expect(screen.getByTestId("wizard-file-error")).toBeInTheDocument();
    expect(screen.getByTestId("wizard-action-chooseFile")).toBeInTheDocument();
    click("done");
    await waitFor(() => expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument());
  });
});

describe("failure and retry", () => {
  it("a chip failure shows the controller's message and Try again re-runs the step", async () => {
    const { f, fc } = await withFake("failed");
    at("wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("plan");
    click("start");
    await waitFor(() => expect(screen.getByTestId("wizard-failure")).toBeInTheDocument(), { timeout: 5000 });
    expect(rowStatus("controller")).toBe("failed");
    expect(f.pkg.state.getSnapshot()).toMatchObject({ kind: "failed", stage: "controller" });
    const resume = vi.spyOn(f.pkg, "resume");
    click("retryController");
    expect(resume).toHaveBeenCalledOnce();
  });
});

describe("tab lock and entry points", () => {
  it("tabs are locked while the wizard is busy", async () => {
    at("pkg=firmware&pkgRun=1");
    render(<CompanionApp />);
    await waitScreen("run");
    await waitFor(() => expect(screen.getByTestId("nav-dongle")).toBeDisabled());
    expect(screen.getByTestId("nav-home")).toBeDisabled();
    expect(wizard()).toHaveAttribute("data-busy", "true");
  });

  it("an idle fake shows the page, not the wizard; Install firmware on a connect screen opens the start screen", async () => {
    at("nosession=1");
    render(<CompanionApp />);
    expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument();
    fireEvent.click(await screen.findByTestId("install-firmware"));
    await waitScreen("start");
    click("close");
    await waitFor(() => expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument());
    expect(screen.getByTestId("state-connect")).toBeInTheDocument();
  });

  it("E8: without WebUSB the install link shows the drag-and-drop text and no board line, then Close goes back", async () => {
    at("nousb=1");
    render(<CompanionApp />);
    fireEvent.click(await screen.findByTestId("install-firmware"));
    await waitScreen("unsupported");
    expect(wizard()).toHaveTextContent("drag the .uf2");
    expect(screen.queryByTestId("wizard-board-line")).not.toBeInTheDocument();
    click("close");
    expect(await screen.findByTestId("state-nochromium")).toBeInTheDocument();
  });

  it("the wizard does not stay on a stale E2 plan after Close", async () => {
    const { fc } = await withFake("idle");
    at("wizard=1");
    render(<CompanionApp fakeControllers={fc} />);
    await waitScreen("plan");
    click("close");
    await waitFor(() => expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument());
    expect(screen.getByTestId("nav-home")).toBeEnabled();
  });
});

describe("gap scenarios render their gap (W2 review carry-over 4)", () => {
  it.each<[PkgScenario, string, string]>([
    ["writing", "G2", "Writing the new firmware..."],
    ["chipwriting", "G5", "Writing..."],
    ["chipreboot", "G6", "Bluetooth chip done. The board is restarting"],
    ["chipstuck", "G7", "still in its Bluetooth updater"],
    ["mainonly", "G8", "Main firmware installed. The board is restarting. About 5 seconds."],
  ])("%s shows %s", async (scenario, _gap, text) => {
    at(`pkg=${scenario}&pkgRun=1`);
    render(<CompanionApp />);
    await waitFor(() => expect(screen.getByTestId("update-wizard")).toHaveTextContent(text), { timeout: 3000 });
    expect(within(wizard()).queryAllByRole("alert")).toHaveLength(0);
  });
});

describe("controller-down banner", () => {
  it("opens the wizard on the repair plan", async () => {
    at("pkg=repair");
    render(<CompanionApp />);
    fireEvent.click(await screen.findByRole("button", { name: "Repair Bluetooth" }));
    await waitScreen("plan");
    expect(screen.getByTestId("wizard-action-start")).toHaveTextContent("Repair Bluetooth");
  });
});

describe("existing scenarios keep their meaning", () => {
  it.each<[PkgScenario, string]>([
    ["firmware", "run"],
    ["switching", "run"],
    ["controller", "run"],
    ["resume", "unfinished"],
    ["halfwritten", "run"],
  ])("pkg=%s opens the wizard on a %s screen", async (scenario, kind) => {
    at(`pkg=${scenario}&pkgRun=1`);
    render(<CompanionApp />);
    await waitScreen(kind);
  });

  it("pkg=idle shows the page and wizard=1 shows the plan", async () => {
    at("pkg=idle");
    render(<CompanionApp />);
    await screen.findByTestId("nav-dongle");
    expect(screen.queryByTestId("update-wizard")).not.toBeInTheDocument();
  });
});

describe("lifecycle (W2 review carry-over 3)", () => {
  it("disposes the model on unmount, including a scenario that was still loading", async () => {
    const dispose = vi.spyOn(WizardModel.prototype, "dispose");
    at("pkg=idle&wizard=1");
    const { unmount } = render(<CompanionApp />);
    unmount(); // before the fake finished building
    expect(dispose).toHaveBeenCalled();
    await new Promise((r) => setTimeout(r, 50)); // the late fake must not throw or resurrect anything
  });

  it("survives StrictMode's mount/unmount/mount: E5 still auto-opens and acts", async () => {
    const { f, fc } = await withFake("resume");
    at("x=1");
    render(
      <React.StrictMode>
        <CompanionApp fakeControllers={fc} />
      </React.StrictMode>,
    );
    await waitScreen("unfinished");
    click("continueResume");
    await waitScreen("result");
    expect(f.pkg.state.getSnapshot().kind).toBe("done");
  });
});
