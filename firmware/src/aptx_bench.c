// Pico Link firmware -- on-target aptX / aptX HD encoder benchmark. See
// aptx_bench.h. Times one codec-row-sized block (PCM de-interleave, encoder
// calls, big-endian packing -- design sec 2.2/2.3) on core1, with the encoder
// libraries SRAM-resident. Pass 1 leaves core0 idle; pass 2 has core0 hammer
// SRAM and flash to expose bus / XIP contention.
#include "aptx_bench.h"

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "hardware/sync.h"
#include "pico/multicore.h"
#include "pico/platform.h"
#include "pico/time.h"

#include "aptXHDbtenc.h"
#include "aptXbtenc.h"
#include "usb_pump.h"

#define SAMPLE_RATE_HZ 48000
#define APTX_BLOCK_FRAMES 112
#define APTX_BLOCK_BYTES 112
#define APTX_HD_BLOCK_FRAMES 108
#define APTX_HD_BLOCK_BYTES 162
#define ITERATIONS 4000
#define STATE_BYTES 5120
#define TIMEOUT_US (60u * 1000u * 1000u)

typedef struct {
    uint32_t ran;
    uint32_t min_us, avg_us, p50_us, p99_us, max_us;
    uint32_t checksum;
} result_t;

// [pass][codec]: pass 0 core0 idle, 1 core0 loaded; codec 0 aptX, 1 aptX HD.
static result_t s_results[2][2];
static int s_state_size[2];
static const void *s_encoder_addr[2];
static volatile bool s_done;
static bool s_timed_out;

static uint32_t s_core1_stack[1024] __attribute__((aligned(8)));
static uint8_t s_state[STATE_BYTES] __attribute__((aligned(8)));
static uint16_t s_samples_us[ITERATIONS];
static int16_t s_pcm[APTX_BLOCK_FRAMES * 2];
static uint8_t s_out[APTX_HD_BLOCK_BYTES];

// Never-repeating audio-like input: two sweeping tones with harmonics, a
// moving amplitude envelope and a noise floor, indexed by a running counter.
static void fill_pcm(int frames, uint32_t *cursor, uint32_t *noise) {
    for (int i = 0; i < frames; i++) {
        float t = (float)(*cursor)++ / (float)SAMPLE_RATE_HZ;
        float tau = 2.0f * (float)M_PI * t;
        float f_l = 440.0f + 80.0f * sinf(tau * 0.7f);
        float f_r = 660.0f + 120.0f * sinf(tau * 0.5f + 1.3f);
        float amp = 0.40f + 0.30f * sinf(tau * 1.9f);
        float l = amp * (0.7f * sinf(tau * f_l) + 0.2f * sinf(tau * f_l * 5.03f));
        float r = amp * (0.7f * sinf(tau * f_r) + 0.2f * sinf(tau * f_r * 7.01f));
        *noise = *noise * 1664525u + 1013904223u;
        int n = (int)((*noise >> 20) & 0xfff) - 2048;
        s_pcm[i * 2 + 0] = (int16_t)(l * 30000.0f + (float)n);
        s_pcm[i * 2 + 1] = (int16_t)(r * 30000.0f - (float)n);
    }
}

static void encode_aptx_block(void) {
    uint8_t *out = s_out;
    for (int f = 0; f < APTX_BLOCK_FRAMES; f += 4) {
        uint32_t l[4], r[4];
        uint16_t code[2];
        for (int i = 0; i < 4; i++) {
            l[i] = (uint16_t)s_pcm[(f + i) * 2 + 0];
            r[i] = (uint16_t)s_pcm[(f + i) * 2 + 1];
        }
        aptxbtenc_encodestereo(s_state, l, r, code);
        for (int c = 0; c < 2; c++) {
            *out++ = (uint8_t)(code[c] >> 8);
            *out++ = (uint8_t)code[c];
        }
    }
}

static void encode_aptx_hd_block(void) {
    uint8_t *out = s_out;
    for (int f = 0; f < APTX_HD_BLOCK_FRAMES; f += 4) {
        int32_t l[4], r[4];
        uint32_t code[2];
        for (int i = 0; i < 4; i++) {
            l[i] = (int32_t)s_pcm[(f + i) * 2 + 0] * 256;
            r[i] = (int32_t)s_pcm[(f + i) * 2 + 1] * 256;
        }
        aptxhdbtenc_encodestereo(s_state, l, r, code);
        for (int c = 0; c < 2; c++) {
            *out++ = (uint8_t)(code[c] >> 16);
            *out++ = (uint8_t)(code[c] >> 8);
            *out++ = (uint8_t)code[c];
        }
    }
}

static int cmp_u16(const void *a, const void *b) {
    return (int)*(const uint16_t *)a - (int)*(const uint16_t *)b;
}

