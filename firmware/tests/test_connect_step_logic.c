// Host test for src/connect_step_logic.h (bead pico-link-isko.16).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_connect_step_logic.c \
//      -o /tmp/test_connect_step_logic && /tmp/test_connect_step_logic
#include <stdio.h>
#include <stdlib.h>

#include "connect_step_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    // A fresh pairing: each step is reported once, in order.
    uint32_t step = PL_CONNECT_STEP_CONNECTING;
    CHECK(pl_connect_step_advance(&step, PL_CONNECT_STEP_PAIRING));
    // Link key request, then IO capability request: one report.
    CHECK(!pl_connect_step_advance(&step, PL_CONNECT_STEP_PAIRING));
    CHECK(pl_connect_step_advance(&step, PL_CONNECT_STEP_SETTING_UP_AUDIO));
    // A later re-authentication does not go back.
    CHECK(!pl_connect_step_advance(&step, PL_CONNECT_STEP_PAIRING));
    CHECK(step == PL_CONNECT_STEP_SETTING_UP_AUDIO);
    CHECK(pl_connect_step_advance(&step, PL_CONNECT_STEP_NEGOTIATING_CODEC));
    CHECK(step == PL_CONNECT_STEP_NEGOTIATING_CODEC);

    // No authentication event at all (ACL already authenticated).
    step = PL_CONNECT_STEP_CONNECTING;
    CHECK(pl_connect_step_advance(&step, PL_CONNECT_STEP_SETTING_UP_AUDIO));
    CHECK(step == PL_CONNECT_STEP_SETTING_UP_AUDIO);

    printf("OK %d checks\n", g_checks);
    return 0;
}
