// Host test for src/volume_logic.h (bead pico-link-5i55).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_volume_logic.c \
//      -o /tmp/test_volume_logic && /tmp/test_volume_logic
#include <stdio.h>
#include <stdlib.h>

#include "volume_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    CHECK(pl_volume_level_to_percent(0) == 0);
    CHECK(pl_volume_level_to_percent(127) == 100);

    // From any level, one step moves the shown percent by exactly one.
    for (int level = 0; level <= 127; level++) {
        int p = pl_volume_level_to_percent((uint8_t)level);
        CHECK(pl_volume_level_to_percent(pl_volume_step_level((uint8_t)level, 1)) == (p < 100 ? p + 1 : 100));
        CHECK(pl_volume_level_to_percent(pl_volume_step_level((uint8_t)level, -1)) == (p > 0 ? p - 1 : 0));
    }

    // A full sweep visits every percent, both ways.
    uint8_t level = 0;
    for (int p = 1; p <= 100; p++) {
        level = pl_volume_step_level(level, 1);
        CHECK(pl_volume_level_to_percent(level) == p);
    }
    CHECK(level == 127);
    for (int p = 99; p >= 0; p--) {
        level = pl_volume_step_level(level, -1);
        CHECK(pl_volume_level_to_percent(level) == p);
    }
    CHECK(level == 0);

    // Coalesced spins clamp.
    CHECK(pl_volume_step_level(64, 500) == 127);
    CHECK(pl_volume_step_level(64, -500) == 0);

    printf("OK %d checks\n", g_checks);
    return 0;
}
