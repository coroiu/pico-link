// When to page again after status 0x0b, "ACL connection already exists" (bead
// pico-link-g40i.5 F3). After a reboot that dropped no link, the peer holds the
// old one until its supervision timeout runs out, so retry until a bit past it.
// Pure, so it is host-tested (tests/test_acl_retry_logic.c).
#pragma once

#include <stdint.h>

#include "bt_wedge_logic.h" // pl_bt_supervision_ms

#define PL_ACL_RETRY_MARGIN_MS 5000u
// Assumed when supervision is unknown or disabled (the spec default, 0x7D00).
#define PL_ACL_RETRY_DEFAULT_SUPERVISION_MS 20000u
// A retry is never scheduled closer than this to the failure it follows.
#define PL_ACL_RETRY_MIN_GAP_MS 500u
// Once the headset has paged us itself, the old link is gone.
#define PL_ACL_RETRY_AFTER_INBOUND_MS 500u

// Delay before the next retry, `elapsed_ms` after the first 0x0b of this
// attempt. 0 = give up and report the failure.
static inline uint32_t pl_acl_retry_delay_ms(uint32_t elapsed_ms, uint16_t supervision_slots) {
    static const uint32_t at_ms[] = {1500u, 3000u, 5000u, 8000u, 12000u, 17000u, 23000u};
    uint32_t supervision = supervision_slots != 0 ? pl_bt_supervision_ms(supervision_slots)
                                                  : PL_ACL_RETRY_DEFAULT_SUPERVISION_MS;
    for (unsigned i = 0; i < sizeof(at_ms) / sizeof(at_ms[0]); i++) {
        if (at_ms[i] >= elapsed_ms + PL_ACL_RETRY_MIN_GAP_MS) {
            return at_ms[i] <= supervision + PL_ACL_RETRY_MARGIN_MS ? at_ms[i] - elapsed_ms : 0u;
        }
    }
    return 0u;
}
