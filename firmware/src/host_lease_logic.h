// The host lease (design .planning/design/2026-09-27-iface6-eq-management-protocol.md
// sec 7 and 13.6), pure so the host can test it (tests/test_host_lease_logic.c).
//
// The lease is renewed by every iface-6 SETUP. While a GAP inquiry runs, EP0
// stalls the page's requests (bead pico-link-t2js), so silence then proves
// nothing: the lease is suspended for the inquiry and counts again from its end.
// A page that is really gone still loses the lease: the inquiry ends by itself
// (about 10 s) and the normal 2 s follow.
#ifndef PL_HOST_LEASE_LOGIC_H
#define PL_HOST_LEASE_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#define PL_HOST_LEASE_US (2ull * 1000ull * 1000ull)
// Longest suspension for one inquiry, in case its completion never arrives.
#define PL_HOST_LEASE_INQUIRY_MAX_US (15ull * 1000ull * 1000ull)

typedef struct {
    uint64_t inquiry_start_us; // 0 = no inquiry running
    uint64_t held_until_us;    // last time the inquiry held the lease
} pl_host_lease_t;

// Call every loop iteration, whether or not the lease already expired.
static inline void pl_host_lease_track(pl_host_lease_t *l, bool inquiry_active, uint64_t now_us) {
    if (!inquiry_active) {
        l->inquiry_start_us = 0;
        return;
    }
    if (l->inquiry_start_us == 0) {
        l->inquiry_start_us = now_us;
    }
    if (now_us - l->inquiry_start_us < PL_HOST_LEASE_INQUIRY_MAX_US) {
        l->held_until_us = now_us;
    }
}

static inline bool pl_host_lease_lapsed(const pl_host_lease_t *l, uint64_t last_setup_us, uint64_t now_us) {
    const uint64_t from = l->held_until_us > last_setup_us ? l->held_until_us : last_setup_us;
    return now_us - from > PL_HOST_LEASE_US;
}

#endif // PL_HOST_LEASE_LOGIC_H
