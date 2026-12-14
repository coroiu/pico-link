import { BoardArt } from "../../components/BoardArt";
import type { LedPattern } from "../../components/boardLed";
import { BOARD_NAMES } from "../../components/boardName";
import { Button } from "../../components/ui/button";
import { vv } from "../../app/wizard/wizardCopy";
import type { BoardKind } from "../../proto/info";
import type { BoardContext } from "../../session/packageController";
import type { FirmwareManifest } from "../../update/sources";
import { DONGLE_COPY as D } from "./dongleCopy";
import { softwareView } from "./SoftwareCard";
import { SOFTWARE_COPY as S } from "./softwareCopy";

interface IdentityCardProps {
  board: BoardKind;
  led?: LedPattern;
  ctx: BoardContext;
  manifest: FirmwareManifest | null;
  controllerDown: boolean;
  /** Opens the update wizard; "banner" is the Repair Bluetooth entry. */
  onOpen: (from: "settings" | "banner") => void;
}

/** Which board this is, whether it needs attention, and the one way into the update flow. */
export function IdentityCard({ board, led, ctx, manifest, controllerDown, onOpen }: IdentityCardProps) {
  const v = softwareView(ctx, manifest, controllerDown);
  const version = ctx.version?.trim();
  const status = v.repair ? D.chipDown : !ctx.connected ? D.notConnected : v.update ? v.status : v.status === S.latest ? D.upToDate : v.status;
  const tone = v.repair ? "field-note" : v.update ? "dg-status dg-status--accent" : "dg-status";
  return (
    <section className="field field-card field-sc" data-testid="identity-card" aria-label={D.identityLabel}>
      <div className="flex flex-wrap items-center gap-4">
        <BoardArt board={board} size="l" led={led} />
        <div className="min-w-[200px] flex-1">
          <h2 className="field-section">{BOARD_NAMES[board].name}</h2>
          {ctx.connected ? (
            <div className="mt-1.5 flex flex-wrap gap-2">
              <span className="field-chip gap-1.5">
                <span className="field-dot field-dot--on" />
                {D.usb}
              </span>
              {version ? <span className="field-chip">{version === "dev" ? version : vv(version)}</span> : null}
            </div>
          ) : null}
          {status ? (
            <p className={`mt-2 ${tone}`} data-testid="identity-status">
              {status}
            </p>
          ) : null}
        </div>
        <Button variant={v.repair || v.update ? "default" : "outline"} onClick={() => onOpen(v.repair ? "banner" : "settings")} data-testid="open-wizard">
          {v.button}
        </Button>
      </div>
    </section>
  );
}
