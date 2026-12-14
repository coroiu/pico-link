// Bead pico-link-2tc2.5: host test for the real a2dp_payload.h.
// Build (repo root): cc -I firmware/src -o /tmp/t firmware/tests/test_a2dp_usable_payload.c && /tmp/t
#include <assert.h>
#include <stdio.h>
#include "a2dp_payload.h"
int main(void) {
    // No cap (SBC, LDAC): negotiated size minus header, as before.
    assert(pl_a2dp_usable_payload(883, 1, 0) == 882);
    assert(pl_a2dp_usable_payload(1, 1, 0) == 0);
    assert(pl_a2dp_usable_payload(0, 1, 0) == 0);
    assert(pl_a2dp_usable_payload(-1, 0, 672) == 0);
    // Cap below the MTU wins; the MTU wins when smaller.
    assert(pl_a2dp_usable_payload(1000, 0, 672) == 672);
    assert(pl_a2dp_usable_payload(672, 0, 672) == 672);
    assert(pl_a2dp_usable_payload(600, 0, 672) == 600);
    // The cap applies to audio bytes, after the header is reserved.
    assert(pl_a2dp_usable_payload(1000, 1, 648) == 648);
    assert(pl_a2dp_usable_payload(648, 1, 648) == 647);
    // aptX: 6 blocks of 112 B; aptX HD: 4 blocks of 162 B.
    assert(pl_a2dp_usable_payload(1000, 0, 672) / 112 == 6);
    assert(pl_a2dp_usable_payload(1000, 0, 648) / 162 == 4);
    // Self-packetising fit (LDAC: 661 audio bytes + 1 header byte).
    assert(pl_a2dp_self_packet_fits(662, 1, 661));
    assert(!pl_a2dp_self_packet_fits(661, 1, 661));
    assert(!pl_a2dp_self_packet_fits(0, 1, 661));
    // An L2CAP MTU of 679, less the 12-byte RTP header, still fits.
    assert(pl_a2dp_self_packet_fits(679 - 12, 1, 661));
    // Fixed-size rows declare 0 and always fit.
    assert(pl_a2dp_self_packet_fits(0, 1, 0));
    puts("ok");
    return 0;
}
