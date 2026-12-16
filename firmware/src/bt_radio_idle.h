// "Is the classic radio idle" (bead pico-link-l838.15). A host-initiated
// connect/switch waits for every classic link to go before it pages. An LE
// link (the phone's Web Bluetooth control session) is NOT classic traffic and
// must stay up so the page can see the result, so it never counts. Pure, so it
// is host-tested (tests/test_bt_radio_idle.c).
#pragma once

#include <stdbool.h>
#include <stddef.h>

typedef enum {
    PL_RADIO_LINK_CLASSIC = 0, // BR/EDR ACL, including an outbound page in flight
    PL_RADIO_LINK_LE = 1,      // any LE connection
} pl_radio_link_kind_t;

static inline bool pl_bt_radio_idle(const pl_radio_link_kind_t *links, size_t count) {
    for (size_t i = 0; i < count; i++) {
        if (links[i] != PL_RADIO_LINK_LE) {
            return false;
        }
    }
    return true;
}
