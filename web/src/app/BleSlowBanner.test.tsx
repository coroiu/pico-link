import { act, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { createStore } from "../session/store";
import type { Session } from "../session/session";
import { BleSlowBanner, useLinkSlowed } from "./BleSlowBanner";
import { FakeTransport } from "../transport/fake";
import { Shell } from "./Shell";
import { emptyHomeSnapshot } from "../proto/telemetry";

const COPY = "The page is slower while music plays.";

function Probe({ session }: { session: Session | null }) {
  return useLinkSlowed(session) ? <BleSlowBanner /> : null;
}
const sessionOf = (t: FakeTransport) => ({ transport: t }) as unknown as Session;

describe("BleSlowBanner", () => {
  it("is a status with the final copy", () => {
    render(<BleSlowBanner />);
    const el = screen.getByRole("status");
    expect(el).toHaveTextContent(COPY);
    expect(el.querySelector("button")).toBeNull(); // not dismissible
  });

  it("follows the Bluetooth session's slowed store", () => {
    const t = new FakeTransport({ kind: "ble" });
    render(<Probe session={sessionOf(t)} />);
    expect(screen.queryByTestId("ble-slow-banner")).toBeNull();
    act(() => t.setSlowedForAudio(true));
    expect(screen.getByTestId("ble-slow-banner")).toBeInTheDocument();
    act(() => t.setSlowedForAudio(false));
    expect(screen.queryByTestId("ble-slow-banner")).toBeNull();
  });

  it("never shows on a cable session, even if a store existed", () => {
    const t = new FakeTransport({ kind: "usb", slowedForAudio: true });
    expect(t.slowedForAudio).toBeUndefined();
    render(<Probe session={sessionOf(t)} />);
    expect(screen.queryByTestId("ble-slow-banner")).toBeNull();
    const none = createStore(0);
    expect(none.getSnapshot()).toBe(0);
  });

  it("is the first thing inside main, and not on the bare gate", () => {
    const props = { unplugged: false, page: "home" as const, overlaid: false, locked: false, onNavigate: () => {}, board: "unknown" as const, version: undefined, led: "off" as never, attention: false, text: emptyHomeSnapshot(), controllerDown: false };
    const { unmount } = render(
      <Shell {...props} bare={false} bleSlowed>
        <p>page</p>
      </Shell>,
    );
    const main = document.getElementById("main")!;
    expect(main.firstElementChild).toBe(screen.getByTestId("ble-slow-banner"));
    unmount();
    render(
      <Shell {...props} bare bleSlowed>
        <p>page</p>
      </Shell>,
    );
    expect(screen.queryByTestId("ble-slow-banner")).toBeNull();
  });
});
