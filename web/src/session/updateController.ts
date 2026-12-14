// Firmware-update flow owner (bead pico-link-zj1c.1, design sec 8). Pure of
// WebUSB: every hardware touch goes through `UpdateEnv`, so tests drive it
// with `FakePicoboot`.
import { applyPicked, assertImageMatchesSelection, ChipMismatchError, identifyImageBoard, prepareImage, UpdateError } from "../update/flash";
import type { UpdateProgress } from "../update/flash";
import { UPDATE_COPY } from "../pages/dongle/updateCopy";
import { FlashGuard, GuardError } from "../update/guard";
import { PicobootClient } from "../update/picoboot";
import type { PicobootLink } from "../update/picoboot";
import type { BoardId } from "../update/binaryInfo";
import { maySwitch } from "../update/chip";
import type { ChipPackage } from "../update/chip";
import { BOARD_LABELS, fetchHostedImage, fetchManifest, ImageFetchError } from "../update/sources";
import type { FirmwareManifest, HostedImage } from "../update/sources";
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

/**
 * What is about to be written. Which board it is for is decided by the
 * installed image once the board is in update mode, never by a default.
 */
export type Held =
  /** `imageBoard` is the board the file itself names; null = none we know. */
  | { source: "file"; name: string; image: Uf2Image; imageBoard: BoardId | null }
  /** Every board's image from the release, already downloaded and checked. */
  | { source: "latest"; name: string; images: Partial<Record<BoardId, Uf2Image>>; rejected: Partial<Record<BoardId, string>> };

export type UpdateState =
  /** `rebooting`: the board was just told to restart and has not come back yet. */
  | { kind: "idle"; error?: string; notice?: string; rebooting?: boolean }
  | { kind: "ready"; name: string; image: Uf2Image; error?: string }
  /** Fetching and checking the latest release; the board has not been touched. */
  | { kind: "downloading"; version: string }
  | { kind: "restarting" }
  /** Board is in update mode but the browser needs a click to grant access. */
  | { kind: "needContinue" }
  /**
   * The user must say which board it is: the installed firmware could not be
   * identified (`board`), or the chosen file names no known board (`file`).
   */
  | { kind: "needConfirm"; why: "board" | "file"; boards: BoardId[]; chip?: ChipPackage }
  /**
   * A Pico 2 W is about to get `keep`, firmware for another board. `canSwitch`: the Pico 2 W image is at hand.
   * `chose`: the user brought that firmware (file or board pick), it is not what the board already runs.
   */
  | { kind: "needChip"; keep: BoardId; canSwitch: boolean; chose: boolean }
  /** `board` is set once the board has been identified or chosen. */
  | { kind: "updating"; progress: UpdateProgress; board?: BoardId }
  /**
   * `switched`: the Pico 2 W build replaced another one or the reverse, so pairings do not carry over.
   * `file`: installed from a chosen .uf2, so this state is the result the user reads. `returned`: the board is back.
   */
  | { kind: "done"; board: BoardId; switched?: true; file?: true; returned?: true }
  /** `held`: the image is kept so Resume can finish while the board sits in BOOTSEL. */
  | {
      kind: "failed";
      message: string;
      sector0Written: boolean;
      /** "board" = wrong file for this board: never offer Resume. */
      reason: "board" | "verify" | "image" | "other";
      /** The board is (probably) sitting in update mode: offer "Restart board without updating". */
      inBootsel: boolean;
      held: Held | null;
    };

/**
 * True while the board dropping off the bus is part of the flow, or the card
 * holds a next step or outcome the user must be able to see and click: the
 * "unplugged" overlay must stay out of the way.
 */
export function expectsDisconnect(s: UpdateState): boolean {
  if (s.kind === "idle") return s.rebooting === true;
  if (s.kind === "done") return !s.returned;
  return s.kind !== "ready";
}

export interface UpdateOptions {
  /** Polls for the bootrom after the reset. Tests use tiny values. */
  bootromPollMs?: number;
  bootromPollTries?: number;
  /** For the manifest and image downloads. Tests inject it. */
  fetchFn?: typeof fetch;
}

export class UpdateController {
  readonly state: Store<UpdateState> = createStore<UpdateState>({ kind: "idle" });
  private held: Held | null = null;
  /**
   * The user's answer for an unidentified board, or, once an erase has started,
   * the board being written: sector 0 is gone, so this is all that still knows
   * it. Never overrides an identified one.
   */
  private chosen: BoardId | null = null;
  /** The user's answer to `needChip`. */
  private chipChoice: BoardId | null = null;
  /** What was on the board when first read; kept because a failed write leaves nothing to read on Resume. */
  private replaced: BoardId | null = null;
  /** The board of the last write attempt. */
  private target: BoardId | null = null;
  /** The hosted release, once `refreshLatest` has found one. */
  readonly latest: Store<FirmwareManifest | null> = createStore<FirmwareManifest | null>(null);

