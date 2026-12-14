import type { BoardKind } from "../proto/info";

/** `name` for headings, `short` for the dongle card and the phone title bar. */
export const BOARD_NAMES: Record<BoardKind, { name: string; short: string }> = {
  pico2w: { name: "Raspberry Pi Pico 2 W", short: "Pico 2 W" },
  other: { name: "Pimoroni Pico Plus 2 W", short: "Pico Plus 2 W" },
  custom: { name: "Pico Link board", short: "Pico Link board" },
  unknown: { name: "Pico Link", short: "Pico Link" },
};
