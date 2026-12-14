// What core1's encoder loop credits to the sample clock each RUNNING
// iteration (beads pico-link-rzqd, pico-link-3vhl). Pure, so it is
// host-tested (tests/test_core1_tick_logic.c).
//
// Nothing is credited on the entry edge into RUNNING (the gap is the WFE
// park) or across a gap no running loop produces: a flash write parks core1
// in the lockout IRQ, and core0 has interrupts off then, so no PCM arrived
// for that time either. The gap is measured here, not taken from
// flash_lockout's counters: those bump before core1 is parked, so core1 can
// see the new count one iteration before the pause.
#pragma once

#include <stdbool.h>
#include <stdint.h>

// Above any running iteration (fill is bounded by the 5 ms quiesce budget,
// plus one compose strip) and below a flash sector erase (tens of ms).
#define PL_CORE1_TICK_MAX_GAP_US 10000u

// Always moves the clock to now_us. Returns the microseconds to credit.
static inline uint32_t pl_core1_tick_elapsed_us(uint64_t *last_tick_us, uint64_t now_us, bool entering_running) {
    uint64_t gap = now_us - *last_tick_us;
    *last_tick_us = now_us;
    if (entering_running || gap > PL_CORE1_TICK_MAX_GAP_US) {
        return 0;
    }
    return (uint32_t)gap;
}
