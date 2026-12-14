import type { LibraryController } from "../../session/library";

/**
 * Calls `start` when a freshly connected dongle has no saved headphones, which opens `PairingFlow` with `firstRun`.
 * Placeholder until the Headphones bead: never starts.
 */
export function useFirstRun(_library: LibraryController | null, _start: () => void): void {}
