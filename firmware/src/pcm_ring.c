// Pico Link firmware -- PCM ring implementation. See pcm_ring.h's module
// doc for ownership rules; this file just implements them.
#include "pcm_ring.h"

#include <string.h>

#include "hardware/sync.h" // __dmb() -- see pcm_ring.h's module doc on why
                            // ordering barriers replace the old IRQ-nesting
                            // argument once the consumer can be core1.

// Capacity in use (a power of two, <= PL_PCM_RING_STORAGE) is chosen by
// pl_pcm_set_rate_hz(); masking replaces modulo for both indexing and the
// wraparound distance computation (head - tail) & s_mask. Both values are
// written only by pl_pcm_set_rate_hz(): at boot, or (f1rf.16.2) on a host rate
// change while the producer drops and the consumer is quiesced (see its contract
// in pcm_ring.h), so plain loads are safe.
#define PL_PCM_BYTES_PER_MS_96K (PL_PCM_RATE_96K_HZ * PL_PCM_FRAME_BYTES / 1000u)

_Static_assert((PL_PCM_RING_CAPACITY_48K & (PL_PCM_RING_CAPACITY_48K - 1u)) == 0u &&
                   (PL_PCM_RING_CAPACITY_96K & (PL_PCM_RING_CAPACITY_96K - 1u)) == 0u,
               "ring capacities must be powers of two");
_Static_assert(PL_PCM_RING_CAPACITY_96K <= PL_PCM_RING_STORAGE && PL_PCM_RING_CAPACITY_48K <= PL_PCM_RING_STORAGE,
               "ring capacity exceeds the static storage");
_Static_assert((PL_PCM_RING_CAPACITY_96K % PL_PCM_FRAME_BYTES) == 0u, "capacity must be a whole number of frames");
// The priming cap is capacity/4 and must never undercut the 30 ms floor, per
// supported rate (design sec 2b): 5760 <= 8192 at 48k, 11520 <= 16384 at 96k.
_Static_assert(PL_PCM_TARGET_FILL_MS * PL_PCM_BYTES_PER_MS_48K <= PL_PCM_RING_CAPACITY_48K / 4u,
               "48 kHz priming cap is below the 30 ms floor");
_Static_assert(PL_PCM_TARGET_FILL_MS * PL_PCM_BYTES_PER_MS_96K <= PL_PCM_RING_CAPACITY_96K / 4u,
               "96 kHz priming cap is below the 30 ms floor");

// SRAM, not PSRAM -- see pcm_ring.h.
static uint8_t s_ring[PL_PCM_RING_STORAGE];
static volatile uint32_t s_capacity = PL_PCM_RING_CAPACITY_48K;
static volatile uint32_t s_mask = PL_PCM_RING_CAPACITY_48K - 1u;
static volatile uint32_t s_head; // producer-owned; index into s_ring, [0, s_capacity)
static volatile uint32_t s_tail; // consumer-owned; index into s_ring, [0, s_capacity)
static volatile uint32_t s_overrun_frames;
static volatile uint32_t s_misaligned;
// Bead pico-link-fhf: runtime target-fill setpoint, single aligned 32-bit
// word so a producer/consumer/thread-context read while a2dp.c's setter
// writes it cannot tear. See pcm_ring.h's doc comment for why this lives
// here rather than in a2dp.h.
static volatile uint32_t s_target_fill_bytes = PL_PCM_TARGET_FILL_BYTES;
// Bead pico-link-f1rf.3: ring rate. One aligned word each; written only by
// pl_pcm_set_rate_hz() (thread context, before streaming).
static volatile uint32_t s_rate_hz = PL_PCM_RATE_48K_HZ;
static volatile uint32_t s_bytes_per_ms = PL_PCM_BYTES_PER_MS_48K;

uint32_t pl_pcm_capacity_bytes(void) {
    return s_capacity;
}

uint32_t pl_pcm_rate_hz(void) {
    return s_rate_hz;
}

uint32_t pl_pcm_bytes_per_ms(void) {
    return s_bytes_per_ms;
}

