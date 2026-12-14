// Which RP2350 package is on the board, and which firmware belongs on it (bead pico-link-g40i.15).
// A mismatch is an unsupported setup the user is warned about, never a hard block.
import type { BoardId } from "./binaryInfo";

/** RP2350A = QFN-60, 30 GPIOs (Pico 2 W). RP2350B = QFN-80, 48 GPIOs (Pimoroni Pico Plus 2 W, Pico Link board). */
export type ChipPackage = "rp2350a" | "rp2350b";

/** From the factory-programmed OTP row NUM_GPIOS; null = not a value we know. */
export function chipFromNumGpios(n: number): ChipPackage | null {
  return n === 30 ? "rp2350a" : n === 48 ? "rp2350b" : null;
}

export function fitsChip(board: BoardId, chip: ChipPackage): boolean {
  return (board === "pico2_w") === (chip === "rp2350a");
}
