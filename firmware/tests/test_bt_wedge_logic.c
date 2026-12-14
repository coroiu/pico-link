// Host test for src/bt_wedge_logic.h (bead pico-link-pvsy).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_bt_wedge_logic.c \
//      -o /tmp/test_bt_wedge_logic && /tmp/test_bt_wedge_logic
#include <stdio.h>
#include <stdlib.h>

#include "bt_wedge_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

#define DEFAULT_SLOTS 0x7D00u // 20 s

static const pl_bt_wedge_input_t WEDGED = {
    .streaming = true, .tx_queued = 7, .acl_present = true, .buf_reserved = true,
    .acl_can_send = false, .grants = 100, .supervision_slots = DEFAULT_SLOTS,
};

// Samples every 100 ms for `ms`; returns the time of the first trip, or 0.
static uint32_t run(pl_bt_wedge_state_t *st, uint64_t *now_us, pl_bt_wedge_input_t in, uint32_t ms, bool grants_move) {
    for (uint32_t t = 0; t <= ms; t += 100) {
        if (grants_move && t % 5000 == 0) {
            in.grants++;
        }
        if (pl_bt_wedge_step(st, *now_us, &in)) {
            return t ? t : 1;
        }
        *now_us += 100000;
    }
    return 0;
}

static uint32_t fresh(pl_bt_wedge_input_t in, bool grants_move) {
    pl_bt_wedge_state_t st = {0};
    uint64_t now = 5000000;
    return run(&st, &now, in, 200000, grants_move);
}

int main(void) {
    CHECK(pl_bt_wedge_threshold_ms(DEFAULT_SLOTS) == 30000);
    CHECK(pl_bt_wedge_threshold_ms(0xFFFF) == 40959 + 10000);
    CHECK(pl_bt_wedge_threshold_ms(1600) == 30000); // 1 s supervision: floor
    CHECK(pl_bt_wedge_threshold_ms(0) == 60000);

    // Latched packet buffer: trips at the threshold, not before.
    CHECK(fresh(WEDGED, false) == 30000);
    // Credit leak: buffer free but ACL unsendable.
    pl_bt_wedge_input_t in = WEDGED;
    in.buf_reserved = false;
    CHECK(fresh(in, false) == 30000);
    // A long peer supervision timeout pushes the threshold out.
    in = WEDGED;
    in.supervision_slots = 0xFFFF;
    CHECK(fresh(in, false) >= 50900);

    // No false triggers.
    in = WEDGED; in.streaming = false;      CHECK(fresh(in, false) == 0); // paused / idle
    in = WEDGED; in.inquiring = true;       CHECK(fresh(in, false) == 0); // 29.4 s search
    in = WEDGED; in.tx_queued = 0;          CHECK(fresh(in, false) == 0); // nothing to send
    in = WEDGED; in.acl_present = false;    CHECK(fresh(in, false) == 0); // disconnected
    CHECK(fresh(WEDGED, true) == 0);        // congested: a grant now and then
    in = WEDGED; in.buf_reserved = false; in.acl_can_send = true;
    CHECK(fresh(in, false) == 0);           // sendable: a lost request is not this

    // Out of range: blocked until supervision drops the link at 20 s.
    pl_bt_wedge_state_t st = {0};
    uint64_t now = 5000000;
    CHECK(run(&st, &now, WEDGED, 20000, false) == 0);
    in = WEDGED; in.streaming = false; in.acl_present = false;
    CHECK(run(&st, &now, in, 100000, false) == 0);
    // The next stream starts from zero.
    CHECK(run(&st, &now, WEDGED, 29900, false) == 0);

    // One unblocked sample restarts the window.
    st = (pl_bt_wedge_state_t){0};
    CHECK(run(&st, &now, WEDGED, 29000, false) == 0);
    in = WEDGED; in.buf_reserved = false; in.acl_can_send = true;
    CHECK(!pl_bt_wedge_step(&st, now, &in));
    CHECK(run(&st, &now, WEDGED, 29900, false) == 0);

    // A hole in sampling is not evidence of continuity.
    st = (pl_bt_wedge_state_t){0};
    CHECK(!pl_bt_wedge_step(&st, now, &WEDGED));
    CHECK(!pl_bt_wedge_step(&st, now + 60000000u, &WEDGED));
    CHECK(pl_bt_wedge_blocked_ms(&st) == 0);

    printf("OK %d checks\n", g_checks);
    return 0;
}