uint32_t pl_pcm_floor_target_bytes(void) {
    return PL_PCM_TARGET_FILL_MS * s_bytes_per_ms;
}

uint32_t pl_pcm_trim_band_bytes(void) {
    return PL_PCM_TRIM_BAND_MS * s_bytes_per_ms;
}

bool pl_pcm_set_rate_hz(uint32_t hz) {
    if (hz != PL_PCM_RATE_48K_HZ && hz != PL_PCM_RATE_96K_HZ) {
        return false;
    }
    // Re-home the indices first: a stray consumer read mid-switch then sees an
    // empty ring rather than indices outside the new mask.
    s_head = 0u;
    s_tail = 0u;
    __dmb();
    s_rate_hz = hz;
    s_capacity = hz == PL_PCM_RATE_96K_HZ ? PL_PCM_RING_CAPACITY_96K : PL_PCM_RING_CAPACITY_48K;
    s_mask = s_capacity - 1u;
    s_head = 0u; // re-home under the new mask (both sides are out of the ring, see pcm_ring.h)
    s_tail = 0u;
    __dmb();
    s_bytes_per_ms = hz * PL_PCM_FRAME_BYTES / 1000u;
    s_target_fill_bytes = pl_pcm_floor_target_bytes();
    return true;
}

void pl_pcm_push(const uint8_t *data, uint32_t len) {
    if (len == 0) {
        return;
    }
    if ((len % PL_PCM_FRAME_BYTES) != 0u) {
        // Reject wholesale -- see pcm_ring.h's doc comment on why a partial
        // accept is worse than a full reject.
        s_misaligned++;
        return;
    }

    uint32_t head = s_head; // producer's own index; only this side writes it
    uint32_t tail = s_tail; // single aligned word read of the consumer's index; safe without a lock

    // Capacity-1 usable, same convention as input.c/bt.c's rings: one slot
    // stays permanently empty so a full ring is distinguishable from an
    // empty one without a separate flag.
    uint32_t used = (head - tail) & s_mask;
    uint32_t free_bytes = (s_capacity - 1u) - used;
    // Keep the usable region frame-aligned so `used` stays a multiple of
    // PL_PCM_FRAME_BYTES on both sides.
    free_bytes -= free_bytes % PL_PCM_FRAME_BYTES;

    uint32_t accept_bytes = len;
    if (accept_bytes > free_bytes) {
        // Overflow: keep the front of this batch (already-elapsed audio),
        // drop the NEWEST whole frames at the end of it, and count them.
        // Never touch `tail` -- see pcm_ring.h's doc comment.
        uint32_t dropped_bytes = accept_bytes - free_bytes;
        s_overrun_frames += dropped_bytes / PL_PCM_FRAME_BYTES;
        accept_bytes = free_bytes;
    }
    if (accept_bytes == 0) {
        return;
    }

    uint32_t head_idx = head & s_mask;
    uint32_t first_chunk = s_capacity - head_idx;
    if (first_chunk > accept_bytes) {
        first_chunk = accept_bytes;
    }
    memcpy(&s_ring[head_idx], data, first_chunk);
    if (accept_bytes > first_chunk) {
        memcpy(&s_ring[0], data + first_chunk, accept_bytes - first_chunk);
    }

    // Publish-after-write: make the memcpy's stores visible to the other
    // core BEFORE the index update that tells it there is new data to
    // read. Without this a core1 consumer could observe the new `s_head`
    // and read stale/torn bytes out of s_ring -- the two are otherwise
    // unordered with respect to each other across cores.
    __dmb();
    s_head = (head + accept_bytes) & s_mask;
}