static void run_case(int codec, result_t *res) {
    bool hd = codec == 1;
    int frames = hd ? APTX_HD_BLOCK_FRAMES : APTX_BLOCK_FRAMES;
    int bytes = hd ? APTX_HD_BLOCK_BYTES : APTX_BLOCK_BYTES;
    s_state_size[codec] = hd ? SizeofAptxhdbtenc() : SizeofAptxbtenc();
    s_encoder_addr[codec] = hd ? (const void *)aptxhdbtenc_encodestereo : (const void *)aptxbtenc_encodestereo;
    if (s_state_size[codec] > STATE_BYTES) {
        return;
    }
    if (hd) {
        aptxhdbtenc_init(s_state, 0);
    } else {
        aptxbtenc_init(s_state, 0);
    }

    uint32_t cursor = 0, noise = 1, total = 0, checksum = 2166136261u;
    for (int i = 0; i < ITERATIONS; i++) {
        fill_pcm(frames, &cursor, &noise);
        uint32_t start = time_us_32();
        if (hd) {
            encode_aptx_hd_block();
        } else {
            encode_aptx_block();
        }
        uint32_t us = time_us_32() - start;
        s_samples_us[i] = us > UINT16_MAX ? UINT16_MAX : (uint16_t)us;
        total += us;
        for (int b = 0; b < bytes; b++) {
            checksum = (checksum ^ s_out[b]) * 16777619u;
        }
    }
    qsort(s_samples_us, ITERATIONS, sizeof(s_samples_us[0]), cmp_u16);
    res->ran = ITERATIONS;
    res->min_us = s_samples_us[0];
    res->avg_us = total / ITERATIONS;
    res->p50_us = s_samples_us[ITERATIONS / 2];
    res->p99_us = s_samples_us[ITERATIONS * 99 / 100];
    res->max_us = s_samples_us[ITERATIONS - 1];
    res->checksum = checksum;
}

static volatile int s_pass;

static void core1_entry(void) {
    for (int codec = 0; codec < 2; codec++) {
        run_case(codec, &s_results[s_pass][codec]);
    }
    __dmb();
    s_done = true;
    while (true) {
        __wfe();
    }
}

// Core0 contention for pass 2: SRAM copies plus a flash walk larger than the
// 16 KB XIP cache.
static void core0_load(void) {
    static uint8_t a[4096], b[4096];
    static uint32_t offset;
    memcpy(a, b, sizeof(a));
    memcpy(b, a, sizeof(b));
    const volatile uint32_t *flash = (const volatile uint32_t *)0x10000000u;
    for (int i = 0; i < 512; i++) {
        (void)flash[offset / 4];
        offset = (offset + 8) % (64u * 1024u);
    }
}

void pl_aptx_bench_run(void) {
    for (int pass = 0; pass < 2 && !s_timed_out; pass++) {
        s_pass = pass;
        s_done = false;
        __dmb();
        multicore_reset_core1();
        multicore_launch_core1_with_stack(core1_entry, s_core1_stack, sizeof(s_core1_stack));
        uint32_t start = time_us_32();
        while (!s_done) {
            if (time_us_32() - start > TIMEOUT_US) {
                s_timed_out = true;
                break;
            }
            if (pass == 1) {
                core0_load();
            }
        }
        multicore_reset_core1();
    }
}

void pl_aptx_bench_report(void) {
    static uint64_t s_last_us;
    uint64_t now = time_us_64();
    if (s_last_us != 0 && now - s_last_us < 5000000) {
        return;
    }
    s_last_us = now;

    pl_log("APTX_BENCH: timed_out=%d state aptx=%d hd=%d B, encoder at %p / %p\r\n", (int)s_timed_out,
           s_state_size[0], s_state_size[1], s_encoder_addr[0], s_encoder_addr[1]);
    for (int pass = 0; pass < 2; pass++) {
        for (int codec = 0; codec < 2; codec++) {
            const result_t *r = &s_results[pass][codec];
            uint32_t frames = codec ? APTX_HD_BLOCK_FRAMES : APTX_BLOCK_FRAMES;
            uint32_t block_us = frames * 1000000u / SAMPLE_RATE_HZ;
            pl_log("APTX_BENCH: %s core0=%s n=%lu min=%lu avg=%lu p50=%lu p99=%lu max=%lu us "
                   "(block %lu, max %lu.%lu%%) crc=%08lx\r\n",
                   codec ? "aptX-HD" : "aptX", pass ? "loaded" : "idle", (unsigned long)r->ran,
                   (unsigned long)r->min_us, (unsigned long)r->avg_us, (unsigned long)r->p50_us,
                   (unsigned long)r->p99_us, (unsigned long)r->max_us, (unsigned long)block_us,
                   (unsigned long)(r->max_us * 100u / block_us), (unsigned long)(r->max_us * 1000u / block_us % 10u),
                   (unsigned long)r->checksum);
        }
    }
}
