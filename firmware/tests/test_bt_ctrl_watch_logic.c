// Host test for src/bt_ctrl_watch_logic.h (bead pico-link-ltvh).
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_bt_ctrl_watch_logic.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "bt_ctrl_watch_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)
#define MS(x) ((uint64_t)(x) * 1000u)

int main(void) {
    pl_bt_ctrl_watch_t w = {0};
    // Not armed: never flags.
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(60000), false, 0));
    CHECK(!w.flagged);

    // Silent controller: quiet until 10 s, flags exactly once.
    pl_bt_ctrl_watch_arm(&w, MS(1000));
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(1000), false, 0));
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(1000 + PL_BT_CTRL_SILENT_MS - 1), false, 0));
    CHECK(!w.flagged);
    CHECK(pl_bt_ctrl_watch_step(&w, MS(1000 + PL_BT_CTRL_SILENT_MS), false, 0));
    CHECK(w.flagged);
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(40000), false, 0));
    // Clears when HCI comes up (flash recovery), once.
    CHECK(pl_bt_ctrl_watch_step(&w, MS(41000), true, 12));
    CHECK(!w.flagged);
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(42000), true, 12));

    // Normal startup (2 s) never flags.
    pl_bt_ctrl_watch_arm(&w, 0);
    for (uint32_t t = 0; t < 2000; t += 100) CHECK(!pl_bt_ctrl_watch_step(&w, MS(t), false, t >= 300 ? 3 : 0));
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(2000), true, 20));
    CHECK(!w.flagged);
    for (uint32_t t = 3000; t < 120000; t += 1000) CHECK(!pl_bt_ctrl_watch_step(&w, MS(t), true, 20));

    // Slow but talking controller: not flagged at 10-29 s, flagged at 30 s.
    pl_bt_ctrl_watch_arm(&w, 0);
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(10000), false, 1));
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(PL_BT_CTRL_SLOW_MS - 1), false, 1));
    CHECK(pl_bt_ctrl_watch_step(&w, MS(PL_BT_CTRL_SLOW_MS), false, 1));
    // Slow controller that finishes at 25 s is never flagged.
    pl_bt_ctrl_watch_arm(&w, 0);
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(25000), false, 4));
    CHECK(!pl_bt_ctrl_watch_step(&w, MS(25100), true, 9));
    CHECK(!w.flagged);

    // Re-arm clears a stale flag.
    pl_bt_ctrl_watch_arm(&w, MS(100));
    CHECK(!w.flagged);
    printf("ok: %d checks\n", g_checks);
    return 0;
}
