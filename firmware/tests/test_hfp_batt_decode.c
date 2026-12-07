// Host test for src/hfp_batt_decode.h (bead pico-link-6cd0.7).
// cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_hfp_batt_decode.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "hfp_batt_decode.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    CHECK(pl_hfp_batt_decode_biev(2, 0) == 0);
    CHECK(pl_hfp_batt_decode_biev(2, 57) == 57);
    CHECK(pl_hfp_batt_decode_biev(2, 100) == 100);
    CHECK(pl_hfp_batt_decode_biev(2, 101) == PL_BATT_UNKNOWN);
    CHECK(pl_hfp_batt_decode_biev(1, 50) == PL_BATT_UNKNOWN); // enhanced safety, not battery
    CHECK(pl_hfp_batt_decode_apple(0) == 10);
    CHECK(pl_hfp_batt_decode_apple(4) == 50);
    CHECK(pl_hfp_batt_decode_apple(9) == 100);
    CHECK(pl_hfp_batt_decode_apple(10) == PL_BATT_UNKNOWN);
    CHECK(pl_hfp_batt_lowest(40, 70) == 40);
    CHECK(pl_hfp_batt_lowest(PL_BATT_UNKNOWN, 70) == 70);
    CHECK(pl_hfp_batt_lowest(30, PL_BATT_UNKNOWN) == 30);
    CHECK(pl_hfp_batt_lowest(PL_BATT_UNKNOWN, PL_BATT_UNKNOWN) == PL_BATT_UNKNOWN);
    CHECK(pl_hfp_batt_line_has_apple_battery("AT+IPHONEACCEV=1,1,5"));
    CHECK(pl_hfp_batt_line_has_apple_battery("AT+IPHONEACCEV=2,1,5,2,0"));
    CHECK(pl_hfp_batt_line_has_apple_battery("AT+IPHONEACCEV=2,2,0,1,9"));
    CHECK(!pl_hfp_batt_line_has_apple_battery("AT+IPHONEACCEV=1,2,0"));
    CHECK(!pl_hfp_batt_line_has_apple_battery("AT+IPHONEACCEV=1,11,0"));
    CHECK(!pl_hfp_batt_line_has_apple_battery("AT+XAPL=ab-cd-01,6"));
    CHECK(pl_hfp_batt_may_retry(0) && pl_hfp_batt_may_retry(2) && !pl_hfp_batt_may_retry(3));
    printf("ok: %d checks\n", g_checks);
    return 0;
}