  private readonly env: UpdateEnv;
  private readonly opts: UpdateOptions;

  constructor(env: UpdateEnv, opts: UpdateOptions = {}) {
    this.env = env;
    this.opts = opts;
  }

  loadFile(name: string, bytes: Uint8Array): void {
    try {
      const image = parseUf2(bytes);
      this.hold({ source: "file", name, image, imageBoard: null });
      this.state.set({ kind: "ready", name, image });
    } catch (e) {
      this.state.set({ kind: "idle", error: e instanceof Uf2Error ? e.message : String(e) });
    }
  }

  private hold(held: Held | null): void {
    this.held = held;
    this.chosen = null;
    this.chipChoice = null;
    this.replaced = null;
    this.target = null;
  }

  async refreshLatest(): Promise<void> {
    this.latest.set(await fetchManifest(this.opts.fetchFn));
  }

  reset(): void {
    this.hold(null);
    this.state.set({ kind: "idle" });
  }

  /**
   * A session with the running board is ready again: it is no longer in update
   * mode, so pending prompts are stale and the expected disconnect is over.
   */
  boardReturned(): void {
    const s = this.state.getSnapshot();
    if (s.kind === "needContinue" || s.kind === "needConfirm" || s.kind === "needChip" || s.kind === "failed") this.reset();
    else if (s.kind === "done") {
      this.hold(null);
      // A file install has no package result, so its own stays until dismissed.
      this.state.set(s.file ? { ...s, returned: true } : { kind: "idle", notice: UPDATE_COPY.updated });
    } else if (s.kind === "idle" && s.rebooting) this.state.set({ kind: "idle", notice: s.notice });
  }

  // The three entry points. With `latest` the hosted release (every board's
  // image) is downloaded and checked as part of the same click, always before
  // the board is rebooted or written; without it the chosen file ("ready") is
  // used. Any chooser opens BEFORE the download: it needs the click's user
  // activation, which a slow download would outlive.

  /** Connected board: reboot it into update mode, then continue. */
  async start(latest = false): Promise<void> {
    if (!latest && !(await this.useFile())) return;
    const dev = this.env.runningDevice();
    if (latest && !(await this.download())) return;
    await this.rebootThenFlash(dev);
  }

  /** Installer without a session: the board is already in BOOTSEL (blank, factory-new or button held). */
  async startFromBootsel(latest = false): Promise<void> {
    if (!latest && !(await this.useFile())) return;
    let dev: USBDevice | null = await this.env.findBootrom();
    if (!dev) {
      try {
        dev = await this.env.chooseBootrom();
      } catch {
        return this.noBoard("No board was chosen. Is it in update mode?", latest);
      }
    }
    if (latest && !(await this.download())) return;
    await this.flash(dev);
  }

  /** Installer without a session: choose a running Pico Link and restart it into update mode. */
  async startFromRunning(latest = false): Promise<void> {
    if (!latest && !(await this.useFile())) return;
    let dev: USBDevice;
    try {
      dev = await this.env.chooseRunning();
    } catch {
      return this.noBoard("No board was chosen. Is it plugged in? It shows up as Pico Link.", latest);
    }
    if (latest && !(await this.download())) return;
    await this.rebootThenFlash(dev);
  }

  /** A fresh attempt with the chosen file: forget any earlier board answer. */
  private async useFile(): Promise<boolean> {
    const held = this.held;
    if (held?.source !== "file") return false;
    this.hold({ ...held, imageBoard: (await identifyImageBoard(held.image)).board });
    return true;
  }

  private noBoard(error: string, latest: boolean): void {
    if (latest) this.state.set({ kind: "idle", error });
    else if (this.held?.source === "file") this.state.set({ kind: "ready", name: this.held.name, image: this.held.image, error });
  }

