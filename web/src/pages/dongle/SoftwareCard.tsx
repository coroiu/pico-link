import { Button } from "../../components/ui/button";
import type { BoardContext } from "../../session/packageController";
import type { FirmwareManifest } from "../../update/sources";
import { vv } from "../../app/wizard/wizardCopy";
import { updateAvailable } from "../../app/wizard/wizardView";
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
  const rpOnly = ctx.board === "other" || ctx.board === "pico2w";
  const boardId = ctx.board === "other" ? "pimoroni_plus2w" : ctx.board === "pico2w" ? "pico2_w" : "pico_link_hw";
  const target = manifest?.boards[boardId]?.version;
  const release = target ?? undefined;
  const version = !ctx.connected ? C.notConnected : known(ctx.version) ? vv(ctx.version.trim()) : C.firmwareUnknown;
  const status = update && release ? C.available(vv(release)) : !ctx.connected ? "" : !release ? C.releaseUnknown : known(ctx.version) && vv(ctx.version.trim()) === vv(release) ? C.latest : "";
  const board = ctx.board === "custom" || ctx.espSupported ? C.board.custom : ctx.board === "other" ? C.board.other : ctx.board === "pico2w" ? C.board.pico2w : C.board.unknown;
  const custom = ctx.espSupported || ctx.board === "custom";
  const chip = controllerDown ? C.chipDown : custom ? C.chipUnchecked : rpOnly ? C.chipBuiltIn : C.chipUnknown;
  const button = controllerDown ? C.btnRepair : update && release ? C.btnUpdate(vv(release)) : custom ? C.btnCheck : C.btnCheckUpdates;
  return { version, status, update, board, chip, button, repair: controllerDown };
}

/** The one Software card (UX doc sec 6): versions, an honest chip line, one button that opens the update wizard. */
export function SoftwareCard({ ctx, manifest, controllerDown, onOpen }: { ctx: BoardContext; manifest: FirmwareManifest | null; controllerDown: boolean; onOpen: (from: "settings" | "banner") => void }) {
  const v = softwareView(ctx, manifest, controllerDown);
  return (
    <section className="field field-card field-sc" data-testid="software-card" aria-labelledby="software-card-title">
      <h3 id="software-card-title" className="field-card-title mb-2">
        {C.title}
      </h3>
      <dl className="field-kv mb-3 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1">
        <dt>{C.mainFirmware}</dt>
        <dd data-testid="software-version">
          {v.version}
          {v.status ? <span className={v.update ? "field-kv-update ml-2" : "field-kv-status ml-2"} data-testid="software-status">{v.status}</span> : null}
        </dd>
        <dt>{C.boardLabel}</dt>
        <dd data-testid="software-board">{v.board}</dd>
        <dt>{C.chip}</dt>
        <dd className={v.repair ? "field-note field-kv-warn" : undefined} data-testid="software-chip">
          {v.chip}
        </dd>
      </dl>
      <p className="field-hint mb-3">{C.hint}</p>
      <Button onClick={() => onOpen(v.repair ? "banner" : "settings")} data-testid="open-wizard">
        {v.button}
      </Button>
    </section>
  );
}
