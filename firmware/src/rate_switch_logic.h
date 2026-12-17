// Bead pico-link-f1rf.16.2 (H1; design .planning/design/2026-12-17-hires-as-setting.md
// sec 3): pure state for the runtime ring-rate switch, header only so a host test
// can include the real code.
//
// Who does what:
//  - The USB control callback (worker IRQ, core0) calls pl_rate_sw_latch() with the
//    rate the host just selected. It touches nothing else: no ring access, no
//    BTstack. From that instant pl_rate_sw_switching() is true and the ISR push
//    path drops packets (counted), because they may belong to either rate.
//  - The superloop (core0 thread context) calls pl_rate_sw_take(); a non-zero
//    answer is a rate to apply: quiesce core1, flush the ring, set the ring rate,
//    reset converter/servo/clock-ref, re-prime (a2dp.c pl_a2dp_apply_ring_rate()).
//    It then calls pl_rate_sw_done(), which re-opens the push path.
//
// Sequence numbers, not a pending flag: the latch runs in an IRQ that can preempt
// the superloop between its read and its clear, so a flag would lose a second
// change that arrives mid-apply. Here a second latch bumps req_seq again, take()
// sees seq != done_seq after the apply and the loop runs once more.
#ifndef PL_RATE_SWITCH_LOGIC_H
#define PL_RATE_SWITCH_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

typedef struct {
    // Written by the latch (IRQ), read by the superloop.
    volatile uint32_t req_hz;
    volatile uint32_t req_seq;
    // Superloop-owned.
    volatile uint32_t done_seq;
    volatile uint32_t cur_hz; // the rate the ring is applied at (0 = not yet seeded)
    // Counters (cumulative, never reset).
    volatile uint32_t switches;       // applied rate changes
    volatile uint32_t same_rate;      // latch/take that named the rate already applied
    volatile uint32_t rejected;       // latch named a rate that is not 48000 / 96000
    volatile uint32_t drops;          // USB packets dropped while switching (bumped by the ISR push path)
    volatile uint32_t last_gap_ms;    // apply -> re-primed, last switch (= idle + prime)
    volatile uint32_t max_gap_ms;
    volatile uint32_t last_host_idle_ms; // apply -> first post-switch USB packet (host-owned)
    volatile uint32_t max_host_idle_ms;
    volatile uint32_t last_fw_prime_ms;  // first post-switch packet -> primed (firmware side)
    volatile uint32_t max_fw_prime_ms;
} pl_rate_sw_t;

static inline bool pl_rate_sw_valid_hz(uint32_t hz) {
    return hz == 48000u || hz == 96000u;
}

// Seed the applied rate (boot: the ring rate main() set). Thread context, once.
static inline void pl_rate_sw_init(pl_rate_sw_t *st, uint32_t applied_hz) {
    st->req_hz = applied_hz;
    st->req_seq = 0u;
    st->done_seq = 0u;
    st->cur_hz = applied_hz;
}

// IRQ-safe (single writer: the control callback). True when a switch to `hz` is
// now pending. A rate the ring is already at, with nothing pending, is a no-op:
// hosts re-send SET_CUR for the rate they already have all the time.
static inline bool pl_rate_sw_latch(pl_rate_sw_t *st, uint32_t hz) {
    if (!pl_rate_sw_valid_hz(hz)) {
        st->rejected++;
        return false;
    }
    if (st->req_seq == st->done_seq && hz == st->cur_hz) {
        st->same_rate++;
        return false;
    }
    st->req_hz = hz;
    __atomic_thread_fence(__ATOMIC_RELEASE); // hz visible before the seq that publishes it
    st->req_seq = st->req_seq + 1u;
    return true;
}

// True from the latch until pl_rate_sw_done(): the ISR push path drops.
static inline bool pl_rate_sw_switching(const pl_rate_sw_t *st) {
    return st->req_seq != st->done_seq;
}

// Superloop: the rate to apply now, or 0 when there is nothing to do. `*seq` is
// the sequence number to hand back to pl_rate_sw_done(). A request that names the
// rate already applied (change and change-back before the superloop ran) is
// retired here and answers 0.
static inline uint32_t pl_rate_sw_take(pl_rate_sw_t *st, uint32_t *seq) {
    const uint32_t s = st->req_seq;
    if (s == st->done_seq) {
        return 0u;
    }
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
    const uint32_t hz = st->req_hz;
    if (hz == st->cur_hz) {
        st->done_seq = s;
        st->same_rate++;
        return 0u;
    }
    *seq = s;
    return hz;
}

// Superloop: the apply for `seq` finished (ring now at `hz`). Re-opens the push
// path unless a newer latch arrived meanwhile (then switching stays true and the
// next take() returns the newer rate).
static inline void pl_rate_sw_done(pl_rate_sw_t *st, uint32_t seq, uint32_t hz) {
    st->cur_hz = hz;
    st->switches++;
    __atomic_thread_fence(__ATOMIC_RELEASE);
    st->done_seq = seq;
}

// A switch completed its re-prime. The host's alt-0 idle + stream restart is host-owned
// (about 0.8 s on macOS); only the priming cushion after the first packet is ours.
// gap_ms is kept as the sum.
static inline void pl_rate_sw_note_gap(pl_rate_sw_t *st, uint32_t host_idle_ms, uint32_t fw_prime_ms) {
    const uint32_t gap_ms = host_idle_ms + fw_prime_ms;
    st->last_gap_ms = gap_ms;
    st->last_host_idle_ms = host_idle_ms;
    st->last_fw_prime_ms = fw_prime_ms;
    if (gap_ms > st->max_gap_ms) {
        st->max_gap_ms = gap_ms;
    }
    if (host_idle_ms > st->max_host_idle_ms) {
        st->max_host_idle_ms = host_idle_ms;
    }
    if (fw_prime_ms > st->max_fw_prime_ms) {
        st->max_fw_prime_ms = fw_prime_ms;
    }
}

// Re-prime give-up: the host went away after the switch. Real switches measured 0.8 s on
// macOS, so this must sit well above that (a slower host must not re-arm an unprimed ring).
#define PL_A2DP_RATE_REPRIME_TIMEOUT_US 3000000u

#endif