  /** Fetches, verifies and holds every image in the release. False = stopped, state says why. */
  private async download(): Promise<boolean> {
    const manifest = this.latest.getSnapshot();
    const entries = Object.entries(manifest?.boards ?? {}) as Array<[BoardId, HostedImage]>;
    if (!manifest || entries.length === 0) return false;
    this.hold(null);
    this.state.set({ kind: "downloading", version: manifest.release });
    try {
      const images: Partial<Record<BoardId, Uf2Image>> = {};
      const rejected: Partial<Record<BoardId, string>> = {};
      for (const [board, hosted] of entries) {
        const image = parseUf2(await fetchHostedImage(hosted, this.opts.fetchFn));
        prepareImage(image);
        try {
          await assertImageMatchesSelection(image, board);
        } catch (e) {
          // One mislabelled entry must not block the other boards; it is only ever refused for ITS board (see pick).
          if (e instanceof UpdateError && e.kind === "board") {
            rejected[board] = `The release's image for ${BOARD_LABELS[board]} is wrong: ${e.message}`;
            continue;
          }
          throw e;
        }
        images[board] = image;
      }
      const first = Object.values(rejected)[0];
      if (Object.keys(images).length === 0 && first) throw new UpdateError(first, "board", false);
      this.hold({ source: "latest", name: manifest.release, images, rejected });
      return true;
    } catch (e) {
      const why = e instanceof ImageFetchError || e instanceof Uf2Error || e instanceof UpdateError ? e.message : String(e);
      this.state.set({ kind: "idle", error: `${why} The board was not changed.` });
      return false;
    }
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
  async confirmAndInstall(board: BoardId): Promise<void> {
    this.chosen = board;
    // This answer is newer than any chip pick, which must not override it.
    this.chipChoice = null;
    await this.continueInBootsel();
  }

  /** The user's answer to `needChip`; `applyPicked` checks it against the board again. */
  async chooseChip(board: BoardId): Promise<void> {
    this.chipChoice = board;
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
      this.hold(null);
      this.state.set({ kind: "idle", notice: "The board was restarted without changes.", rebooting: true });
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
    let board: BoardId | undefined;
    let unidentified = false;
    let chip: ChipPackage | null = null;
    try {
      const link = await this.env.openPicoboot(device);
      client = new PicobootClient(link, new FlashGuard());
      this.state.set({ kind: "updating", progress: { phase: "preparing", done: 0, total: 1 } });
      await applyPicked(
        client,
        (installed, pkg) => {
          unidentified = installed === null;
          chip = pkg;
          this.replaced ??= installed;
          const picked = this.pick(held, installed, pkg);
          board = this.target = picked.board;
          return picked;
        },
        (progress) => {
          // Reported before the first erase: from here any retry reuses this board.
          if (progress.phase === "erasing") this.chosen = this.target;
          this.state.set({ kind: "updating", progress, board });
        },
        { confirmUnknownInstalled: this.chosen !== null, chipChoice: this.chipChoice ?? undefined },
      );
      const written = this.target as BoardId;
      // The two builds keep pairings at different flash addresses (see `PERSIST_STORE_4MB_START`).
      const switched = this.replaced !== null && this.replaced !== written && (this.replaced === "pico2_w" || written === "pico2_w");
      this.state.set({ kind: "done", board: written, ...(switched ? { switched } : {}), ...(held.source === "file" ? { file: true as const } : {}) });
      this.hold(null);
    } catch (e) {
      if (e instanceof UpdateError && e.kind === "confirm") {
        const boards = held.source === "latest" ? held.images : BOARD_LABELS;
        this.state.set({ kind: "needConfirm", why: unidentified ? "board" : "file", boards: Object.keys(boards) as BoardId[], ...(chip ? { chip } : {}) });
        return;
      }
      if (e instanceof ChipMismatchError) {
        this.state.set(this.chipPrompt(held, e));
        return;
      }
      const sector0 = e instanceof UpdateError ? e.sector0Written : false;
      const msg = e instanceof UpdateError || e instanceof GuardError ? e.message : `Update stopped: ${String(e)}`;
      const reason = e instanceof UpdateError && e.kind !== "confirm" && e.kind !== "chip" ? e.kind : "other";
      this.fail(msg, sector0, reason, true);
    } finally {
      await client?.close().catch(() => {});
    }
  }

  private chipPrompt(held: Held, e: ChipMismatchError): UpdateState {
    return {
      kind: "needChip",
      keep: e.board,
      canSwitch: held.source === "latest" && held.images.pico2_w !== undefined,
      chose: held.source === "file" || e.installed !== e.board,
    };
  }

  private pick(held: Held, installed: BoardId | null, chip: ChipPackage | null): { image: Uf2Image; board: BoardId } {
    // A file that names no board needs the user's word even on an identified
    // one; `applyPicked` then refuses an answer that contradicts the board.
    let board = held.source === "file" && !held.imageBoard ? this.chosen : (installed ?? this.chosen);
    // Where one build may replace another, the file's own board wins over the one on (or said to be) the board.
    const file = held.source === "file" ? held.imageBoard : null;
    if (file && board && maySwitch(board, file, chip)) board = file;
    if (this.chipChoice) board = this.chipChoice;
    if (!board) throw new UpdateError("The board could not be identified.", "confirm", false);
    const image = held.source === "file" ? held.image : held.images[board];
    if (!image && held.source === "latest" && held.rejected[board]) throw new UpdateError(`${held.rejected[board]}`, "board", false);
    if (!image) throw new UpdateError(`The latest release has no image for this board (${BOARD_LABELS[board]}).`, "board", false);
    return { image, board };
  }

  private fail(message: string, sector0Written: boolean, reason: "board" | "verify" | "image" | "other", inBootsel: boolean): void {
    this.state.set({ kind: "failed", message, sector0Written, reason, inBootsel, held: reason === "board" ? null : this.held });
  }

  /** Resume after a failure while the board is still in update mode. */
  async resume(): Promise<void> {
    if (!this.held) return;
    await this.continueInBootsel();
  }
}
