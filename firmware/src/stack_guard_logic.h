// Pure decision logic for the main-stack guard (bead pico-link-fl24.3/.4,
// .planning/design/2026-12-15-main-stack-sizing.md). No SDK includes, so it is
// host-tested (tests/test_stack_guard_logic.c).
#ifndef PL_STACK_GUARD_LOGIC_H
#define PL_STACK_GUARD_LOGIC_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Per-core emergency stack the HardFault path switches to on a stack overflow
// (256 B each, core 0 first, contiguous).
#define PL_STKOF_EMERG_BYTES 256u
#define PL_STKOF_CORES 2u

// CFSR.UFSR.STKOF is CFSR bit 20 (UFSR bit 4). UsageFault is not enabled, so
// a stack-limit fault escalates to HardFault with this bit set.
#define PL_CFSR_STKOF_BIT (1u << 20)

// True when the CFSR says a MSPLIM/PSPLIM stack-limit check failed.
static inline bool pl_cfsr_is_stack_overflow(uint32_t cfsr) {
    return (cfsr & PL_CFSR_STKOF_BIT) != 0u;
}

// Top (initial SP, 8-byte aligned) of `core`'s slice of the emergency stack
// area starting at `base`. A core id past PL_STKOF_CORES is clamped to the last
// slice so a corrupt id can never address outside the area.
static inline uintptr_t pl_stkof_emerg_top(uintptr_t base, uint32_t core) {
    uint32_t c = core < PL_STKOF_CORES ? core : (PL_STKOF_CORES - 1u);
    return base + (uintptr_t)(c + 1u) * PL_STKOF_EMERG_BYTES;
}

// The firmware _sbrk step, with the heap capped at `limit` (the main stack's
// __StackBottom), not at the end of RAM. Returns the previous break and
// advances *heap_end, or returns (uintptr_t)-1 and leaves it untouched when
// the request would cross `limit` (malloc then returns NULL: a loud failure
// instead of a heap/stack collision). *heap_end must already be initialised.
static inline uintptr_t pl_sbrk_step(uintptr_t *heap_end, intptr_t incr, uintptr_t limit) {
    uintptr_t prev = *heap_end;
    // Compare in the unsigned domain without overflow: a negative incr shrinks.
    if (incr >= 0) {
        if ((uintptr_t)incr > limit || prev > limit - (uintptr_t)incr) {
            return (uintptr_t)-1;
        }
        *heap_end = prev + (uintptr_t)incr;
    } else {
        *heap_end = prev - ((uintptr_t)0 - (uintptr_t)incr);
    }
    return prev;
}

// Static layout rule the build enforces (cmake/check_stack_bss_overlap.cmake
// mirrors this): the malloc region [bss_end, stack_bottom) must hold libldac's
// allocation plus slack.
static inline bool pl_stack_layout_ok(uintptr_t bss_end, uintptr_t stack_bottom, size_t reserve) {
    return stack_bottom >= bss_end && (stack_bottom - bss_end) >= reserve;
}

#endif
