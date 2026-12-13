// Host test for src/hfp_batt_decode.h (bead pico-link-6cd0.7).
// cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_hfp_batt_decode.c -o /tmp/t && /tmp/t (from repo root)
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

    // HFP_SUBEVENT_APPLE_BATTERY_LEVEL event layout. BTstack 1.6.2 emits the
    // 4-byte form with the level at [3] and no acl_handle; the generated
    // accessor reads [5], past the end. Both layouts must decode.
    {
        const uint8_t btstack_162[4] = {0xFC, 0x02, 0x3C, 7};       // len=2
        const uint8_t documented[6] = {0xFC, 0x04, 0x3C, 0x11, 0x00, 7}; // len=4
        const uint8_t truncated[3] = {0xFC, 0x02, 0x3C};
        CHECK(pl_hfp_batt_apple_event_level(btstack_162, 4) == 7);
        CHECK(pl_hfp_batt_apple_event_level(documented, 6) == 7);
        CHECK(pl_hfp_batt_apple_event_level(truncated, 3) == PL_HFP_APPLE_LEVEL_ABSENT);
        CHECK(pl_hfp_batt_apple_event_level(0, 4) == PL_HFP_APPLE_LEVEL_ABSENT);
        // The real failing capture: AT+IPHONEACCEV=1,1,0 -> raw 0 -> 10%.
        const uint8_t zero_level[4] = {0xFC, 0x02, 0x3C, 0};
        CHECK(pl_hfp_batt_apple_event_level(zero_level, 4) == 0);
        CHECK(pl_hfp_batt_decode_apple(
                  (uint8_t)pl_hfp_batt_apple_event_level(zero_level, 4)) == 10);
    }
    // Teardown decisions (pico-link-6cd0.8).
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_GONE, 0, 0, 0) == PL_HFP_REAP_DONE);
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_SDP, 0, 0, 0) == PL_HFP_REAP_DROP);
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_OPENING, 0, 0, 0) == PL_HFP_REAP_WAIT);
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_OPEN, 0, 0, 1) == PL_HFP_REAP_CLOSE);
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_OPEN, 1, 1, 1) == PL_HFP_REAP_CLOSE);
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_GONE, 1, 1, 0) == PL_HFP_REAP_DONE);
    // after a close was issued, a different context is a new connection
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_OPEN, 1, 1, 2) == PL_HFP_REAP_DONE);
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_SDP, 1, 1, 0) == PL_HFP_REAP_DONE);
    CHECK(pl_hfp_batt_reap_action(PL_HFP_PHASE_OPENING, 1, 1, 0) == PL_HFP_REAP_DONE);
    CHECK(pl_hfp_batt_may_retry(0) && pl_hfp_batt_may_retry(2) && !pl_hfp_batt_may_retry(3));
    // Async SLC failure -> retry decision (no_hfp, a2dp_up, tries_used).
    CHECK(pl_hfp_batt_slc_fail_action(1, 1, 0) == PL_HFP_SLC_FAIL_GIVE_UP); // SDP_SERVICE_NOT_FOUND
    CHECK(pl_hfp_batt_slc_fail_action(0, 0, 0) == PL_HFP_SLC_FAIL_GIVE_UP); // a2dp down
    CHECK(pl_hfp_batt_slc_fail_action(0, 1, 0) == PL_HFP_SLC_FAIL_RETRY);
    CHECK(pl_hfp_batt_slc_fail_action(0, 1, 1) == PL_HFP_SLC_FAIL_RETRY);
    CHECK(pl_hfp_batt_slc_fail_action(0, 1, 2) == PL_HFP_SLC_FAIL_GIVE_UP); // 3rd failure: budget spent
    CHECK(pl_hfp_batt_slc_fail_action(0, 1, 7) == PL_HFP_SLC_FAIL_GIVE_UP);
    // Legacy-SCO gate (hfp_audio.c): 0x00 legacy dropped, 0x02 eSCO kept.
    CHECK(pl_hfp_sco_link_is_legacy(0x00));
    CHECK(!pl_hfp_sco_link_is_legacy(0x02));
    CHECK(!pl_hfp_sco_link_is_legacy(0x01));
    printf("ok: %d checks\n", g_checks);
    return 0;
}
