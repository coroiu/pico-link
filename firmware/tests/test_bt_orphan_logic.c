// Host test for src/bt_orphan_logic.h (bead pico-link-g40i.5).
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_bt_orphan_logic.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "bt_orphan_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

static void classify(void) {
    CHECK(pl_conn_classify(0, 1, true) == PL_CONN_UP);
    CHECK(pl_conn_classify(0, 1, false) == PL_CONN_ORPHAN);
    CHECK(pl_conn_classify(0x0b, 1, false) == PL_CONN_FAILED);
    CHECK(pl_conn_classify(0x04, 1, true) == PL_CONN_FAILED);
    CHECK(pl_conn_classify(0, 0, false) == PL_CONN_UP); // SCO is never an orphan here
}

static void retry_bound(void) {
    pl_orphan_t o = {0};
    CHECK(pl_orphan_step(&o, true) == PL_ORPHAN_IDLE);
    pl_orphan_found(&o, 12, 1000);
    CHECK(pl_orphan_step(&o, true) == PL_ORPHAN_SEND);

    unsigned waits = 0;
    pl_orphan_step_t s;
    while ((s = pl_orphan_step(&o, false)) == PL_ORPHAN_WAIT) {
        waits++;
        CHECK(waits < 1000);
    }
    CHECK(s == PL_ORPHAN_GIVE_UP);
    CHECK(waits == PL_ORPHAN_MAX_TRIES - 1);
    CHECK(o.pending); // a later 0x0b can still resend it
    CHECK(pl_orphan_step(&o, true) == PL_ORPHAN_SEND);
}

static void clear_on_disconnect(void) {
    pl_orphan_t o = {0};
    uint32_t ms = 0;
    CHECK(!pl_orphan_disconnected(&o, 0, 0, 5, &ms)); // nothing pending
    pl_orphan_found(&o, 12, 1000);
    CHECK(!pl_orphan_disconnected(&o, 0, 11, 1100, &ms));    // another link
    CHECK(!pl_orphan_disconnected(&o, 0x0c, 12, 1100, &ms)); // disconnect failed
    CHECK(o.pending);
    CHECK(pl_orphan_disconnected(&o, 0, 12, 1250, &ms));
    CHECK(ms == 250);
    CHECK(!o.pending);
    CHECK(pl_orphan_step(&o, true) == PL_ORPHAN_IDLE);
    CHECK(!pl_orphan_disconnected(&o, 0, 12, 1300, &ms)); // counted once
}

static void handle_reuse(void) {
    pl_orphan_t o = {0};
    pl_orphan_found(&o, 12, 0);
    pl_orphan_handle_reused(&o, 13);
    CHECK(o.pending);
    pl_orphan_handle_reused(&o, 12);
    CHECK(pl_orphan_step(&o, true) == PL_ORPHAN_IDLE);
}

int main(void) {
    classify();
    retry_bound();
    clear_on_disconnect();
    handle_reuse();
    printf("test_bt_orphan_logic: %d checks OK\n", g_checks);
    return 0;
}
