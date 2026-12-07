// Host test for src/usb_mic_ring.c (bead pico-link-1q4u.5).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_usb_mic_ring.c \
//      firmware/src/usb_mic_ring.c -o /tmp/test_usb_mic_ring && /tmp/test_usb_mic_ring
#include <stdio.h>
#include <stdlib.h>

#include "usb_mic_ring.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

static pl_mic_ring_t r;

static void feed_ramp(uint32_t *next, size_t n) {
    int16_t tmp[PL_MIC_RING_SAMPLES * 2];
    for (size_t i = 0; i < n; i++) tmp[i] = (int16_t)(1 + (*next)++ % 30000);
    (void)pl_mic_ring_write(&r, tmp, n);
}

static void test_unfed_is_silence(void) {
    pl_mic_ring_init(&r);
    int16_t out[PL_MIC_FRAME_MAX];
    for (int i = 0; i < 1000; i++) {
        for (size_t k = 0; k < PL_MIC_FRAME_MAX; k++) out[k] = 123;
        size_t n = pl_mic_ring_pull_frame(&r, out);
        CHECK(n == 16);
        for (size_t k = 0; k < n; k++) CHECK(out[k] == 0);
    }
    CHECK(r.underruns == 0);
}

static void test_priming_then_in_order(void) {
    pl_mic_ring_init(&r);
    int16_t out[PL_MIC_FRAME_MAX];
    uint32_t next = 0;
    feed_ramp(&next, PL_MIC_PRIME_SAMPLES - 1);
    CHECK(pl_mic_ring_pull_frame(&r, out) == 16 && out[0] == 0);
    feed_ramp(&next, 1);
    int expect = 1;
    for (int i = 0; i < 10; i++) {
        size_t n = pl_mic_ring_pull_frame(&r, out);
        for (size_t k = 0; k < n; k++) CHECK(out[k] == expect++);
    }
}

// Bead pico-link-1q4u.11: how many frames of each size the servo emitted.
static long g_n15, g_n16, g_n17;

// Producer delivers 120-sample bursts at `ppm` offset from the USB clock.
static void run_drift(int ppm, int seconds) {
    g_n15 = g_n16 = g_n17 = 0;
    pl_mic_ring_init(&r);
    int16_t out[PL_MIC_FRAME_MAX];
    uint32_t next = 0;
    long long acc = 0; // samples owed by the producer, in 1e-6 samples
    for (long ms = 0; ms < seconds * 1000L; ms++) {
        acc += 16LL * (1000000 + ppm);
        while (acc >= 120LL * 1000000) {
            feed_ramp(&next, 120);
            acc -= 120LL * 1000000;
        }
        size_t n = pl_mic_ring_pull_frame(&r, out);
        CHECK(n >= 15 && n <= 17);
        if (n == 15) g_n15++; else if (n == 16) g_n16++; else g_n17++;
    }
    CHECK(r.underruns == 0);
    CHECK(r.trimmed == 0);
    CHECK(r.dropped == 0);
    uint32_t fill = atomic_load(&r.head) - atomic_load(&r.tail);
    CHECK(fill > 60 && fill < 480);
}

static void test_underrun_pads_and_reprimes(void) {
    pl_mic_ring_init(&r);
    int16_t out[PL_MIC_FRAME_MAX];
    uint32_t next = 0;
    feed_ramp(&next, PL_MIC_PRIME_SAMPLES);
    int frames = 0;
    while (r.underruns == 0) {
        CHECK(pl_mic_ring_pull_frame(&r, out) >= 15);
        CHECK(++frames < 100);
    }
    CHECK(!r.primed);
    size_t n = pl_mic_ring_pull_frame(&r, out);
    CHECK(n == 16 && out[0] == 0 && out[15] == 0);
    CHECK(r.underruns == 1);
}

static void test_trim_and_overflow(void) {
    pl_mic_ring_init(&r);
    int16_t out[PL_MIC_FRAME_MAX];
    uint32_t next = 0;
    feed_ramp(&next, PL_MIC_RING_SAMPLES + 100);
    CHECK(r.dropped == 100);
    size_t n = pl_mic_ring_pull_frame(&r, out);
    CHECK(r.trimmed == PL_MIC_RING_SAMPLES - PL_MIC_PRIME_SAMPLES);
    CHECK(n >= 15);
    CHECK(out[0] == (int16_t)(1 + PL_MIC_RING_SAMPLES - PL_MIC_PRIME_SAMPLES));
}

static void test_flush(void) {
    pl_mic_ring_init(&r);
    int16_t out[PL_MIC_FRAME_MAX];
    uint32_t next = 0;
    feed_ramp(&next, 500);
    pl_mic_ring_flush(&r);
    CHECK(pl_mic_ring_pull_frame(&r, out) == 16 && out[0] == 0);
}

static void test_gain(void) {
    int16_t s[4] = {32767, -32768, 1000, -1000};
    pl_mic_apply_gain(s, 4, PL_MIC_GAIN_UNITY);
    CHECK(s[0] == 32767 && s[1] == -32768);
    pl_mic_apply_gain(s, 4, PL_MIC_GAIN_UNITY / 2);
    CHECK(s[0] == 16383 && s[1] == -16384 && s[2] == 500 && s[3] == -500);
    pl_mic_apply_gain(s, 4, 0);
    CHECK(s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0);
}

// Bead pico-link-1q4u.11. macOS gives a UAC2 INPUT stream a safety offset of
// only (rate/1000 + 1) * 5/4 sample frames -- 21 at 16 kHz, 1.3 ms
// (AppleUSBAudioStream::updateSampleOffsetAndLatency, kUSBInputRecoveryTimeFraction
// = 4). AppleUSBAudio advances its write position by the bytes actually
// received while the HAL's read deadline advances at the nominal rate, so every
// 15-sample packet we send spends one frame of that 21-frame budget and only a
// buffer-wrap timestamp wins it back. Sending a 17-sample packet is free in
// that direction. The old prime point parked the sawtooth's mean below the
// servo's lower band edge and the servo answered with ~44 short packets in the
// first second -- twice the whole budget, and matching the p15 = 18..55 / p17 = 0
// Tess measured on hardware over 20 opens. A matched producer must now cost
// nothing: no short packets at all.
static void test_matched_clock_sends_no_short_packets(void) {
    run_drift(0, 600);
    printf("  matched clock, 600 s: 15-sample %ld, 16-sample %ld, 17-sample %ld\n", g_n15, g_n16, g_n17);
    CHECK(g_n15 == 0);
    CHECK(g_n16 > 599000);
}

// Discriminates: a genuinely slow producer MUST still be corrected with short
// packets, or this test would pass on a servo that simply never shortens.
static void test_slow_producer_still_corrects(void) {
    run_drift(-5000, 120);
    printf("  -5000 ppm, 120 s: 15-sample %ld, 17-sample %ld\n", g_n15, g_n17);
    CHECK(g_n15 > 1000);
    CHECK(r.underruns == 0);
}

int main(void) {
    test_unfed_is_silence();
    test_priming_then_in_order();
    test_matched_clock_sends_no_short_packets();
    test_slow_producer_still_corrects();
    run_drift(0, 120);
    run_drift(500, 600);
    run_drift(-500, 600);
    run_drift(5000, 120);
    run_drift(-5000, 120);
    test_underrun_pads_and_reprimes();
    test_trim_and_overflow();
    test_flush();
    test_gain();
    printf("PASS: %d checks\n", g_checks);
    return 0;
}
