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
    assert(pl_pcm_priming_target_bytes(20000u) == pl_pcm_capacity_bytes() / 4u);
    printf("ok:   priming target depends on packet size only\n");
}

// A 1ms-step model of the stream: the host pushes 192B/ms into the real ring,
// the radio drains 0 (stalled), 1 (nominal) or 2 (catching up) times that, and every 11ms (the media tick) the
// real overflow decision runs and a due trim is applied.
#define TICK_US 11000u
static uint8_t s_pcm[192];
static pl_pcm_overflow_trim_t s_trim;
static uint64_t s_now_us = 10000000u;
static uint64_t s_last_trim_us;
static uint32_t s_trims;

static void sim_start(void) {
    pl_pcm_reset();
    pl_pcm_overflow_trim_reset(&s_trim, pl_pcm_overrun_frames());
    for (uint32_t i = 0; i < PL_PCM_TARGET_FILL_BYTES / sizeof(s_pcm); i++) {
        pl_pcm_push(s_pcm, sizeof(s_pcm));
    }
    s_last_trim_us = 0;
    s_trims = 0;
}

static void sim_run(uint32_t ms, int host_sends, int drain_rate) {
    uint8_t out[192];
    for (uint32_t i = 0; i < ms; i++) {
        s_now_us += 1000u;
        if (host_sends) {
            pl_pcm_push(s_pcm, sizeof(s_pcm));
        }
        for (int r = 0; r < drain_rate; r++) {
            pl_pcm_read(out, sizeof(out));
        }
        if (s_now_us % TICK_US == 0u &&
            pl_pcm_overflow_trim_due(&s_trim, pl_pcm_overrun_frames(), pl_pcm_fill_bytes(), PL_PCM_TARGET_FILL_BYTES,
                                     s_now_us, s_last_trim_us)) {
            if (s_last_trim_us != 0) {
                assert(s_now_us - s_last_trim_us > PL_PCM_OVERFLOW_TRIM_MIN_INTERVAL_US);
            }
            s_last_trim_us = s_now_us;
            s_trims++;
            pl_pcm_trim_to(PL_PCM_TARGET_FILL_BYTES);
        }
    }
}

static void test_delay_removed_after_overflow(void) {
    sim_start();
    sim_run(300, 1, 0); // radio stall long enough to fill the ring
    // Radio back at exactly nominal rate: nothing but a trim can remove delay.
    sim_run(520, 1, 1);
    assert(s_trims >= 1);
    assert(pl_pcm_fill_bytes() <= PL_PCM_TARGET_FILL_BYTES + PL_PCM_TRIM_BAND_BYTES);
    printf("ok:   overflow delay removed within the lockout (%u trims)\n", s_trims);
}

static void test_sustained_stall_is_rate_limited(void) {
    sim_start();
    sim_run(5000, 1, 0);
    assert(s_trims >= 5 && s_trims <= 10); // never more than two a second
    sim_run(520, 1, 1);
    assert(pl_pcm_fill_bytes() <= PL_PCM_TARGET_FILL_BYTES + PL_PCM_TRIM_BAND_BYTES);
    printf("ok:   5s stall: %u trims, then back to target\n", s_trims);
}

// pre.log: many short grant gaps (max 37ms), ring-dry episodes, and now and
// then a gap long enough to fill the ring.
static void test_pre_log_like_starvation(void) {
    sim_start();
    for (int i = 0; i < 156; i++) {
        sim_run(37, 1, 0);
        sim_run(37, 1, 2); // credit catch-up drains the backlog
        sim_run(200, 1, 1);
    }
    assert(s_trims == 0); // short stalls never overflow
    sim_start();
    for (int i = 0; i < 20; i++) {
        sim_run(20, 0, 1); // host gap: the ring runs low or dry
        sim_run(200, 1, 1);
    }
    assert(s_trims == 0);
    sim_start();
    for (int i = 0; i < 5; i++) {
        sim_run(250, 1, 0);
        sim_run(20, 0, 1);
        sim_run(1000, 1, 1);
        // Includes the audio that piled up again after the mid-stall cut.
        assert(pl_pcm_fill_bytes() <= PL_PCM_TARGET_FILL_BYTES + PL_PCM_TRIM_BAND_BYTES);
    }
    assert(s_trims == 10); // mid-stall cut plus one clean-up per episode
    printf("ok:   pre.log-like starvation: long gaps trimmed back, short ones never trim\n");
}

static void test_overflow_trim_gates(void) {
    pl_pcm_overflow_trim_t t;
    const uint32_t target = PL_PCM_TARGET_FILL_BYTES;
    const uint32_t full = pl_pcm_capacity_bytes() - 4u;
    pl_pcm_overflow_trim_reset(&t, 100u); // overflows before stream start
    assert(!pl_pcm_overflow_trim_due(&t, 100u, full, target, 10000000u, 0u));
    // Pending through the lockout after a recent trim, then due.
    assert(!pl_pcm_overflow_trim_due(&t, 101u, full, target, 10000000u, 9900000u));
    assert(pl_pcm_overflow_trim_due(&t, 101u, full, target, 10400001u, 9900000u));
    // Back at target once the lockout ran out: episode closed, so a later
    // high fill is left to the ordinary EMA trips.
    assert(!pl_pcm_overflow_trim_due(&t, 101u, target, target, 11000000u, 10400001u));
    assert(!pl_pcm_overflow_trim_due(&t, 101u, full, target, 20000000u, 10400001u));
    // Drained on its own: forgotten, not fired later.
    assert(!pl_pcm_overflow_trim_due(&t, 102u, target, target, 20000000u, 0u));
    assert(!pl_pcm_overflow_trim_due(&t, 102u, full, target, 21000000u, 0u));
    printf("ok:   overflow trim gates\n");
}

static void test_start_overshoot_trim(void) {
    sim_start();
    sim_run(30, 1, 0); // START round trip
    assert(pl_pcm_trim_to(PL_PCM_TARGET_FILL_BYTES) == 30u * 48u);
    assert(pl_pcm_fill_bytes() == PL_PCM_TARGET_FILL_BYTES);
    printf("ok:   start overshoot trimmed to target\n");
}

int main(void) {
    test_priming_target();
    test_delay_removed_after_overflow();
    test_sustained_stall_is_rate_limited();
    test_pre_log_like_starvation();
    test_overflow_trim_gates();
    test_start_overshoot_trim();
    printf("PASS\n");
    return 0;
}
