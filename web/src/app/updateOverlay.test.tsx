import { describe, expect, it } from "vitest";
import { expectsDisconnect, UpdateController } from "../session/updateController";
import type { UpdateEnv, UpdateState } from "../session/updateController";
import { UPDATE_COPY } from "../pages/dongle/updateCopy";

const controller = (s: UpdateState): UpdateController => {
  const c = new UpdateController({} as UpdateEnv);
  c.state.set(s);
  return c;
};

const progress = { phase: "writing", done: 1, total: 2 } as const;
const during: UpdateState[] = [
  { kind: "downloading", version: "v1" },
  { kind: "restarting" },
  { kind: "needContinue" },
  { kind: "needConfirm", why: "board", boards: [] },
  { kind: "updating", progress },
  { kind: "done", board: "pico_link_hw" },
  { kind: "failed", message: "x", sector0Written: false, reason: "other", inBootsel: true, held: null },
  { kind: "idle", notice: "restarted", rebooting: true },
];

describe("unplugged overlay vs the updater", () => {
  it.each(during)("stays away in $kind", (s) => {
    expect(expectsDisconnect(s)).toBe(true);
  });

  it("shows for a real unplug when no update is under way", () => {
    expect(expectsDisconnect({ kind: "idle" })).toBe(false);
    expect(expectsDisconnect({ kind: "idle", error: "x" })).toBe(false);
  });

  it("keeps the outcome once the board returns, and stops suppressing the overlay", () => {
    const done = controller({ kind: "done", board: "pico_link_hw" });
    done.boardReturned();
    expect(done.state.getSnapshot()).toEqual({ kind: "idle", notice: UPDATE_COPY.updated });

    const restarted = controller({ kind: "idle", notice: "restarted", rebooting: true });
    restarted.boardReturned();
    expect(restarted.state.getSnapshot()).toEqual({ kind: "idle", notice: "restarted" });
  });

  it("keeps a file install's result once the board returns, without suppressing the overlay", () => {
    const done = controller({ kind: "done", board: "pico2_w", switched: true, file: true });
    done.boardReturned();
    done.boardReturned();
    const s = done.state.getSnapshot();
    expect(s).toEqual({ kind: "done", board: "pico2_w", switched: true, file: true, returned: true });
    expect(expectsDisconnect(s)).toBe(false);
  });

  it("drops stale prompts when the board returns, but not a running update", () => {
    const waiting = controller({ kind: "needContinue" });
    waiting.boardReturned();
    expect(waiting.state.getSnapshot()).toEqual({ kind: "idle" });

    const busy = controller({ kind: "updating", progress });
    busy.boardReturned();
    expect(busy.state.getSnapshot().kind).toBe("updating");
  });
});
