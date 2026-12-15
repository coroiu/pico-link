// Debug-remote STKTEST support (bead pico-link-fl24.4): recurse on a chosen
// core until MSPLIM faults, to prove the overflow-safe fault path on hardware.
#ifndef PL_STACK_GUARD_H
#define PL_STACK_GUARD_H

#include <stdint.h>

#ifdef PL_DEBUG_REMOTE
// core 0: recurses on the calling (main) stack and never returns. core 1: sets a
// request that core 1's loop (pl_stktest_core1_poll) services, then wakes it.
void pl_stktest_start(uint32_t core);
// Called every iteration of core 1's loop; recurses on core 1's stack if requested.
void pl_stktest_core1_poll(void);
#endif

#endif
