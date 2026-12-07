// Firmware-update flow owner (bead pico-link-zj1c.1, design sec 8). Pure of
// WebUSB: every hardware touch goes through `UpdateEnv`, so tests drive it
// with `FakePicoboot`.
import { applyImage, UpdateError } from "../update/flash";
import type { UpdateProgress } from "../update/flash";
import { FlashGuard, GuardError } from "../update/guard";
import { PicobootClient } from "../update/picoboot";
import type { PicobootLink } from "../update/picoboot";
import type { BoardId } from "../update/binaryInfo";
import { fetchHostedImage, IMAGE_SOURCES, ImageFetchError } from "../update/sources";
import { parseUf2, Uf2Error } from "../update/uf2";
import type { Uf2Image } from "../update/uf2";
import { createStore } from "./store";
import type { Store } from "./store";

export interface UpdateEnv {
  /** The running Pico Link (for the iface-4 reset), if any. */
  runningDevice(): USBDevice | null;
  requestBootsel(device: USBDevice): Promise<void>;
  /** Already-permitted bootrom device, no chooser. */
  findBootrom(): Promise<USBDevice | null>;
  /** Chooser; must be called straight from a click. */
  chooseBootrom(): Promise<USBDevice>;
  openPicoboot(device: USBDevice): Promise<PicobootLink>;
}

export type UpdateState =
  | { kind: "idle"; error?: string }
  | { kind: "ready"; name: string; image: Uf2Image; board: BoardId; error?: string }
  | { kind: "restarting" }
  /** Board is in update mode but the browser needs a click to grant access. */
  | { kind: "needContinue" }
  | { kind: "updating"; progress: UpdateProgress }
  | { kind: "done" }
  /** `held`: the image is kept so Resume can finish while the board sits in BOOTSEL. */
  | { kind: "failed"; message: string; sector0Written: boolean; held: { name: string; image: Uf2Image; board: BoardId } | null };

export interface UpdateOptions {
  /** Polls for the bootrom after the reset. Tests use tiny values. */
  bootromPollMs?: number;
  bootromPollTries?: number;
}

export class UpdateController {
  readonly state: Store<UpdateState> = createStore<UpdateState>({ kind: "idle" });
  private held: { name: string; image: Uf2Image; board: BoardId } | null = null;

  private readonly env: UpdateEnv;
  private readonly opts: UpdateOptions;

  constructor(env: UpdateEnv, opts: UpdateOptions = {}) {
    this.env = env;
    this.opts = opts;
  }

  loadFile(name: string, bytes: Uint8Array, board: BoardId): void {
    try {
      const image = parseUf2(bytes);
      this.held = { name, image, board };
      this.state.set({ kind: "ready", name, image, board });
    } catch (e) {
      this.state.set({ kind: "idle", error: e instanceof Uf2Error ? e.message : String(e) });
    }
  }

  async loadHosted(board: BoardId): Promise<void> {
    try {
      const bytes = await fetchHostedImage(IMAGE_SOURCES[board]);
      this.loadFile(IMAGE_SOURCES[board].label, bytes, board);
    } catch (e) {
      this.state.set({ kind: "idle", error: e instanceof ImageFetchError ? e.message : String(e) });
    }
  }

  setBoard(board: BoardId): void {
    const s = this.state.getSnapshot();
    if (s.kind === "ready" && this.held) {
      this.held = { ...this.held, board };
      this.state.set({ ...s, board });
    }
  }

  reset(): void {
    this.held = null;
    this.state.set({ kind: "idle" });
  }

  /** Start from "ready": reboot the running board into update mode, then continue. */
  async start(): Promise<void> {
    if (!this.held) return;
    const dev = this.env.runningDevice();
    if (dev) {
      this.state.set({ kind: "restarting" });
      try {
        await this.env.requestBootsel(dev);
      } catch (e) {
        return this.fail(`Could not ask the board to restart into update mode: ${String(e)}`, false);
      }
      const tries = this.opts.bootromPollTries ?? 40;
      const ms = this.opts.bootromPollMs ?? 250;
      for (let i = 0; i < tries; i++) {
        const found = await this.env.findBootrom();
        if (found) return this.flash(found);
        await new Promise((r) => setTimeout(r, ms));
      }
    }
    this.state.set({ kind: "needContinue" });
  }

  /** Click handler for "Continue" (needs a user gesture for the chooser). */
  async continueInBootsel(): Promise<void> {
    let dev: USBDevice | null = await this.env.findBootrom();
    if (!dev) {
      try {
        dev = await this.env.chooseBootrom();
      } catch {
        return; // chooser cancelled: stay where we are
      }
    }
    await this.flash(dev);
  }

  private async flash(device: USBDevice): Promise<void> {
    const held = this.held;
    if (!held) return;
    let client: PicobootClient | null = null;
    try {
      const link = await this.env.openPicoboot(device);
      client = new PicobootClient(link, new FlashGuard());
      this.state.set({ kind: "updating", progress: { phase: "preparing", done: 0, total: 1 } });
      await applyImage(client, held.image, held.board, (progress) => this.state.set({ kind: "updating", progress }));
      this.state.set({ kind: "done" });
      this.held = null;
    } catch (e) {
      const sector0 = e instanceof UpdateError ? e.sector0Written : false;
      const msg = e instanceof UpdateError || e instanceof GuardError ? e.message : `Update stopped: ${String(e)}`;
      this.fail(msg, sector0);
    } finally {
      await client?.close().catch(() => {});
    }
  }

  private fail(message: string, sector0Written: boolean): void {
    this.state.set({ kind: "failed", message, sector0Written, held: this.held });
  }

  /** Resume after a failure while the board is still in update mode. */
  async resume(): Promise<void> {
    if (!this.held) return;
    await this.continueInBootsel();
  }
}
