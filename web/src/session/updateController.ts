// Firmware-update flow owner (bead pico-link-zj1c.1, design sec 8). Pure of
// WebUSB: every hardware touch goes through `UpdateEnv`, so tests drive it
// with `FakePicoboot`.
import { applyImage, assertImageMatchesSelection, UpdateError } from "../update/flash";
import type { UpdateProgress } from "../update/flash";
import { FlashGuard, GuardError } from "../update/guard";
import { PicobootClient } from "../update/picoboot";
import type { PicobootLink } from "../update/picoboot";
import type { BoardId } from "../update/binaryInfo";
import { BOARD_LABELS, fetchHostedImage, fetchManifest, ImageFetchError } from "../update/sources";
import type { FirmwareManifest } from "../update/sources";
import { parseUf2, Uf2Error } from "../update/uf2";
import type { Uf2Image } from "../update/uf2";
import { createStore } from "./store";
import type { Store } from "./store";

export interface UpdateEnv {
  /** The running Pico Link (for the iface-4 reset), if any. */
  runningDevice(): USBDevice | null;
  requestBootsel(device: USBDevice): Promise<void>;
  /** Chooser for a running Pico Link (no session needed); must be called straight from a click. */
  chooseRunning(): Promise<USBDevice>;
  /** Already-permitted bootrom device, no chooser. */
  findBootrom(): Promise<USBDevice | null>;
  /** Chooser; must be called straight from a click. */
  chooseBootrom(): Promise<USBDevice>;
  openPicoboot(device: USBDevice): Promise<PicobootLink>;
}

export type UpdateState =
  | { kind: "idle"; error?: string; notice?: string }
  | { kind: "ready"; name: string; image: Uf2Image; board: BoardId; error?: string }
  /** Fetching and checking the latest release; the board has not been touched. */
  | { kind: "downloading"; version: string }
  | { kind: "restarting" }
  /** Board is in update mode but the browser needs a click to grant access. */
  | { kind: "needContinue" }
  /** The board's current firmware could not be identified; the user must confirm. */
  | { kind: "needConfirm" }
  | { kind: "updating"; progress: UpdateProgress }
  | { kind: "done" }
  /** `held`: the image is kept so Resume can finish while the board sits in BOOTSEL. */
  | {
      kind: "failed";
      message: string;
      sector0Written: boolean;
      /** "board" = wrong file for this board: never offer Resume. */
      reason: "board" | "verify" | "image" | "other";
      /** The board is (probably) sitting in update mode: offer "Restart board without updating". */
      inBootsel: boolean;
      held: { name: string; image: Uf2Image; board: BoardId } | null;
    };

export interface UpdateOptions {
  /** Polls for the bootrom after the reset. Tests use tiny values. */
  bootromPollMs?: number;
  bootromPollTries?: number;
  /** For the manifest and image downloads. Tests inject it. */
  fetchFn?: typeof fetch;
}

export class UpdateController {
  readonly state: Store<UpdateState> = createStore<UpdateState>({ kind: "idle" });
  private held: { name: string; image: Uf2Image; board: BoardId } | null = null;
  private confirmUnknown = false;
  /** The hosted release, once `refreshLatest` has found one. */
  readonly latest: Store<FirmwareManifest | null> = createStore<FirmwareManifest | null>(null);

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

