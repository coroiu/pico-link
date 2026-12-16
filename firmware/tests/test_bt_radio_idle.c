// Host test for src/bt_radio_idle.h (bead pico-link-l838.15).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_bt_radio_idle.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "bt_radio_idle.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    const pl_radio_link_kind_t le[] = {PL_RADIO_LINK_LE};
    const pl_radio_link_kind_t classic[] = {PL_RADIO_LINK_CLASSIC};
    const pl_radio_link_kind_t both[] = {PL_RADIO_LINK_LE, PL_RADIO_LINK_CLASSIC};
    const pl_radio_link_kind_t both_rev[] = {PL_RADIO_LINK_CLASSIC, PL_RADIO_LINK_LE};
    const pl_radio_link_kind_t two_le[] = {PL_RADIO_LINK_LE, PL_RADIO_LINK_LE};
    CHECK(pl_bt_radio_idle(NULL, 0));
    CHECK(pl_bt_radio_idle(le, 1));
    CHECK(pl_bt_radio_idle(two_le, 2));
    CHECK(!pl_bt_radio_idle(classic, 1));
    CHECK(!pl_bt_radio_idle(both, 2));
    CHECK(!pl_bt_radio_idle(both_rev, 2));
    printf("ok: %d checks\n", g_checks);
    return 0;
}
