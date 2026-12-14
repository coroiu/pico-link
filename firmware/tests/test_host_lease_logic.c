// Bead pico-link-t2js: the host lease across a GAP inquiry.
//
// Build + run:
//   cc -std=c11 -I firmware/src firmware/tests/test_host_lease_logic.c \
//      -o /tmp/test_host_lease_logic && /tmp/test_host_lease_logic
#include <assert.h>
#include <stdio.h>

#include "host_lease_logic.h"

#define S 1000000ull

int main(void) {
    pl_host_lease_t l = {0, 0};

    // No inquiry: 2 s of silence ends it.
    pl_host_lease_track(&l, false, 11 * S);
    assert(!pl_host_lease_lapsed(&l, 10 * S, 12 * S));
    assert(pl_host_lease_lapsed(&l, 10 * S, 12 * S + 1));

    // A full inquiry with no SETUP at all does not end it.
    for (uint64_t t = 20 * S; t <= 30 * S + S / 4; t += S / 10) {
        pl_host_lease_track(&l, true, t);
        assert(!pl_host_lease_lapsed(&l, 20 * S, t));
    }
    // A page that is gone loses it 2 s after the inquiry ends.
    pl_host_lease_track(&l, false, 31 * S);
    assert(!pl_host_lease_lapsed(&l, 20 * S, 31 * S));
    assert(pl_host_lease_lapsed(&l, 20 * S, 33 * S));

    // An inquiry that never completes stops holding after the cap.
    l = (pl_host_lease_t){0, 0};
    uint64_t t = 100 * S;
    for (; t < 130 * S; t += S / 10) {
        pl_host_lease_track(&l, true, t);
        if (pl_host_lease_lapsed(&l, 100 * S, t)) {
            break;
        }
    }
    assert(t > 116 * S && t < 118 * S);

    puts("host_lease_logic: ok");
    return 0;
}
