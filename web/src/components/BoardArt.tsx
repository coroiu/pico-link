import screenCustom from "../assets/board/screen-custom.jpg";
import screenPimoroni from "../assets/board/screen-pimoroni.jpg";
import type { BoardKind } from "../proto/info";
import type * as React from "react";
import type { LedPattern } from "./boardLed";
import "./board.css";

interface BoardArtProps {
  board: BoardKind;
  /** "s" sits in the dongle card, "l" heads the Dongle page and explains the light. */
  size: "s" | "l";
  /** The live light, drawn on the board that has one and no screen (Pico 2 W). */
  led?: LedPattern;
}

/** The light on its own, for legends and for the board drawing. */
export function Led({ pattern, className = "", style }: { pattern: LedPattern; className?: string; style?: React.CSSProperties }) {
  return <span className={`pl-led pl-led--${pattern} ${className}`} style={style} data-pattern={pattern} data-testid="led" />;
}

/**
 * The board's real Home screen: the emulator's own captures (`docs/images/screen_home_240.png` and
 * `screen_home.png`), downscaled copies of which live in `assets/board/`.
 */
function Screen({ href, x, y, w, h }: { href: string; x: number; y: number; w: number; h: number }) {
  return <image href={href} x={x} y={y} width={w} height={h} preserveAspectRatio="none" />;
}

function pico2w(big: boolean) {
  const pins = Array.from({ length: 20 }, (_, i) => +(5.74 + i * 5.08).toFixed(2));
  return (
    <>
      <rect x="0" y="14" width="12" height="16" rx="1.5" fill="#b9bcc2" />
      <rect x="0" y="17" width="3" height="10" fill="#7d8088" />
      <rect x="3" y="1" width="102" height="42" rx="2.5" fill="#1d7a4c" stroke="#125a36" strokeWidth="1" />
      {/* The antenna: a copper-free notch at the far end, between the two mounting holes, with its parts. */}
      <path d="M94 12.5h10.5v19H94l5-5.5v-8z" fill="#2f9963" />
      {[
        [92.2, 18],
        [92.2, 23],
        [102, 18],
        [102, 23],
      ].map(([x, y]) => (
        <rect key={`${x}-${y}`} x={x} y={y} width="1.6" height="3" rx=".3" fill="#cfd1d6" />
      ))}
      {pins.map((x) => (
        <g key={x}>
          <circle cx={x} cy="3.6" r="1.35" fill="#e3c66b" />
          <circle cx={x} cy="40.4" r="1.35" fill="#e3c66b" />
          {big ? (
            <>
              <circle cx={x} cy="3.6" r=".55" fill="#0f3d25" />
              <circle cx={x} cy="40.4" r=".55" fill="#0f3d25" />
            </>
          ) : null}
        </g>
      ))}
      {[
        [7, 10.6],
        [7, 33.4],
        [101, 10.6],
        [101, 33.4],
      ].map(([cx, cy]) => (
        <circle key={`${cx}-${cy}`} cx={cx} cy={cy} r="2" fill="#0d2f1d" />
      ))}
      <rect x="23" y="25" width="10" height="8" rx="1" fill="#eeeef0" stroke="#9a9ca3" strokeWidth=".6" />
      <circle cx="28" cy="29" r="2.4" fill="#fff" stroke="#b5b7bd" strokeWidth=".6" />
      <rect x="48" y="15" width="14" height="14" rx="1" fill="#17171a" />
      <circle cx="50" cy="17" r=".8" fill="#5a5a60" />
      <rect x="36" y="9" width="7" height="6" rx=".6" fill="#17171a" />
      <rect x="38" y="31" width="5" height="4" rx=".5" fill="#17171a" />
      {[17, 22, 27].map((cy) => (
        <circle key={cy} cx="67" cy={cy} r="1.2" fill="#e3c66b" />
      ))}
      <rect x="71" y="10" width="18" height="24" rx="1.2" fill="#c9ccd2" stroke="#8d9098" strokeWidth=".8" />
      <rect x="73" y="12" width="14" height="20" rx=".6" fill="none" stroke="#a9acb3" strokeWidth=".6" />
      <rect x="11" y="33.5" width="5" height="3.6" rx=".6" fill="#0f3d25" />
    </>
  );
}

