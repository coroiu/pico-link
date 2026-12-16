// Host test for src/persist_bank_logic.h (bead pico-link-l838.14).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_persist_bank_logic.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "persist_bank_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    // A blank bank is never a latch: get_latest_bank() picks the valid one
    // (or -1 with both blank, which erases bank 0 and starts clean -- the
    // intended fresh-store path, not a latch).
    for (int e = 0; e < 4; e++) {
        CHECK(!pl_persist_bank_epochs_latched(false, 0, false, e));
        CHECK(!pl_persist_bank_epochs_latched(true, e, false, 0));
        CHECK(!pl_persist_bank_epochs_latched(false, 0, true, e));
    }

    // Healthy: every adjacent pair, both directions, including the wrap.
    for (int e = 0; e < 4; e++) {
        CHECK(!pl_persist_bank_epochs_latched(true, e, true, (e + 1) & 3));
        CHECK(!pl_persist_bank_epochs_latched(true, (e + 1) & 3, true, e));
    }

    // Latched: equal epochs. (0/0 is the state the -1 branch keeps recreating
    // in bank 0 while bank 1 already holds epoch 0.)
    for (int e = 0; e < 4; e++) {
        CHECK(pl_persist_bank_epochs_latched(true, e, true, e));
    }

    // Latched: two apart, both directions.
    CHECK(pl_persist_bank_epochs_latched(true, 0, true, 2));
    CHECK(pl_persist_bank_epochs_latched(true, 2, true, 0));
    CHECK(pl_persist_bank_epochs_latched(true, 1, true, 3));
    CHECK(pl_persist_bank_epochs_latched(true, 3, true, 1));

    printf("test_persist_bank_logic: %d checks OK\n", g_checks);
    return 0;
}
