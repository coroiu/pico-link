// Bead pico-link-f1rf.3 (design .planning/design/2026-12-15-ldac-96khz.md
// sec 2): host test that the rate-parameterised audio pipeline is
// NUMBER-FOR-NUMBER the pre-change pipeline at 48 kHz, and does the obvious
// scaled thing at 96 kHz. LINKS the REAL pcm_ring.c, drain_servo.c and
// voice_dsp.c; ldac_rate_logic.h is header-only. The "OLD" functions below
// are the literal pre-f1rf.3 expressions (192 B/ms, 5760, 2880, 3/6 ratios,
// /3000 ...) kept here as the reference the new code must reproduce.
//
// Build + run (same convention as the other firmware/tests files):
//   mkdir -p /tmp/hostinc/hardware
//   printf 'static inline void __dmb(void) { __sync_synchronize(); }\n' \
//     > /tmp/hostinc/hardware/sync.h
//   cc -std=c11 -Wall -Wextra -I firmware/src -I /tmp/hostinc \
//      firmware/tests/test_rate_parameterised.c firmware/src/pcm_ring.c \
//      firmware/src/drain_servo.c firmware/src/voice_dsp.c -lm \
//      -o /tmp/test_rate_parameterised && /tmp/test_rate_parameterised
#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "drain_servo.h"
#include "ldac_rate_logic.h"
#include "pcm_ring.h"
#include "voice_dsp.h"

// ---- OLD (pre-f1rf.3) reference expressions --------------------------------
static uint32_t old_priming_target(uint32_t one_packet_bytes) {
    uint32_t target = one_packet_bytes + 192u;
    if (target < 5760u) target = 5760u;
    if (target > (32u * 1024u) / 4u) target = (32u * 1024u) / 4u;
    return target;
}

static uint32_t old_ldac_fpp(uint32_t kbps) {
    uint32_t bytes_per_frame = (kbps * 1000u) / 3000u;
    uint32_t raw = bytes_per_frame > 0 ? (uint32_t)(679 - 18) / bytes_per_frame : (uint32_t)(679 - 18);
    return raw < 2u ? 2u : (raw > 15u ? 15u : raw);
}

// ---- pcm_ring --------------------------------------------------------------
static void test_pcm_ring_48k_unchanged(void) {
    assert(pl_pcm_rate_hz() == 48000u);
    assert(pl_pcm_capacity_bytes() == 32768u);
    assert(pl_pcm_bytes_per_ms() == 192u);
    assert(pl_pcm_floor_target_bytes() == 5760u && PL_PCM_TARGET_FILL_BYTES == 5760u);
    assert(pl_pcm_trim_band_bytes() == 2880u && PL_PCM_TRIM_BAND_BYTES == 2880u);
    assert(pl_pcm_target_fill_bytes() == 5760u);
    for (uint32_t b = 0; b < 50000u; b++) {
        assert(pl_pcm_priming_target_bytes(b) == old_priming_target(b));
    }
    printf("ok:   48 kHz ring constants and priming target (50000 inputs) match the old numbers\n");
}

static void test_pcm_ring_96k_scales(void) {
    assert(!pl_pcm_set_rate_hz(44100u) && !pl_pcm_set_rate_hz(0u) && !pl_pcm_set_rate_hz(192000u));
    assert(pl_pcm_rate_hz() == 48000u && pl_pcm_bytes_per_ms() == 192u); // rejects change nothing
    assert(pl_pcm_set_rate_hz(96000u));
    assert(pl_pcm_rate_hz() == 96000u && pl_pcm_bytes_per_ms() == 384u);
    assert(pl_pcm_floor_target_bytes() == 11520u); // still 30 ms
    assert(pl_pcm_trim_band_bytes() == 5760u);     // still 15 ms
    assert(pl_pcm_target_fill_bytes() == 11520u);  // runtime setpoint re-seeded
    // f1rf.9: 96 kHz uses the whole 64 KiB, so the 1/4-ring cap (16384 B) is above the
    // 30 ms floor (11520 B) and a packet's own size drives the target again.
    assert(pl_pcm_capacity_bytes() == 65536u);
    assert(pl_pcm_priming_target_bytes(0u) == 11520u);
    assert(pl_pcm_priming_target_bytes(12000u) == 12384u);
    assert(pl_pcm_priming_target_bytes(20000u) == 16384u);
    {   // the larger ring really holds 64 KiB - 1 frame, wraps, and drops the newest beyond
        static uint8_t buf[4096], out[4096];
        for (unsigned i = 0; i < sizeof buf; i++) buf[i] = (uint8_t)i;
        uint32_t over0 = pl_pcm_overrun_frames();
        for (uint32_t n = 0; n < 65536u; n += 4096u) pl_pcm_push(buf, 4096u);
        assert(pl_pcm_fill_bytes() == 65536u - 4u);
        assert(pl_pcm_overrun_frames() - over0 == 1u);
        uint32_t got = 0;
        while (pl_pcm_read(out, sizeof out) > 0u) got += 4096u;
        assert(pl_pcm_fill_bytes() == 0u && got >= 61440u);
    }
    assert(pl_pcm_set_rate_hz(48000u));
    assert(pl_pcm_capacity_bytes() == 32768u);
    assert(pl_pcm_floor_target_bytes() == 5760u && pl_pcm_target_fill_bytes() == 5760u);
    printf("ok:   96 kHz ring: every duration doubles in bytes, rejects/restore behave\n");
}

