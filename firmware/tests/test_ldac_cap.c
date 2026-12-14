// Bead pico-link-6r79.4: host test for the real ldac_cap.h.
// Build (repo root): cc -I firmware/src -o /tmp/t firmware/tests/test_ldac_cap.c && /tmp/t
#include <assert.h>
#include <stdio.h>
#include "ldac_cap.h"
int main(void) {
    assert(pl_ldac_min_rung_for_cap(0) == 0);    // unlimited (Pimoroni)
    assert(pl_ldac_min_rung_for_cap(990) == 0);
    assert(pl_ldac_min_rung_for_cap(660) == 1);
    assert(pl_ldac_min_rung_for_cap(492) == 2);
    assert(pl_ldac_min_rung_for_cap(396) == 3);
    assert(pl_ldac_min_rung_for_cap(330) == 4);  // custom board
    assert(pl_ldac_min_rung_for_cap(200) == 4);
    puts("ok");
    return 0;
}