uint32_t pl_pcm_read(uint8_t *out, uint32_t max) {
    max -= max % PL_PCM_FRAME_BYTES;
    if (max == 0) {
        return 0;
    }

    uint32_t tail = s_tail; // consumer's own index; only this side writes it
    uint32_t head = s_head; // single aligned word read of the producer's index; safe without a lock

    uint32_t used = (head - tail) & s_mask;
    uint32_t n = used < max ? used : max;
    n -= n % PL_PCM_FRAME_BYTES;
    if (n == 0) {
        return 0;
    }

    // Read-after-acquire: `head` above is the signal that the producer's
    // memcpy into s_ring already happened (see the __dmb() at its publish
    // site in pl_pcm_push). Order that acquire read before this side's own
    // reads of s_ring so a core1 consumer cannot observe a fresh `head`
    // paired with stale bytes still in flight from the other core.
    __dmb();
    uint32_t tail_idx = tail & s_mask;
    uint32_t first_chunk = s_capacity - tail_idx;
    if (first_chunk > n) {
        first_chunk = n;
    }
    memcpy(out, &s_ring[tail_idx], first_chunk);
    if (n > first_chunk) {
        memcpy(out + first_chunk, &s_ring[0], n - first_chunk);
    }

    s_tail = (tail + n) & s_mask;
    return n;
}

uint32_t pl_pcm_fill_bytes(void) {
    uint32_t head = s_head;
    uint32_t tail = s_tail;
    return (head - tail) & s_mask;
}

uint32_t pl_pcm_reset(void) {
    // Consumer side only -- reads the producer's head, writes only its own
    // tail. Drops everything currently buffered. Bead pico-link-pbv (C2-6):
    // report how many whole frames that was, so the caller can count it.
    uint32_t head = s_head;
    uint32_t tail = s_tail;
    uint32_t used = (head - tail) & s_mask;
    s_tail = head;
    return used / PL_PCM_FRAME_BYTES;
}

uint32_t pl_pcm_trim_to(uint32_t target_bytes) {
    // Consumer side only -- same read-head/write-tail discipline as
    // pl_pcm_reset() above, just a partial drop instead of a full one.
    target_bytes -= target_bytes % PL_PCM_FRAME_BYTES;

    uint32_t head = s_head;
    uint32_t tail = s_tail;
    uint32_t used = (head - tail) & s_mask;
    if (used <= target_bytes) {
        return 0; // already at or under target -- the common case
    }

    uint32_t drop_bytes = used - target_bytes;
    s_tail = (tail + drop_bytes) & s_mask;
    return drop_bytes / PL_PCM_FRAME_BYTES;
}

uint32_t pl_pcm_overrun_frames(void) {
    return s_overrun_frames;
}

uint32_t pl_pcm_misaligned(void) {
    return s_misaligned;
}

uint32_t pl_pcm_priming_target_bytes(uint32_t one_packet_bytes) {
    uint32_t target = one_packet_bytes + s_bytes_per_ms; // plus one ISO packet (1 ms)
    uint32_t floor_bytes = pl_pcm_floor_target_bytes();
    if (target < floor_bytes) {
        target = floor_bytes;
    }
    if (target > s_capacity / 4u) {
        target = s_capacity / 4u;
    }
    return target;
}

void pl_pcm_overflow_trim_reset(pl_pcm_overflow_trim_t *t, uint32_t overrun_frames) {
    t->seen_overrun_frames = overrun_frames;
    t->active = false;
}

bool pl_pcm_overflow_trim_due(pl_pcm_overflow_trim_t *t, uint32_t overrun_frames, uint32_t fill_bytes,
                              uint32_t target_bytes, uint64_t now_us, uint64_t last_trim_us) {
    if (overrun_frames != t->seen_overrun_frames) {
        t->seen_overrun_frames = overrun_frames;
        t->active = true;
    }
    if (!t->active || now_us - last_trim_us <= PL_PCM_OVERFLOW_TRIM_MIN_INTERVAL_US) {
        return false;
    }
    if (fill_bytes <= target_bytes + pl_pcm_trim_band_bytes()) {
        t->active = false;
        return false;
    }
    return true;
}

void pl_pcm_set_target_fill_bytes(uint32_t target_bytes) {
    s_target_fill_bytes = target_bytes;
}

uint32_t pl_pcm_target_fill_bytes(void) {
    return s_target_fill_bytes;
}
