// Host test for src/bt_scan_gate.h (bead pico-link-g40i.13).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_bt_scan_gate.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "bt_scan_gate.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

#define T0 1000000ull
#define TICK 100000ull

static void idle_without_a_request(void) {
    pl_scan_gate_t g = {0};
    CHECK(pl_scan_gate_step(&g, T0, false, true) == PL_SCAN_GATE_IDLE);
}

static void quiet_radio_starts_at_once_and_only_once(void) {
    pl_scan_gate_t g;
    pl_scan_gate_want(&g);
    CHECK(pl_scan_gate_step(&g, T0, false, true) == PL_SCAN_GATE_START);
    CHECK(pl_scan_gate_step(&g, T0 + TICK, false, true) == PL_SCAN_GATE_IDLE);
}

static void streaming_waits_for_suspend_then_settles(void) {
    pl_scan_gate_t g;
    pl_scan_gate_want(&g);
    CHECK(pl_scan_gate_step(&g, T0, false, false) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + TICK, false, true) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + TICK + PL_SCAN_SETTLE_US - 1, false, true) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + TICK + PL_SCAN_SETTLE_US, false, true) == PL_SCAN_GATE_START);
}

static void a_restart_during_the_settle_restarts_it(void) {
    pl_scan_gate_t g;
    pl_scan_gate_want(&g);
    CHECK(pl_scan_gate_step(&g, T0, false, false) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + TICK, false, true) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + 2 * TICK, false, false) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + 3 * TICK, false, true) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + 3 * TICK + PL_SCAN_SETTLE_US, false, true) == PL_SCAN_GATE_START);
}

static void a_sink_that_never_suspends_ends_the_request(void) {
    pl_scan_gate_t g;
    pl_scan_gate_want(&g);
    CHECK(pl_scan_gate_step(&g, T0, false, false) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + PL_SCAN_QUIET_TIMEOUT_US - 1, false, false) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + PL_SCAN_QUIET_TIMEOUT_US, false, false) == PL_SCAN_GATE_GIVE_UP);
    CHECK(pl_scan_gate_step(&g, T0 + PL_SCAN_QUIET_TIMEOUT_US + TICK, false, false) == PL_SCAN_GATE_IDLE);
}

static void time_spent_behind_a_page_does_not_count(void) {
    pl_scan_gate_t g;
    pl_scan_gate_want(&g);
    CHECK(pl_scan_gate_step(&g, T0, true, true) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + 10000000ull, true, true) == PL_SCAN_GATE_WAIT);
    CHECK(pl_scan_gate_step(&g, T0 + 10000000ull + TICK, false, false) == PL_SCAN_GATE_WAIT);
}

static void a_dropped_request_never_starts(void) {
    pl_scan_gate_t g;
    pl_scan_gate_want(&g);
    pl_scan_gate_drop(&g);
    CHECK(pl_scan_gate_step(&g, T0, false, true) == PL_SCAN_GATE_IDLE);
}

static void interrupts_are_bounded_and_a_new_request_resets_them(void) {
    pl_scan_gate_t g;
    pl_scan_gate_want(&g);
    CHECK(pl_scan_gate_step(&g, T0, false, true) == PL_SCAN_GATE_START);
    for (unsigned i = 0; i < PL_SCAN_MAX_INTERRUPTS; i++) {
        CHECK(pl_scan_gate_interrupted(&g));
        CHECK(g.wanted);
        // The re-run always settles again.
        CHECK(pl_scan_gate_step(&g, T0 + TICK, false, true) == PL_SCAN_GATE_WAIT);
        CHECK(pl_scan_gate_step(&g, T0 + TICK + PL_SCAN_SETTLE_US, false, true) == PL_SCAN_GATE_START);
    }
    CHECK(!pl_scan_gate_interrupted(&g));
    CHECK(!g.wanted);
    pl_scan_gate_want(&g);
    CHECK(g.interrupts == 0);
}

int main(void) {
    idle_without_a_request();
    quiet_radio_starts_at_once_and_only_once();
    streaming_waits_for_suspend_then_settles();
    a_restart_during_the_settle_restarts_it();
    a_sink_that_never_suspends_ends_the_request();
    time_spent_behind_a_page_does_not_count();
    a_dropped_request_never_starts();
    interrupts_are_bounded_and_a_new_request_resets_them();
    printf("OK (%d checks)\n", g_checks);
    return 0;
}
