// Which RP2350 package is on the board, and which firmware may go on it (bead pico-link-g40i.15).
import type { BoardId } from "./binaryInfo";

/** RP2350A = QFN-60, 30 GPIOs (Pico 2 W). RP2350B = QFN-80, 48 GPIOs (Pimoroni Pico Plus 2 W, Pico Link board). */
export type ChipPackage = "rp2350a" | "rp2350b";

/** From the factory-programmed OTP row NUM_GPIOS; null = not a value we know. */
export function chipFromNumGpios(n: number): ChipPackage | null {
  return n === 30 ? "rp2350a" : n === 48 ? "rp2350b" : null;
}

/**
 * The one unsupported setup, a warning and never a block: a Pico 2 W with firmware for a board with a screen.
 * An RP2350B board running the Pico 2 W firmware is fine.
 */
export function unsupportedOn(board: BoardId, chip: ChipPackage): boolean {
  return chip === "rp2350a" && board !== "pico2_w";
}

/**
 * May `to`'s firmware replace `from`'s? The Pimoroni and Pico 2 W builds replace each other; a Pico 2 W can always
 * get back to its own build. Nothing else crosses boards, and nothing does when the chip cannot be read.
 */
export function maySwitch(from: BoardId, to: BoardId, chip: ChipPackage | null): boolean {
  if (chip === null) return false;
  const pair = (b: BoardId) => b === "pimoroni_plus2w" || b === "pico2_w";
  return (pair(from) && pair(to)) || (chip === "rp2350a" && to === "pico2_w");
}
