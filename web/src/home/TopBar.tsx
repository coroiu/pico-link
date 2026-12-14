import type * as React from "react";
import { micLive } from "../proto/telemetry";
import type { HomeSnapshot } from "../proto/telemetry";
import { chromeVolumeText } from "./volume";
import { BatteryGlyph } from "./BatteryGlyph";
import { useIsCompact } from "./useIsCompact";

export type HomeTab = "home" | "dev" | "fx" | "settings";

interface TopBarProps {
  connected: boolean;
  /** The update wizard is busy: the tabs are locked so the page cannot be left mid-update. */
  locked?: boolean;
  /** A newer firmware release exists for the connected board: a dot on the Settings tab. */
  updateDot?: boolean;
  usbLabel: string;
  tab: HomeTab;
  onTabChange: (tab: HomeTab) => void;
  /** `null` while no snapshot has arrived yet (mirrors the mock's chrome before first poll). */
  snapshot: HomeSnapshot | null;
  /** The mini live-codec + meter strip (mock's `#mini`), shown on non-Home tabs only. `null`/omitted on Home. */
  mini?: React.ReactNode;
}

/**
 * The device's title bar, grown up (mock's `.topbar`): wordmark, Home/
 * Devices/Effects/Settings tabs, a USB connection chip, and the volume/BT-glyph/link-dot
 * cluster the device's own chrome shows. Design of record: UMA DESIGN on
 * pico-link-jyhk.8 section on the top bar; mock's `renderChrome`.
 */
export function TopBar({ connected, locked = false, updateDot = false, usbLabel, tab, onTabChange, snapshot, mini }: TopBarProps) {
  const compact = useIsCompact();
  // The mini strip + USB chip + volume cluster need ~940px next to the four tabs; below that the volume cluster must win.
  const mic = micLive(snapshot?.voice);
  // The MIC pill needs another ~60px.
  const roomForMini = !useIsCompact(mic ? 1000 : 940);
  // The smallest phones: the spacing gives way first, then the battery beside the MIC pill.
  const tiny = useIsCompact(360);
  // On a phone the pill has to come out of the spacing, or it overlaps the tabs.
  const belowMicFit = useIsCompact(700);
  const tight = tiny || (belowMicFit && mic);
  // Three word tabs, the gear and the volume cluster don't fit a phone beside the wordmark and the VOL label.
  const narrow = useIsCompact(480);
  // The USB chip gives way to the tabs (and the pill) just above the compact breakpoint.
  const crowded = useIsCompact(mic ? 860 : 780);
  const link = connected && (snapshot?.linkConnected ?? false);
  const vol = snapshot ? chromeVolumeText(snapshot) : { text: "", warn: false };

  return (
    <header
      className="field field-bar sticky top-0 z-10 flex h-13 items-center"
      style={{ gap: tight ? 4 : compact ? 10 : 20, padding: tight ? "0 8px" : compact ? "0 12px" : "0 20px" }}
      data-testid="topbar"
    >
      {narrow ? null : (
        <div className="whitespace-nowrap font-semibold tracking-[0.01em]" style={{ fontSize: compact ? 15 : 17 }}>
          Pico Link
        </div>
      )}
      <nav className="flex h-full min-w-0 gap-1 overflow-x-auto overflow-y-hidden" role="tablist">
        <button
          role="tab"
          aria-selected={tab === "home"}
          disabled={!connected || locked}
          onClick={() => onTabChange("home")}
          data-testid="tab-home"
          style={{ padding: tiny && mic ? "0 3px" : tight ? "0 4px" : compact ? "0 8px" : "0 14px", fontSize: tiny && mic ? 12.5 : compact ? 13 : 15 }}
          className={`h-full field-tab font-semibold disabled:cursor-default disabled:opacity-35`}
        >
          Home
        </button>
        <button
          role="tab"
          aria-selected={tab === "dev"}
          disabled={!connected || locked}
          onClick={() => onTabChange("dev")}
          data-testid="tab-dev"
          style={{ padding: tiny && mic ? "0 3px" : tight ? "0 4px" : compact ? "0 8px" : "0 14px", fontSize: tiny && mic ? 12.5 : compact ? 13 : 15 }}
          className={`h-full field-tab font-semibold disabled:cursor-default disabled:opacity-35`}
        >
          Devices
        </button>
        <button
          role="tab"
          aria-selected={tab === "fx"}
          disabled={!connected || locked}
          onClick={() => onTabChange("fx")}
          data-testid="tab-fx"
          style={{ padding: tiny && mic ? "0 3px" : tight ? "0 4px" : compact ? "0 8px" : "0 14px", fontSize: tiny && mic ? 12.5 : compact ? 13 : 15 }}
          className={`h-full field-tab font-semibold disabled:cursor-default disabled:opacity-35`}
        >
          Effects
        </button>
        <button
          role="tab"
          aria-selected={tab === "settings"}
          aria-label="Settings"
          disabled={!connected || locked}
          onClick={() => onTabChange("settings")}
          data-testid="tab-settings"
          style={{ padding: tight ? "0 4px" : compact ? "0 8px" : "0 14px" }}
          className={`field-tab flex h-full items-center disabled:cursor-default disabled:opacity-35`}
        >
          <span className="relative inline-flex">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
          </svg>
          {updateDot ? <span className="field-update-dot absolute -right-1 -top-1 h-2 w-2 rounded-full" data-testid="settings-update-dot" aria-label="Update available" /> : null}
          </span>
        </button>
      </nav>
      <div className="flex-1" />
      {tab !== "home" && connected && roomForMini ? mini : null}
      {!compact && !crowded ? (
        <span
          className={`field-chip whitespace-nowrap font-semibold ${connected ? "" : "field-chip--off"}`}
          data-testid="usb-chip"
        >
          {usbLabel}
        </span>
      ) : null}
      <div className="flex shrink-0 items-center font-semibold" style={{ gap: tight ? 6 : compact ? 8 : 14, fontSize: compact ? 13 : 15 }}>
        {mic ? (
          <span
            role="status"
            aria-label="Microphone live"
            data-testid="chrome-mic"
            className="field-mic flex items-center gap-1 whitespace-nowrap rounded-full px-1.5 py-0.5 sm:px-2 text-xs font-bold"
          >
            <span className="inline-block h-1.5 w-1.5 rounded-full bg-current" aria-hidden />
            MIC
          </span>
        ) : null}
        {tiny && mic ? null : <BatteryGlyph percent={snapshot?.extras?.batteryPercent ?? null} compact={compact} />}
        {vol.text && !vol.warn && !narrow ? (
          <span className="field-eyebrow" data-testid="chrome-volume-label">
            VOL
          </span>
        ) : null}
        <span className={`tabular-nums ${vol.warn ? "field-c-warn" : ""}`} data-testid="chrome-volume">
          {vol.text}
        </span>
        <svg
          width={compact ? 11 : 14}
          height={compact ? 14 : 18}
          viewBox="0 0 14 18"
          className={link ? "field-c-accent" : "field-c-ink4"}
          data-testid="chrome-bt"
        >
          <path d="M3 5l8 8-4 4V1l4 4-8 8" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" />
        </svg>
        <span className={`field-dot ${link ? "field-dot--on" : ""}`} data-testid="chrome-dot" />
      </div>
    </header>
  );
}