// ---- drain servo -----------------------------------------------------------
static void load_ring(uint32_t fill_bytes) {
    static uint8_t zeros[4096];
    pl_pcm_reset();
    uint32_t left = fill_bytes;
    while (left > 0u) {
        uint32_t c = left > sizeof zeros ? (uint32_t)sizeof zeros : left;
        pl_pcm_push(zeros, c);
        left -= c;
    }
}

// The same error in MILLISECONDS must drive the servo the same way at 48 and 96 kHz.
static int32_t servo_after(uint32_t rate, int err_ms, int ticks) {
    assert(pl_pcm_set_rate_hz(rate));
    uint32_t bpm = pl_pcm_bytes_per_ms();
    int32_t fill = (int32_t)pl_pcm_target_fill_bytes() + err_ms * (int32_t)bpm;
    load_ring((uint32_t)fill);
    pl_drain_servo_bus_reset();
    pl_drain_servo_reset(); // seeds the EMA from the ring fill, so load the ring first
    for (int i = 0; i < ticks; i++) pl_drain_servo_tick();
    return pl_drain_servo_ppm();
}

static void test_servo_rate_invariant(void) {
    for (int err_ms = -10; err_ms <= 10; err_ms += 5) {
        for (int ticks = 100; ticks <= 20000; ticks *= 10) {
            int32_t p48 = servo_after(48000u, err_ms, ticks);
            int32_t p96 = servo_after(96000u, err_ms, ticks);
            int32_t d = p48 - p96;
            if (d < -1 || d > 1) printf("  err_ms=%d ticks=%d p48=%d p96=%d\n", err_ms, ticks, (int)p48, (int)p96);
            assert(d >= -1 && d <= 1);
        }
    }
    assert(pl_pcm_set_rate_hz(48000u));
    printf("ok:   servo ppm for the same ms error agrees (+/-1 ppm) at 48 and 96 kHz\n");
}

// ---- voice_dsp -------------------------------------------------------------
static void test_voice_48k_is_the_old_filter_and_pacer(void) {
    // pl_voice_down_init() is now init_fs(48000): identical coefficients.
    for (uint32_t ratio = 3u; ratio <= 6u; ratio += 3u) {
        pl_voice_down_t a, b;
        pl_voice_down_init(&a, ratio);
        pl_voice_down_init_fs(&b, ratio, 48000u);
        assert(memcmp(&a, &b, sizeof a) == 0);
        assert(a.taps == (ratio == 6u ? PL_VOICE_MAX_TAPS : 64u));
    }
    pl_voice_pace_t p;
    pl_voice_pace_init(&p);
    assert(p.fs_hz == 48000u);
    assert(pl_voice_pace_target_frames(&p) == PL_VOICE_FILL_TARGET);
    assert(pl_voice_pace_trim_frames(&p) == PL_VOICE_FILL_TRIM);
    // 96 kHz: ratios 6/12 reach the same filters (same tap counts), thresholds double.
    pl_voice_down_t d16, d8;
    pl_voice_down_init_fs(&d16, 6u, 96000u);
    pl_voice_down_init_fs(&d8, 12u, 96000u);
    assert(d16.taps == 64u && d8.taps == PL_VOICE_MAX_TAPS);
    pl_voice_pace_init_fs(&p, 96000u);
    assert(pl_voice_pace_target_frames(&p) == 2u * PL_VOICE_FILL_TARGET);
    assert(pl_voice_pace_trim_frames(&p) == 2u * PL_VOICE_FILL_TRIM);
    printf("ok:   voice filter/pacer: 48 kHz unchanged, 96 kHz maps to the same filters and doubled thresholds\n");
}

// ---- LDAC rate maths ---------------------------------------------------------
static void test_ldac_rate_logic(void) {
    for (uint32_t kbps = 100u; kbps <= 1000u; kbps++) {
        assert(pl_ldac_encode_calls_per_packet(kbps, 48000u, 679u - 18u) == old_ldac_fpp(kbps));
        // 96 kHz: same bytes per transport frame, same frames per packet, TWICE the calls.
        assert(pl_ldac_bytes_per_frame(kbps) == (kbps * 1000u) / 3000u);
        assert(pl_ldac_encode_calls_per_packet(kbps, 96000u, 679u - 18u) == 2u * old_ldac_fpp(kbps));
    }
    assert(pl_ldac_calls_per_frame(48000u) == 1u && pl_ldac_calls_per_frame(96000u) == 2u);
    assert(pl_ldac_frame_samples(48000u) == 128u && pl_ldac_frame_samples(96000u) == 256u);
    assert(pl_ldac_fs_from_cfg_byte(0x10u) == 48000u && pl_ldac_fs_from_cfg_byte(0x04u) == 96000u);
    assert(pl_ldac_fs_from_cfg_byte(0x14u) == 0u && pl_ldac_fs_from_cfg_byte(0x08u) == 0u &&
           pl_ldac_fs_from_cfg_byte(0u) == 0u);
    // The 48 kHz cushion (calls x 128 samples x 4 B) for HQ: 2 frames -> 1024 B; 96 kHz ring bytes: 2 frames x 256 x 4.
    assert(pl_ldac_encode_calls_per_packet(990u, 48000u, 661u) * 128u * 4u == 1024u);
    assert(pl_ldac_encode_calls_per_packet(990u, 96000u, 661u) * 128u * 4u == 2048u);
    printf("ok:   LDAC frames-per-packet: 48 kHz == old formula for 100..1000 kbps; 96 kHz counts calls (x2)\n");
}

int main(void) {
    test_pcm_ring_48k_unchanged();
    test_pcm_ring_96k_scales();
    test_servo_rate_invariant();
    test_voice_48k_is_the_old_filter_and_pacer();
    test_ldac_rate_logic();
    printf("all rate-parameterisation tests passed\n");
    return 0;
}