function pimoroni(big: boolean) {
  return (
    <>
      <rect x="0" y="19" width="7" height="14" rx="1.5" fill="#d9dadf" />
      <rect x="4" y="3" width="100" height="46" rx="2" fill="#1e4472" stroke="#16335a" strokeWidth="1" />
      {/* The joystick sits on its corner: the silkscreen outline, then the clipped-square body. */}
      <path d="M15.5 16l10 10-10 10-10-10z" fill="none" stroke="#c8d3e6" strokeWidth=".5" />
      <rect x="10" y="20.5" width="11" height="11" rx="1.5" fill="#b3a078" stroke="#8a7a58" strokeWidth=".7" transform="rotate(45 15.5 26)" />
      <circle cx="15.5" cy="26" r="3.9" fill="#2a2a2e" />
      <circle cx="15.5" cy="26" r="1.9" fill="#0e0e10" />
      <rect x="27" y="1" width="47" height="50" rx="1.5" fill="#0b0b0e" stroke="#2c2c33" strokeWidth=".8" />
      <Screen href={screenPimoroni} x={29.5} y={5} w={42} h={42} />
      <rect x="75" y="6" width="5" height="40" rx="1" fill="#2c6d74" />
      <rect x="76.5" y="9" width="2" height="34" fill="#8d8a80" />
      {[10, 20.7, 31.3, 42].map((y, k) => (
        <g key={y}>
          <rect x="85" y={y - 4} width="14" height="8" rx="1" fill="#c9ccd2" />
          <rect x="87" y={y - 2.6} width="10" height="5.2" rx="2.6" fill="#cdbfae" />
          {big ? (
            <text x="92" y={y - 4.8} textAnchor="middle" fontSize="3.4" fontFamily="sans-serif" fill="#c8d3e6">
              {"ABXY"[k]}
            </text>
          ) : null}
        </g>
      ))}
    </>
  );
}

function custom() {
  return (
    <>
      <path d="M6 1h98l5 6v36l-5 6H6l-5-6V7z" fill="#1d1d21" stroke="#3a3a41" strokeWidth="1" />
      <circle cx="18" cy="24" r="9.5" fill="#2b2b30" stroke="#45454c" strokeWidth=".8" />
      <circle cx="18" cy="24" r="6.3" fill="none" stroke="#45454c" strokeWidth=".7" />
      <circle cx="18" cy="24" r="2.6" fill="#3a3a41" />
      <rect x="33" y="8" width="44" height="34" rx="1.2" fill="#0b0b0e" stroke="#33333a" strokeWidth=".8" />
      <Screen href={screenCustom} x={34.5} y={9.6} w={41} h={30.75} />
      {[
        [93, 16.5],
        [93, 33.5],
        [85.5, 25],
        [100.5, 25],
      ].map(([cx, cy]) => (
        <circle key={`${cx}-${cy}`} cx={cx} cy={cy} r="3.9" fill="#2b2b30" stroke="#0e0e10" strokeWidth=".9" />
      ))}
    </>
  );
}

const SHAPES = {
  pico2w: { s: 68, l: 168, vw: 108, vh: 44 },
  other: { s: 64, l: 160, vw: 106, vh: 52 },
  custom: { s: 58, l: 176, vw: 110, vh: 50 },
} as const;

/**
 * The connected board, drawn. Decorative (the words beside it name the board). The one component for board
 * illustrations: redraws happen here. An `unknown` board (firmware from before the features word) draws as the
 * Pimoroni.
 */
export function BoardArt({ board, size, led }: BoardArtProps) {
  const kind = board === "unknown" ? "other" : board;
  const shape = SHAPES[kind];
  const big = size === "l";
  const w = shape[size];
  const dot = big ? 8 : 5;
  return (
    <span className="pl-board" aria-hidden="true" data-board={kind}>
      <svg width={w} height={Math.round((w * shape.vh) / shape.vw)} viewBox={`0 0 ${shape.vw} ${shape.vh}`}>
        {kind === "pico2w" ? pico2w(big) : kind === "other" ? pimoroni(big) : custom()}
      </svg>
      {kind === "pico2w" && led ? (
        <Led pattern={led} style={{ width: dot, height: dot, left: (w * 13.5) / 108 - dot / 2, top: (w * 35.3) / 108 - dot / 2 }} />
      ) : null}
    </span>
  );
}
