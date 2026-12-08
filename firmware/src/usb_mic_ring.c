#include "usb_mic_ring.h"

#include <string.h>

#define MASK (PL_MIC_RING_SAMPLES - 1u)

void pl_mic_ring_init(pl_mic_ring_t *r) {
    memset(r->buf, 0, sizeof(r->buf));
    atomic_init(&r->head, 0u);
    atomic_init(&r->tail, 0u);
    r->primed = false;
    r->fill_ema_q8 = 0;
    r->dry_frames = 0;
    r->underruns = 0;
    r->trimmed = 0;
    r->dropped = 0;
}

size_t pl_mic_ring_write(pl_mic_ring_t *r, const int16_t *samples, size_t n) {
    uint32_t head = atomic_load_explicit(&r->head, memory_order_relaxed);
    uint32_t tail = atomic_load_explicit(&r->tail, memory_order_acquire);
    size_t space = PL_MIC_RING_SAMPLES - (head - tail);
    size_t take = n < space ? n : space;
    for (size_t i = 0; i < take; i++) {
        r->buf[(head + i) & MASK] = samples[i];
    }
    atomic_store_explicit(&r->head, head + (uint32_t)take, memory_order_release);
    r->dropped += (uint32_t)(n - take);
    return take;
}

void pl_mic_ring_flush(pl_mic_ring_t *r) {
    uint32_t head = atomic_load_explicit(&r->head, memory_order_acquire);
    atomic_store_explicit(&r->tail, head, memory_order_release);
    r->primed = false;
    r->dry_frames = 0;
}

size_t pl_mic_ring_pull_frame(pl_mic_ring_t *r, int16_t out[PL_MIC_FRAME_MAX]) {
    uint32_t head = atomic_load_explicit(&r->head, memory_order_acquire);
    uint32_t tail = atomic_load_explicit(&r->tail, memory_order_relaxed);
    uint32_t fill = head - tail;

    if (!r->primed) {
        if (fill < PL_MIC_PRIME_SAMPLES) {
            memset(out, 0, PL_MIC_FRAME_NOMINAL * sizeof(out[0]));
            return PL_MIC_FRAME_NOMINAL;
        }
        r->primed = true;
        // Seed the EMA at the target, not at the instantaneous fill: priming
        // happens on the crest of the producer's burst sawtooth, and seeding
        // with the crest makes the servo chase a value the mean never has.
        r->fill_ema_q8 = (int32_t)(PL_MIC_TARGET_SAMPLES << 8);
    }

    if (fill > PL_MIC_TRIM_SAMPLES) {
        // Freshness beats continuity: this is a call. Trim back to the prime
        // fill, not the target, for the same reason priming uses it.
        r->trimmed += fill - PL_MIC_PRIME_SAMPLES;
        tail = head - PL_MIC_PRIME_SAMPLES;
        fill = PL_MIC_PRIME_SAMPLES;
        r->fill_ema_q8 = (int32_t)(PL_MIC_TARGET_SAMPLES << 8);
    }

    // Smoothed over ~64 ms so the 7.5 ms burst sawtooth does not steer.
    r->fill_ema_q8 += ((int32_t)(fill << 8) - r->fill_ema_q8) / 64;

    uint32_t n = PL_MIC_FRAME_NOMINAL;
    if (r->fill_ema_q8 > (int32_t)((PL_MIC_TARGET_SAMPLES + PL_MIC_BAND_SAMPLES) << 8)) {
        n = PL_MIC_FRAME_NOMINAL + 1u;
    } else if (r->fill_ema_q8 < (int32_t)((PL_MIC_TARGET_SAMPLES - PL_MIC_BAND_SAMPLES) << 8)) {
        n = PL_MIC_FRAME_NOMINAL - 1u;
    }

    uint32_t avail = fill < n ? fill : n;
    for (uint32_t i = 0; i < avail; i++) {
        out[i] = r->buf[(tail + i) & MASK];
    }
    if (avail < n) {
        // Ran dry. Bead pico-link-1q4u.10: pad THIS frame and keep going.
        // Re-priming here was the amplifier -- it stopped the tail dead until
        // PL_MIC_PRIME_SAMPLES had rebuilt, turning a shortfall of a few
        // samples into 19 ms of digital silence (34 ms at the new target).
        // That is what Tess recorded: 32/48/1 zero gaps of 4-17 ms. The
        // deficit repays itself, because the decoder delivers the concealed
        // frame together with the next good one, so the honest cost of a
        // concealed frame is the handful of samples that were genuinely not
        // there yet. Measured in the host model, isolated bad frame every
        // second for 30 s: 110.7 ms of zero fill before, 3.0 ms after.
        r->underruns++;
        n = PL_MIC_FRAME_NOMINAL;
        if (avail > n) {
            avail = n;
        }
        memset(&out[avail], 0, (n - avail) * sizeof(out[0]));
        // A producer that has genuinely stopped (voice ended, SCO gone) must
        // not limp on an empty ring forever: after 64 ms dry, go back to
        // priming so the next session starts with a full buffer.
        if (++r->dry_frames >= PL_MIC_DRY_REPRIME_FRAMES) {
            r->primed = false;
            r->dry_frames = 0;
        }
    } else {
        r->dry_frames = 0;
    }
    atomic_store_explicit(&r->tail, tail + avail, memory_order_release);
    return n;
}

void pl_mic_apply_gain(int16_t *samples, size_t n, int32_t gain_q15) {
    if (gain_q15 >= PL_MIC_GAIN_UNITY) {
        return;
    }
    if (gain_q15 < 0) {
        gain_q15 = 0;
    }
    for (size_t i = 0; i < n; i++) {
        samples[i] = (int16_t)(((int32_t)samples[i] * gain_q15) / PL_MIC_GAIN_UNITY);
    }
}
