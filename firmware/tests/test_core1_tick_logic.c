// Host test for src/core1_tick_logic.h (bead pico-link-3vhl).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_core1_tick_logic.c \
//      -o /tmp/test_core1_tick_logic && /tmp/test_core1_tick_logic
#include <stdio.h>
#include <stdlib.h>

#include "core1_tick_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

#define MAX PL_CORE1_TICK_MAX_GAP_US

int main(void) {
    // Entry edge: nothing for the parked time, clock starts from now.
    uint64_t last = 0;
    CHECK(pl_core1_tick_elapsed_us(&last, 5000000, true) == 0);
    CHECK(last == 5000000);

    // Running iterations are credited in full, up to and at the bound.
    CHECK(pl_core1_tick_elapsed_us(&last, 5000003, false) == 3);
    CHECK(pl_core1_tick_elapsed_us(&last, 5000003, false) == 0);
    CHECK(pl_core1_tick_elapsed_us(&last, 5000003 + MAX, false) == MAX);

    // One past the bound is a pause: nothing credited, clock still moves.
    uint64_t t = last + MAX + 1;
    CHECK(pl_core1_tick_elapsed_us(&last, t, false) == 0);
    CHECK(last == t);

    // A flash sector erase, then normal ticks again from the resume point.
    t += 45000;
    CHECK(pl_core1_tick_elapsed_us(&last, t, false) == 0);
    CHECK(pl_core1_tick_elapsed_us(&last, t + 100, false) == 100);

    // A gap that would truncate to a small uint32 is still a pause.
    CHECK(pl_core1_tick_elapsed_us(&last, last + (1ull << 32) + 7, false) == 0);

    printf("OK: %d checks\n", g_checks);
    return 0;
}
