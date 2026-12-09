import { Button } from "../../components/ui/button";
import type { BoardContext } from "../../session/packageController";
import type { FirmwareManifest } from "../../update/sources";
import { vv } from "../update/wizardCopy";
import { updateAvailable } from "../update/wizardView";
import { SOFTWARE_COPY as C } from "./softwareCopy";

const known = (v: string | undefined): v is string => v !== undefined && v.trim() !== "" && v.trim() !== "dev";

export interface SoftwareView {
  version: string;
  status: string;
  update: boolean;
  board: string;
  /** Absent on a board with no separate Bluetooth chip row to show (never a claim that it is current). */
  chip: string;
  button: string;
  repair: boolean;
}

/** Pure: what the card says for a board context, the release list and the controller-down flag. */
export function softwareView(ctx: BoardContext, manifest: FirmwareManifest | null, controllerDown: boolean): SoftwareView {
  const update = updateAvailable(ctx, manifest);
  const target = manifest ? (ctx.board === "other" ? manifest.boards.pimoroni_plus2w?.version : manifest.boards.pico_link_hw?.version) : undefined;
  const release = target ?? undefined;
  const version = !ctx.connected ? C.notConnected : known(ctx.version) ? vv(ctx.version.trim()) : C.firmwareUnknown;
  const status = update && release ? C.available(vv(release)) : !ctx.connected ? "" : !release ? C.releaseUnknown : known(ctx.version) && vv(ctx.version.trim()) === vv(release) ? C.latest : "";
  const board = ctx.board === "custom" || ctx.espSupported ? C.board.custom : ctx.board === "other" ? C.board.other : C.board.unknown;
  const custom = ctx.espSupported || ctx.board === "custom";
  const chip = controllerDown ? C.chipDown : custom ? C.chipUnchecked : ctx.board === "other" ? C.chipBuiltIn : C.chipUnknown;
  const button = controllerDown ? C.btnRepair : update && release ? C.btnUpdate(vv(release)) : custom ? C.btnCheck : C.btnCheckUpdates;
  return { version, status, update, board, chip, button, repair: controllerDown };
}

/** The one Software card (UX doc sec 6): versions, an honest chip line, one button that opens the update wizard. */
export function SoftwareCard({ ctx, manifest, controllerDown, onOpen }: { ctx: BoardContext; manifest: FirmwareManifest | null; controllerDown: boolean; onOpen: (from: "settings" | "banner") => void }) {
  const v = softwareView(ctx, manifest, controllerDown);
  return (
    <section className="rounded-md border border-border bg-card p-4" data-testid="software-card" aria-labelledby="software-card-title">
      <h3 id="software-card-title" className="mb-2 text-base font-semibold">
        {C.title}
      </h3>
      <dl className="mb-3 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-sm">
        <dt className="text-muted-foreground">{C.mainFirmware}</dt>
        <dd data-testid="software-version">
          {v.version}
          {v.status ? <span className={v.update ? "ml-2 text-accent" : "ml-2 text-muted-foreground"} data-testid="software-status">{v.status}</span> : null}
        </dd>
        <dt className="text-muted-foreground">{C.boardLabel}</dt>
        <dd data-testid="software-board">{v.board}</dd>
        <dt className="text-muted-foreground">{C.chip}</dt>
        <dd className={v.repair ? "text-warning" : undefined} data-testid="software-chip">
          {v.chip}
        </dd>
      </dl>
      <p className="mb-3 text-[13px] leading-[1.55] text-muted-foreground">{C.hint}</p>
      <Button onClick={() => onOpen(v.repair ? "banner" : "settings")} data-testid="open-wizard">
        {v.button}
      </Button>
    </section>
  );
}
