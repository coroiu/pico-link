// The frame around the four destinations: sidebar with the dongle card from 821 px, bottom tab bar below it, and the
// status pill on every page but Home.
import * as React from "react";
import { BoardArt } from "../components/BoardArt";
import type { LedPattern } from "../components/boardLed";
import { BOARD_NAMES } from "../components/boardName";
import { Icon } from "../components/Icon";
import type { BoardKind } from "../proto/info";
import type { HomeSnapshot } from "../proto/telemetry";
import { useIsCompact } from "../lib/useIsCompact";
import { PAGES, type PageId } from "./routes";
import { BleSlowBanner } from "./BleSlowBanner";
import { StatusPill } from "./StatusPill";
import type { RadioActivity } from "./radioActivity";
import "./shell.css";

interface ShellProps {
  /** No navigation at all (the gate, first run): one centred column. The content keeps its place in the tree, so a
   * running update is not remounted when the session goes away. */
  bare: boolean;
  /** The board is gone; the page keeps showing what it last knew. */
  unplugged: boolean;
  page: PageId;
  /** A flow or the update wizard is showing instead of the page. */
  overlaid: boolean;
  /** The update wizard is busy: the navigation is locked so the page cannot be left mid-update. */
  locked: boolean;
  onNavigate: (page: PageId) => void;
  board: BoardKind;
  version: string | undefined;
  led: LedPattern;
  /** The Dongle destination needs attention (update available, or the Bluetooth chip is down). */
  attention: boolean;
  text: HomeSnapshot;
  controllerDown: boolean;
  /** The Bluetooth link is slowed for audio: show the banner above everything else. */
  bleSlowed?: boolean;
  activity?: RadioActivity;
  children: React.ReactNode;
}

function NavButtons({ page, overlaid, locked, onNavigate, attention }: Pick<ShellProps, "page" | "overlaid" | "locked" | "onNavigate" | "attention">) {
  return (
    <>
      {PAGES.map((p) => (
        <button key={p.id} type="button" disabled={locked} aria-current={p.id === page && !overlaid ? "page" : undefined} onClick={() => onNavigate(p.id)} data-testid={`nav-${p.id}`}>
          <Icon name={p.icon} />
          <span>{p.label}</span>
          {p.id === "dongle" && attention ? (
            <span className="pl-pip" data-testid="nav-attention">
              <span className="sr-only">(needs attention)</span>
            </span>
          ) : null}
        </button>
      ))}
    </>
  );
}

export function Shell(props: ShellProps) {
  const { bare, unplugged, page, overlaid, locked, onNavigate, board, version, led, text, controllerDown, activity, bleSlowed = false, children } = props;
  const compact = useIsCompact(821);
  const showPill = !bare && (page !== "home" || overlaid);
  const names = BOARD_NAMES[board];
  const mainRef = React.useRef<HTMLElement>(null);

  // Focus the new page's heading after navigation, not on the first render.
  const shown = React.useRef(page);
  React.useEffect(() => {
    if (shown.current === page) return;
    shown.current = page;
    const h1 = mainRef.current?.querySelector("h1");
    if (!h1) return;
    h1.tabIndex = -1;
    h1.focus();
  }, [page]);

  const pill = <StatusPill text={text} controllerDown={controllerDown} activity={activity} onClick={() => onNavigate("home")} />;

  return (
    <div className={bare ? undefined : compact ? "pl-shell pl-shell--compact" : "pl-shell"}>
      {bare ? null : (
        <a className="pl-skip" href="#main">
          Skip to content
        </a>
      )}
      {bare ? null : compact ? (
        <header className="field pl-topbar" data-testid="topbar">
          <span className="pl-wordmark">Pico Link</span>
          {showPill ? pill : <span className="field-chip">{unplugged ? "Unplugged" : names.short}</span>}
        </header>
      ) : (
        <aside className="field pl-side">
          <div className="pl-wordmark">Pico Link</div>
          <nav className="pl-nav" aria-label="Main">
            <NavButtons {...props} />
          </nav>
          <button type="button" className="pl-dcard" disabled={locked} onClick={() => onNavigate("dongle")} aria-label={`${names.name}, ${unplugged ? "unplugged" : "connected over USB"}${version ? `, firmware ${version}` : ""}. Open Dongle`} data-testid="dongle-card">
            <BoardArt board={board} size="s" led={led} />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm font-semibold">{names.short}</span>
              <span className="pl-dcard-sub">
                <span className={`field-dot ${unplugged ? "" : "field-dot--on"}`} />
                {unplugged ? "Unplugged" : `USB${version ? ` · ${version}` : ""}`}
              </span>
            </span>
          </button>
        </aside>
      )}
      <main className={bare ? "pl-gate" : "pl-main"} id="main" ref={mainRef} tabIndex={-1}>
        {!bare && bleSlowed ? <BleSlowBanner /> : null}
        {!compact && showPill && !overlaid ? <div className="field pl-deskpill">{pill}</div> : null}
        {children}
      </main>
      {!bare && compact ? (
        <nav className="field pl-tabs" aria-label="Main">
          <NavButtons {...props} />
        </nav>
      ) : null}
    </div>
  );
}
