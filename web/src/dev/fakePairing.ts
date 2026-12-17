// Dev-only (`import.meta.env.DEV`): `?fake=1&nosession=1&pair=<stage>` shows the pairing dialog in a stage, scripted, so each
// can be seen and screenshot without a dongle (bead pico-link-l838.22.13). Add `&dongle=screen` for a board with a screen
// (default: the button-only Pico 2 W). Stages: connecting phone ask waiting timeout declined cancelled cooldown full off
// dropped done. `done` plays ask -> waiting -> approved (the dialog goes).
import { createStore } from "../session/store";
import type { PairingController } from "../session/pairing";
import type { PairStage, PairView } from "../transport/approval";

export const PAIR_DEMOS = ["connecting", "phone", "ask", "waiting", "timeout", "declined", "cancelled", "cooldown", "full", "off", "dropped", "done"] as const;
export type PairDemo = (typeof PAIR_DEMOS)[number];

export function parsePairDemo(value: string | null): PairDemo | null {
  return (PAIR_DEMOS as readonly string[]).includes(value ?? "") ? (value as PairDemo) : null;
}

const HOLD_S = 30;

export class FakePairing implements PairingController {
  readonly view = createStore<PairView | null>(null);
  private timer: ReturnType<typeof setInterval> | undefined;
  private readonly demo: PairDemo;
  private readonly headless: boolean;

  constructor(demo: PairDemo, headless: boolean) {
    this.demo = demo;
    this.headless = headless;
    if (demo === "waiting") this.startWaiting(22);
    else this.show(demo === "timeout" ? "timedOut" : demo === "done" ? "ask" : (demo as PairStage));
  }

  ask(): void {
    this.startWaiting(HOLD_S);
  }

  cancel(): void {
    this.stop();
    this.show("cancelled");
  }

  close(): void {
    this.stop();
    this.view.set(null);
  }

  reconnect(): void {
    this.stop();
    this.show("ask");
  }

  private show(stage: PairStage, secondsLeft = 0): void {
    this.view.set({ stage, headless: this.headless, secondsLeft, cooldownS: stage === "cooldown" ? 47 : null });
  }

  private stop(): void {
    clearInterval(this.timer);
    this.timer = undefined;
  }

  private startWaiting(from: number): void {
    this.stop();
    let left = this.demo === "done" ? 3 : from;
    this.show("waiting", left);
    this.timer = setInterval(() => {
      left -= 1;
      if (left > 0) return this.show("waiting", left);
      this.stop();
      if (this.demo === "done") this.view.set(null);
      else this.show("timedOut");
    }, 1000);
  }
}
