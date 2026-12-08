// Pico Link firmware -- host-buildable test for the PCM ring's target and
// trim logic (beads pico-link-f7np, pico-link-1015). LINKS the REAL
// firmware/src/pcm_ring.c.
//
// Build + run (same convention as test_pcm_ring_cross_core.c):
//   mkdir -p /tmp/hostinc/hardware
//   printf 'static inline void __dmb(void) { __sync_synchronize(); }\n' \
//     > /tmp/hostinc/hardware/sync.h
//   cc -std=c11 -Wall -Wextra -I firmware/src -I /tmp/hostinc \
//      firmware/tests/test_pcm_trim.c firmware/src/pcm_ring.c \
//      -o /tmp/test_pcm_trim && /tmp/test_pcm_trim
#include <assert.h>
#include <stdio.h>

#include "pcm_ring.h"

static void test_priming_target(void) {
    // LDAC, 10 frames of 128 samples: 5120+192 = 5312, under the floor. The
    // value is a function of the packet size only, so a reconnect gets what a
    // fresh boot gets.
    assert(pl_pcm_priming_target_bytes(10u * 128u * 4u) == PL_PCM_TARGET_FILL_BYTES);
    assert(pl_pcm_priming_target_bytes(0u) == PL_PCM_TARGET_FILL_BYTES);
    assert(pl_pcm_priming_target_bytes(7000u) == 7192u);
    assert(pl_pcm_priming_target_bytes(20000u) == PL_PCM_RING_CAPACITY / 4u);
    printf("ok:   priming target depends on packet size only\n");
}

int main(void) {
    test_priming_target();
    printf("PASS\n");
    return 0;
}