  async refreshLatest(): Promise<void> {
    this.latest.set(await fetchManifest(this.opts.fetchFn));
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

  // The three entry points. With `latest` (a board id) the hosted release is
  // downloaded and checked as part of the same click, always before the board
  // is rebooted or written; without it the chosen file ("ready") is used. Any
  // chooser opens BEFORE the download: it needs the click's user activation,
  // which a slow download would outlive.

  /** Connected board: reboot it into update mode, then continue. */
  async start(latest?: BoardId): Promise<void> {
    if (!latest && !(await this.checkHeld())) return;
    const dev = this.env.runningDevice();
    if (latest && !(await this.download(latest))) return;
    await this.rebootThenFlash(dev);
  }

  /** Installer without a session: the board is already in BOOTSEL (blank, factory-new or button held). */
  async startFromBootsel(latest?: BoardId): Promise<void> {
    if (!latest && !(await this.checkHeld())) return;
    let dev: USBDevice | null = await this.env.findBootrom();
    if (!dev) {
      try {
        dev = await this.env.chooseBootrom();
      } catch {
        return this.noBoard("No board was chosen. Is it in update mode?", latest);
      }
    }
    if (latest && !(await this.download(latest))) return;
    await this.flash(dev);
  }

  /** Installer without a session: choose a running Pico Link and restart it into update mode. */
  async startFromRunning(latest?: BoardId): Promise<void> {
    if (!latest && !(await this.checkHeld())) return;
    let dev: USBDevice;
    try {
      dev = await this.env.chooseRunning();
    } catch {
      return this.noBoard("No board was chosen. Is it plugged in? It shows up as Pico Link.", latest);
    }
    if (latest && !(await this.download(latest))) return;
    await this.rebootThenFlash(dev);
  }

  private noBoard(error: string, latest: BoardId | undefined): void {
    if (latest) this.state.set({ kind: "idle", error });
    else this.readyWithError(error);
  }

  /** Fetches, verifies and holds the latest image for `board`. False = stopped, state says why. */
  private async download(board: BoardId): Promise<boolean> {
    const img = this.latest.getSnapshot()?.boards[board];
    if (!img) return false;
    this.held = null;
    this.confirmUnknown = false;
    this.state.set({ kind: "downloading", version: img.version });
    try {
      const image = parseUf2(await fetchHostedImage(img, this.opts.fetchFn));
      await assertImageMatchesSelection(image, board);
      this.held = { name: `${BOARD_LABELS[board]} ${img.version}`, image, board };
      return true;
    } catch (e) {
      const why = e instanceof ImageFetchError || e instanceof Uf2Error || e instanceof UpdateError ? e.message : String(e);
      this.state.set({ kind: "idle", error: `${why} The board was not changed.` });
      return false;
    }
  }

  /** A wrong file must never even put the board into update mode. */
  private async checkHeld(): Promise<boolean> {
    if (!this.held) return false;
    this.confirmUnknown = false;
    try {
      await assertImageMatchesSelection(this.held.image, this.held.board);
    } catch (e) {
      this.readyWithError(e instanceof UpdateError ? e.message : String(e));
      return false;
    }
    return true;
  }

  private readyWithError(error: string): void {
    if (this.held) this.state.set({ kind: "ready", ...this.held, error });
  }

  private async rebootThenFlash(dev: USBDevice | null): Promise<void> {
    if (dev) {
      this.state.set({ kind: "restarting" });
      try {
        await this.env.requestBootsel(dev);
      } catch (e) {
        return this.fail(`Could not ask the board to restart into update mode: ${String(e)}`, false, "other", false);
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

  /** Click handler for "Install anyway" after `needConfirm`. */
  async confirmAndInstall(): Promise<void> {
    this.confirmUnknown = true;
    await this.continueInBootsel();
  }

  /** REBOOT2 normal, no erase/write: gets a board out of update mode. */
  async restartWithoutUpdating(): Promise<void> {
    let dev: USBDevice | null = await this.env.findBootrom();
    if (!dev) {
      try {
        dev = await this.env.chooseBootrom();
      } catch {
        return;
      }
    }
    let client: PicobootClient | null = null;
    try {
      client = new PicobootClient(await this.env.openPicoboot(dev), new FlashGuard());
      await client.begin();
      await client.rebootToFlash();
      this.held = null;
      this.state.set({ kind: "idle", notice: "The board was restarted without changes." });
    } catch (e) {
      this.fail(`Could not restart the board: ${String(e)}`, false, "other", true);
    } finally {
      await client?.close().catch(() => {});
    }
  }

  private async flash(device: USBDevice): Promise<void> {
    const held = this.held;
    if (!held) return;
    let client: PicobootClient | null = null;
    try {
      const link = await this.env.openPicoboot(device);
      client = new PicobootClient(link, new FlashGuard());
      this.state.set({ kind: "updating", progress: { phase: "preparing", done: 0, total: 1 } });
      await applyImage(client, held.image, held.board, (progress) => this.state.set({ kind: "updating", progress }), { confirmUnknownInstalled: this.confirmUnknown });
      this.state.set({ kind: "done" });
      this.held = null;
    } catch (e) {
      if (e instanceof UpdateError && e.kind === "confirm") {
        this.state.set({ kind: "needConfirm" });
        return;
      }
      const sector0 = e instanceof UpdateError ? e.sector0Written : false;
      const msg = e instanceof UpdateError || e instanceof GuardError ? e.message : `Update stopped: ${String(e)}`;
      const reason = e instanceof UpdateError && e.kind !== "confirm" ? e.kind : "other";
      this.fail(msg, sector0, reason, true);
    } finally {
      await client?.close().catch(() => {});
    }
  }

  private fail(message: string, sector0Written: boolean, reason: "board" | "verify" | "image" | "other", inBootsel: boolean): void {
    this.state.set({ kind: "failed", message, sector0Written, reason, inBootsel, held: reason === "board" ? null : this.held });
  }

  /** Resume after a failure while the board is still in update mode. */
  async resume(): Promise<void> {
    if (!this.held) return;
    // A verify failure happened after the board was identified; its sector 0 is now
    // erased or new, so re-identification would wrongly ask again.
    const s = this.state.getSnapshot();
    if (s.kind === "failed" && s.reason === "verify") this.confirmUnknown = true;
    await this.continueInBootsel();
  }
}
