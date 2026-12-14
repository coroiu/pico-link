// Starvation episode accounting for pl_a2dp_fill() (beads pico-link-rzqd,
// pico-link-c533). Pure, so it is host-tested (tests/test_starve_logic.c).
//
// Two different spans:
//   - streak: consecutive starved calls. Its duration feeds starved_us.
//   - episode: what underrun_events counts (BUF STARVED). It opens on a
//     starved call and closes only on a non-starved call that sees the ring
//     back at end_fill_bytes. A slow refill alternates tiny arrivals with
//     empty polls; without the threshold each pair counts a new episode.
//
// No explicit reset across streams: PRIMING fills the ring to its target, so
// the first call of a new stream closes an episode left open by the last one.
// That keeps this state private to the one context that runs pl_a2dp_fill().
#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef struct {
    bool episode_open;
    uint64_t streak_start_us;
} pl_starve_state_t;

typedef struct {
    bool new_episode;   // count one underrun event
    uint32_t streak_us; // duration of the streak that just ended, else 0
} pl_starve_result_t;

// Half the target fill: well above what one encode unit plus a producer gap
// can swing, and below where a healthy ring rests (the servo holds target).
static inline uint32_t pl_starve_end_fill_bytes(uint32_t target_fill_bytes) {
    return target_fill_bytes / 2u;
}

// silent_ticks is the number of starved calls in the current streak BEFORE
// this one (the caller owns it: the host-silent auto-pause reads it too).
static inline pl_starve_result_t pl_starve_step(
    pl_starve_state_t *st, bool starved, uint32_t silent_ticks, uint32_t fill_bytes, uint32_t end_fill_bytes, uint64_t now_us
) {
    pl_starve_result_t r = {false, 0};
    if (starved) {
        if (silent_ticks == 0) {
            st->streak_start_us = now_us;
        }
        r.new_episode = !st->episode_open;
        st->episode_open = true;
    } else {
        if (silent_ticks != 0) {
            r.streak_us = (uint32_t)(now_us - st->streak_start_us);
        }
        if (fill_bytes >= end_fill_bytes) {
            st->episode_open = false;
        }
    }
    return r;
}
