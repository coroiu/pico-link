import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createStore } from "../session/store";
import type { PairingController } from "../session/pairing";
import type { PairStage, PairView } from "../transport/approval";
import { PairingDialog } from "./PairingDialog";

afterEach(cleanup);

function controller(view: PairView | null) {
  const c = { view: createStore<PairView | null>(view), ask: vi.fn(), cancel: vi.fn(), close: vi.fn(), reconnect: vi.fn() } satisfies PairingController;
  return c;
}
const v = (stage: PairStage, o: Partial<PairView> = {}): PairView => ({ stage, headless: true, secondsLeft: 0, cooldownS: null, ...o });

describe("PairingDialog", () => {
  it("renders nothing without a stage", () => {
    render(<PairingDialog controller={controller(null)} />);
    expect(screen.queryByTestId("pairing-dialog")).toBeNull();
  });

  it.each([
    ["connecting", {}, "Connecting to the dongle", null, "Close"],
    ["phone", {}, "Pair on your phone", null, "Close"],
    ["ask", {}, "The dongle has to give this phone access", "Ask to pair", "Close"],
    ["waiting", { secondsLeft: 21 }, "Waiting for the dongle", null, "Cancel"],
    ["declined", {}, "The dongle did not give this phone access", "Ask again", "Close"],
    ["timedOut", {}, "Time ran out", "Ask again", "Close"],
    ["cancelled", {}, "Request cancelled", "Ask again", "Close"],
    ["cooldown", { cooldownS: 30 }, "The dongle isn't taking new phones right now", null, "Close"],
    ["full", {}, "The dongle is full", null, "Close"],
    ["off", {}, "Phone control is off", null, "Close"],
    ["dropped", {}, "The dongle closed the connection", "Connect again", "Close"],
  ] as const)("stage %s: title and buttons", (stage, o, title, primary, secondary) => {
    render(<PairingDialog controller={controller(v(stage, o))} />);
    expect(screen.getByTestId("pairing-title")).toHaveTextContent(title);
    if (primary) expect(screen.getByTestId("pairing-primary")).toHaveTextContent(primary);
    else expect(screen.queryByTestId("pairing-primary")).toBeNull();
    expect(screen.getByTestId("pairing-secondary")).toHaveTextContent(secondary);
  });

  it("says exactly what to press: the button on a headless dongle, Allow on a screen", () => {
    const { rerender } = render(<PairingDialog controller={controller(v("waiting", { secondsLeft: 12 }))} />);
    expect(screen.getByTestId("pairing-body")).toHaveTextContent("Press the button on the dongle now.");
    expect(screen.getByTestId("pairing-countdown")).toHaveTextContent("12 seconds left.");
    rerender(<PairingDialog controller={controller(v("waiting", { headless: false, secondsLeft: 1 }))} />);
    expect(screen.getByTestId("pairing-body")).toHaveTextContent("Choose Allow on the dongle's screen now.");
    expect(screen.getByTestId("pairing-countdown")).toHaveTextContent("1 second left.");
  });

  it("ask: the body names the press for the board", () => {
    render(<PairingDialog controller={controller(v("ask"))} />);
    expect(screen.getByTestId("pairing-body")).toHaveTextContent("Tap Ask to pair, then press the button on the dongle.");
    cleanup();
    render(<PairingDialog controller={controller(v("ask", { headless: false }))} />);
    expect(screen.getByTestId("pairing-body")).toHaveTextContent("Tap Ask to pair, then choose Allow on the dongle's screen.");
  });

  it("cooldown: live seconds when the dongle says, generic when not", () => {
    render(<PairingDialog controller={controller(v("cooldown", { cooldownS: 47 }))} />);
    expect(screen.getByTestId("pairing-body")).toHaveTextContent("You can ask again in 47 seconds.");
    cleanup();
    render(<PairingDialog controller={controller(v("cooldown"))} />);
    expect(screen.getByTestId("pairing-body")).toHaveTextContent("Wait at least a minute, then ask again.");
  });

  it("the buttons call the controller", () => {
    const c = controller(v("ask"));
    render(<PairingDialog controller={c} />);
    fireEvent.click(screen.getByTestId("pairing-primary"));
    expect(c.ask).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByTestId("pairing-secondary"));
    expect(c.close).toHaveBeenCalledOnce();
    act(() => c.view.set(v("waiting", { secondsLeft: 5 })));
    fireEvent.click(screen.getByTestId("pairing-secondary"));
    expect(c.cancel).toHaveBeenCalledOnce();
    act(() => c.view.set(v("dropped")));
    fireEvent.click(screen.getByTestId("pairing-primary"));
    expect(c.reconnect).toHaveBeenCalledOnce();
  });

  it("goes away when the stage clears (approved)", () => {
    const c = controller(v("waiting", { secondsLeft: 3 }));
    render(<PairingDialog controller={c} />);
    act(() => c.view.set(null));
    expect(screen.queryByTestId("pairing-dialog")).toBeNull();
  });
});
