import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { UpdateWizard } from "./UpdateWizard";
import type { WizardView } from "./wizardTypes";

const BASE: WizardView = {
  screen: { kind: "plan", variant: "update", title: "Update to v0.10.0", body: "Body." },
  boardLine: { text: "Board: connected", tone: "ink" },
  rows: [{ id: "firmware", status: "pending", label: "Main firmware" }],
  phase: null, progress: null, failure: null, confirm: null,
  actions: [{ id: "start", label: "Update now", role: "primary" }, { id: "close", label: "Close", role: "tertiary" }],
  busy: false, writing: false, closable: true,
};

describe("UpdateWizard (dumb)", () => {
  it("renders nothing for a hidden view", () => {
    const { container } = render(<UpdateWizard view={{ ...BASE, screen: { kind: "hidden" } }} dispatch={vi.fn()} />);
    expect(container.firstChild).toBeNull();
  });

  it("shows the changelog collapsed, newest first, as plain text", () => {
    const changelog = [
      { version: "0.18.0", date: "2026-12-14", sections: [{ title: "Added", items: ["Big <b>thing</b>"] }] },
      { version: "0.17.2", sections: [{ title: "Fixed", items: ["Small thing"] }] },
    ];
    render(<UpdateWizard view={{ ...BASE, screen: { kind: "plan", variant: "update", title: "T", body: "B", changelog } }} dispatch={vi.fn()} />);
    const d = screen.getByTestId("wizard-changelog") as HTMLDetailsElement;
    expect(d.open).toBe(false);
    expect(d.textContent).toContain("What's new");
    expect(d.textContent).toContain("2 changes");
    expect(screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent)).toEqual(["v0.18.0 2026-12-14", "v0.17.2"]);
    expect(d.querySelector("b")).toBeNull();
    expect(d.textContent).toContain("Big <b>thing</b>");
  });

  it("renders no changelog when the plan has none", () => {
    render(<UpdateWizard view={BASE} dispatch={vi.fn()} />);
    expect(screen.queryByTestId("wizard-changelog")).toBeNull();
  });

  it("clicks go through dispatch by action id and the primary action takes focus", () => {
    const dispatch = vi.fn();
    render(<UpdateWizard view={BASE} dispatch={dispatch} />);
    expect(document.activeElement).toBe(screen.getByTestId("wizard-action-start"));
    fireEvent.click(screen.getByTestId("wizard-action-start"));
    fireEvent.click(screen.getByTestId("wizard-action-close"));
    expect(dispatch.mock.calls).toEqual([["start", undefined], ["close", undefined]]);
  });

  it("the board-confirm choice rides as confirmBoard's argument and gates the button", () => {
    const dispatch = vi.fn();
    const view: WizardView = {
      ...BASE, busy: true,
      screen: { kind: "run", title: "Updating", gap: null },
      rows: [{ id: "firmware", status: "needsYou", label: "Main firmware" }],
      phase: { text: "Choose your board." }, confirm: { why: "board", boards: ["pico_link_hw", "pimoroni_plus2w"] },
      actions: [{ id: "confirmBoard", label: "Install anyway", role: "primary" }],
    };
    render(<UpdateWizard view={view} dispatch={dispatch} />);
    const go = screen.getByTestId("wizard-action-confirmBoard") as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText("Pimoroni Pico Plus 2 W"));
    expect(go.disabled).toBe(false);
    fireEvent.click(go);
    expect(dispatch).toHaveBeenCalledWith("confirmBoard", "pimoroni_plus2w");
  });

  it("exposes phase in a polite live region, a determinate progressbar, and failures as an alert", () => {
    const view: WizardView = {
      ...BASE, busy: true, writing: true, actions: [],
      screen: { kind: "run", title: "Updating", gap: "G2" },
      rows: [{ id: "firmware", status: "failed", label: "Main firmware" }],
      phase: { text: "Writing the new firmware..." }, progress: { kind: "determinate", percent: 42 },
      failure: { message: "boom", boardState: "The board was not changed." },
    };
    render(<UpdateWizard view={view} dispatch={vi.fn()} />);
    expect(screen.getByTestId("wizard-live").getAttribute("aria-live")).toBe("polite");
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("42");
    expect(screen.getByRole("alert").textContent).toContain("boom");
  });
});
