#include "stack_guard.h"

#ifdef PL_DEBUG_REMOTE
#include "pico/stdlib.h"
#include "hardware/sync.h"

static volatile uint32_t s_core1_req;

// Each frame writes a 64-byte pad so the optimiser cannot turn the recursion
// into a loop; the post-call use defeats tail-call elimination.
static uint32_t __attribute__((noinline)) pl_stk_recurse(uint32_t n) {
    volatile uint32_t pad[16];
    for (uint32_t i = 0; i < 16u; i++) {
        pad[i] = n + i;
    }
    uint32_t r = pl_stk_recurse(n + 1u);
    return r + pad[n & 15u];
}

void pl_stktest_start(uint32_t core) {
    if (core == 0u) {
        (void)pl_stk_recurse(0u); // does not return: MSPLIM faults, the reboot follows
    } else {
        s_core1_req = 1u;
        __dmb();
        __sev(); // wake core 1 out of its WFE park
    }
}

void pl_stktest_core1_poll(void) {
    if (s_core1_req != 0u) {
        s_core1_req = 0u;
        (void)pl_stk_recurse(0u);
    }
}
#endif
