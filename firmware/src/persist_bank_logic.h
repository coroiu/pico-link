#ifndef PL_PERSIST_BANK_LOGIC_H
#define PL_PERSIST_BANK_LOGIC_H

#include <stdbool.h>

// Pico Link firmware -- bead pico-link-l838.14. Pure predicate, split out so
// it is host-testable (firmware/tests/test_persist_bank_logic.c).
//
// btstack_tlv_flash_bank.c's btstack_tlv_flash_bank_get_latest_bank() picks
// between the two 4KB banks by epoch: both headers valid means exactly one
// epoch must be the other plus one (mod 4), otherwise it returns -1. Its
// caller's -1 branch then erases BANK 0 ONLY and writes a fresh epoch-0
// header -- it never touches bank 1. So if bank 1 ever ends up holding a
// valid 'BTstack' header whose epoch is NOT adjacent to the epoch 0 that
// branch keeps writing into bank 0 (epoch 0 or 2 in bank 1), the store is
// LATCHED: every boot re-reads two valid non-adjacent headers, erases bank 0,
// rewrites epoch 0, and the next boot does it again. Records written during a
// session read back fine and are gone after the next reset, on every firmware
// image, surviving reflashes (a UF2 does not write these sectors). Observed on
// the Pico 2 W on 2026-12-16; bank 1 cannot be recovered from by the upstream
// code at all.
//
// @return true when the two headers would make get_latest_bank() return -1
//         because both are valid but their epochs are not adjacent.
static inline bool pl_persist_bank_epochs_latched(bool valid0, int epoch0, bool valid1, int epoch1) {
    if (!valid0 || !valid1) {
        return false; // one or both blank: get_latest_bank picks deterministically
    }
    if (epoch0 == ((epoch1 + 1) & 0x03)) {
        return false;
    }
    if (epoch1 == ((epoch0 + 1) & 0x03)) {
        return false;
    }
    return true;
}

#endif // PL_PERSIST_BANK_LOGIC_H
