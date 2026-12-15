// Host test for src/stack_guard_logic.h (bead pico-link-fl24.3/.4).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_stack_guard_logic.c \
//      -o /tmp/test_stack_guard_logic && /tmp/test_stack_guard_logic
#include <stdio.h>
#include <stdlib.h>

#include "stack_guard_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    // CFSR: only UFSR.STKOF (bit 20) selects the emergency path.
    CHECK(pl_cfsr_is_stack_overflow(1u << 20));
    CHECK(pl_cfsr_is_stack_overflow(0xFFFFFFFFu));
    CHECK(!pl_cfsr_is_stack_overflow(0u));
    CHECK(!pl_cfsr_is_stack_overflow(0x00008200u));  // the precise bus fault seen on core 1 (gmy)
    CHECK(!pl_cfsr_is_stack_overflow(0x00020000u));  // INVSTATE
    CHECK(!pl_cfsr_is_stack_overflow(0x10000000u));  // CFSR bit 28 (the q3ww CP-enable fault value), not STKOF
    CHECK(!pl_cfsr_is_stack_overflow(1u << 19));     // UFSR.NOCP, the neighbour below
    CHECK(!pl_cfsr_is_stack_overflow(1u << 21));
    CHECK(pl_cfsr_is_stack_overflow((1u << 20) | (1u << 17)));

    // Emergency stack: disjoint 256 B slices, 8-byte aligned tops, clamped id.
    const uintptr_t base = 0x20010000u;
    CHECK(pl_stkof_emerg_top(base, 0) == base + 256);
    CHECK(pl_stkof_emerg_top(base, 1) == base + 512);
    CHECK(pl_stkof_emerg_top(base, 2) == base + 512);
    CHECK(pl_stkof_emerg_top(base, 0xFFFFFFFFu) == base + 512);
    CHECK((pl_stkof_emerg_top(base, 0) & 7u) == 0 && (pl_stkof_emerg_top(base, 1) & 7u) == 0);
    CHECK(pl_stkof_emerg_top(base, 1) - pl_stkof_emerg_top(base, 0) == PL_STKOF_EMERG_BYTES);

    // Clamp: no core id, however corrupt, may land outside the emergency area.
    for (uint32_t c = 0; c < 70u; c++) {
        uintptr_t t = pl_stkof_emerg_top(base, c);
        CHECK(t > base && t <= base + PL_STKOF_CORES * PL_STKOF_EMERG_BYTES);
    }
    CHECK(pl_stkof_emerg_top(base, PL_STKOF_CORES) == pl_stkof_emerg_top(base, PL_STKOF_CORES - 1u));

    // _sbrk cap.
    uintptr_t he = 0x20077000u;
    const uintptr_t limit = 0x2007E000u;
    CHECK(pl_sbrk_step(&he, 0x100, limit) == 0x20077000u && he == 0x20077100u);
    CHECK(pl_sbrk_step(&he, 0, limit) == 0x20077100u && he == 0x20077100u);
    CHECK(pl_sbrk_step(&he, (intptr_t)(limit - he), limit) == 0x20077100u && he == limit);  // exactly to the cap
    CHECK(pl_sbrk_step(&he, 1, limit) == (uintptr_t)-1 && he == limit);                      // one byte past: refused
    CHECK(pl_sbrk_step(&he, -0x100, limit) == limit && he == limit - 0x100);                 // shrink
    he = limit - 8;
    CHECK(pl_sbrk_step(&he, 16, limit) == (uintptr_t)-1 && he == limit - 8);                 // refusal leaves it untouched
    CHECK(pl_sbrk_step(&he, 8, limit) == limit - 8 && he == limit);
    he = 0x1000;
    CHECK(pl_sbrk_step(&he, (intptr_t)0x7FFFFFFF, limit) == (uintptr_t)-1);                  // huge request, no wraparound
    he = 0xFFFFFF00u;
    CHECK(pl_sbrk_step(&he, 0x200, 0xFFFFFFFFu) == (uintptr_t)-1);                           // would wrap past 2^32

    // Layout rule.
    CHECK(pl_stack_layout_ok(0x20077800u, 0x2007E000u, 26624));
    CHECK(!pl_stack_layout_ok(0x20077801u, 0x2007E000u, 26624));
    CHECK(!pl_stack_layout_ok(0x2007F000u, 0x2007E000u, 0));  // bss ends above the stack bottom
    CHECK(pl_stack_layout_ok(0x2007E000u, 0x2007E000u, 0));

    printf("test_stack_guard_logic: %d checks passed\n", g_checks);
    return 0;
}
