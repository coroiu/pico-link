// Pico Link firmware -- on-target AAC-LC encoder benchmark. See aac_bench.h.
// Times one 1024-frame access unit at 48 kHz stereo on core1: the real DSP
// effect chain (heaviest debug program, 10 bands + crossfeed), then
// aacEncEncode to LATM. Each case runs with core0 idle and with core0
// hammering SRAM and flash (the encoder executes from XIP flash).
#include "aac_bench.h"

#include <malloc.h>
#include <math.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "hardware/sync.h"
#include "hardware/watchdog.h"
#include "pico/multicore.h"
#include "pico/platform.h"
#include "pico/time.h"

#include "aacenc_lib.h"
#include "dsp.h"
#include "usb_pump.h"

#define SAMPLE_RATE_HZ 48000
#define AU_FRAMES 1024
#define BLOCK_US (AU_FRAMES * 1000000u / SAMPLE_RATE_HZ)
#define FRAMES_PER_CASE 400
#define STACK_BYTES (32u * 1024u)
#define OUT_BYTES 2048
#define STACK_PAINT 0xA5A5A5A5u
#define CASE_TIMEOUT_US (60u * 1000u * 1000u)
#define ENC_MODULES_AAC_ONLY 0x01
#define GUARD_MAGIC 0xAAC0B37Cu

typedef struct {
    uint32_t bitrate;
    uint8_t afterburner;
    uint8_t core0_loaded;
} case_cfg_t;

static const case_cfg_t CASES[] = {
    {256000, 1, 0}, {256000, 1, 1}, {320000, 1, 0}, {320000, 1, 1},
    {256000, 0, 0}, {256000, 0, 1}, {320000, 0, 0}, {320000, 0, 1},
};
#define N_CASES (sizeof(CASES) / sizeof(CASES[0]))

typedef struct {
    uint32_t frames;
    uint32_t enc_avg, enc_p99, enc_max;
    uint32_t dsp_avg, dsp_max;
    uint32_t total_max;
    uint32_t over_budget;
    uint32_t bytes_avg, bytes_max;
    uint32_t error;
    uint32_t heap_open, heap_init, heap_after;
    uint32_t stack_init, stack_encode;
} result_t;

// Survives a watchdog or panic reboot: if a run dies, the next boot skips the
// bench instead of crash-looping, and reports where it stopped.
static uint32_t __uninitialized_ram(s_guard_magic);
static uint32_t __uninitialized_ram(s_guard_case);
static uint32_t __uninitialized_ram(s_guard_frame);

static result_t s_results[N_CASES];
static bool s_skipped_after_crash;
static uint32_t s_crash_case, s_crash_frame;
static bool s_timed_out;
static uint32_t s_heap_free_at_bench;

static struct {
    bool seen;
    uint8_t object_types, channels, vbr;
    uint16_t sampling_frequencies;
    uint32_t bit_rate;
} s_sink;

typedef struct {
    uint32_t stack[STACK_BYTES / 4];
    uint32_t enc_us[FRAMES_PER_CASE];
    int16_t pcm[AU_FRAMES * 2];
    uint8_t out[OUT_BYTES];
} scratch_t;

static scratch_t *s_scratch;
static volatile uint32_t s_case;
static volatile uint32_t s_progress;
static volatile bool s_done;

extern char __end__, __StackBottom;

// Bytes malloc can still hand out before reaching core0's reserved stack.
static uint32_t heap_free_bytes(void) {
    struct mallinfo mi = mallinfo();
    char *brk = (char *)sbrk(0);
    int32_t above = (int32_t)(&__StackBottom - brk);
    return (uint32_t)(above + (int32_t)mi.fordblks);
}

static void paint_stack_below_sp(void) {
    uint32_t *sp;
    __asm volatile("mov %0, sp" : "=r"(sp));
    for (uint32_t *p = s_scratch->stack; p < sp - 16; p++) {
        *p = STACK_PAINT;
    }
}

static uint32_t stack_used_bytes(void) {
    uint32_t i = 0;
    while (i < STACK_BYTES / 4 && s_scratch->stack[i] == STACK_PAINT) {
        i++;
    }
    return STACK_BYTES - i * 4;
}

// Never-repeating audio-like input: two sweeping tones with harmonics, a
// moving envelope and a noise floor, plus a broadband burst every ~340 ms so
// the encoder also takes its transient / short-block path.
static void fill_pcm(uint32_t *cursor, uint32_t *noise) {
    int16_t *pcm = s_scratch->pcm;
    for (int i = 0; i < AU_FRAMES; i++) {
        uint32_t n_index = (*cursor)++;
        float tau = 2.0f * (float)M_PI * ((float)n_index / (float)SAMPLE_RATE_HZ);
        float f_l = 440.0f + 80.0f * sinf(tau * 0.7f);
        float f_r = 660.0f + 120.0f * sinf(tau * 0.5f + 1.3f);
        float amp = 0.40f + 0.30f * sinf(tau * 1.9f);
        float l = amp * (0.7f * sinf(tau * f_l) + 0.2f * sinf(tau * f_l * 5.03f));
        float r = amp * (0.7f * sinf(tau * f_r) + 0.2f * sinf(tau * f_r * 7.01f));
        *noise = *noise * 1664525u + 1013904223u;
        int n = (int)((*noise >> 20) & 0xfff) - 2048;
        if ((n_index & 0x3fff) < 512) {
            n *= 8;
        }
        int vl = (int)(l * 22000.0f) + n;
        int vr = (int)(r * 22000.0f) - n;
        pcm[i * 2 + 0] = (int16_t)(vl > 32767 ? 32767 : vl < -32768 ? -32768 : vl);
        pcm[i * 2 + 1] = (int16_t)(vr > 32767 ? 32767 : vr < -32768 ? -32768 : vr);
    }
}

static AACENC_ERROR configure(HANDLE_AACENCODER enc, const case_cfg_t *cfg) {
    const struct {
        AACENC_PARAM param;
        UINT value;
    } params[] = {
        {AACENC_AOT, AOT_AAC_LC},
        {AACENC_SAMPLERATE, SAMPLE_RATE_HZ},
        {AACENC_CHANNELMODE, MODE_2},
        {AACENC_CHANNELORDER, 1},
        {AACENC_BITRATEMODE, 0},
        {AACENC_BITRATE, cfg->bitrate},
        {AACENC_TRANSMUX, TT_MP4_LATM_MCP1},
        {AACENC_AFTERBURNER, cfg->afterburner},
    };
    for (size_t i = 0; i < sizeof(params) / sizeof(params[0]); i++) {
        AACENC_ERROR e = aacEncoder_SetParam(enc, params[i].param, params[i].value);
        if (e != AACENC_OK) {
            return e;
        }
    }
    return aacEncEncode(enc, NULL, NULL, NULL, NULL);
}

static AACENC_ERROR encode_au(HANDLE_AACENCODER enc, int *out_bytes) {
    void *in_ptr = s_scratch->pcm;
    INT in_id = IN_AUDIO_DATA, in_size = AU_FRAMES * 2 * sizeof(int16_t), in_el = sizeof(int16_t);
    void *out_ptr = s_scratch->out;
    INT out_id = OUT_BITSTREAM_DATA, out_size = OUT_BYTES, out_el = 1;
    AACENC_BufDesc in = {1, &in_ptr, &in_id, &in_size, &in_el};
    AACENC_BufDesc out = {1, &out_ptr, &out_id, &out_size, &out_el};
    AACENC_InArgs in_args = {AU_FRAMES * 2, 0};
    AACENC_OutArgs out_args = {0};
    AACENC_ERROR e = aacEncEncode(enc, &in, &out, &in_args, &out_args);
    *out_bytes = out_args.numOutBytes;
    return e;
}

static int cmp_u32(const void *a, const void *b) {
    uint32_t x = *(const uint32_t *)a, y = *(const uint32_t *)b;
    return x < y ? -1 : x > y;
}

static void run_case(uint32_t index) {
    const case_cfg_t *cfg = &CASES[index];
    result_t *res = &s_results[index];
    paint_stack_below_sp();

    uint32_t heap0 = mallinfo().uordblks;
    HANDLE_AACENCODER enc = NULL;
    AACENC_ERROR e = aacEncOpen(&enc, ENC_MODULES_AAC_ONLY, 2);
    res->heap_open = mallinfo().uordblks - heap0;
    if (e == AACENC_OK) {
        e = configure(enc, cfg);
    }
    res->heap_init = mallinfo().uordblks - heap0;
    res->stack_init = stack_used_bytes();
    if (e != AACENC_OK) {
        res->error = e;
        aacEncClose(&enc);
        return;
    }
    paint_stack_below_sp();

    uint32_t cursor = 0, noise = 1, enc_total = 0, dsp_total = 0, bytes_total = 0;
    for (uint32_t i = 0; i < FRAMES_PER_CASE; i++) {
        s_guard_frame = i;
        s_progress++;
        fill_pcm(&cursor, &noise);
        uint32_t t0 = time_us_32();
        pl_dsp_rt_process(s_scratch->pcm, AU_FRAMES);
        uint32_t t1 = time_us_32();
        int bytes = 0;
        e = encode_au(enc, &bytes);
        uint32_t t2 = time_us_32();
        if (e != AACENC_OK) {
            res->error = e;
            break;
        }
        uint32_t dsp_us = t1 - t0, enc_us = t2 - t1;
        s_scratch->enc_us[i] = enc_us;
        enc_total += enc_us;
        dsp_total += dsp_us;
        if (dsp_us > res->dsp_max) {
            res->dsp_max = dsp_us;
        }
        if (t2 - t0 > res->total_max) {
            res->total_max = t2 - t0;
        }
        if (t2 - t0 > BLOCK_US) {
            res->over_budget++;
        }
        bytes_total += (uint32_t)bytes;
        if ((uint32_t)bytes > res->bytes_max) {
            res->bytes_max = (uint32_t)bytes;
        }
        res->frames++;
    }
    res->stack_encode = stack_used_bytes();
    res->heap_after = mallinfo().uordblks - heap0;
    aacEncClose(&enc);

    if (res->frames > 0) {
        qsort(s_scratch->enc_us, res->frames, sizeof(uint32_t), cmp_u32);
        res->enc_avg = enc_total / res->frames;
        res->enc_p99 = s_scratch->enc_us[res->frames * 99 / 100];
        res->enc_max = s_scratch->enc_us[res->frames - 1];
        res->dsp_avg = dsp_total / res->frames;
        res->bytes_avg = bytes_total / res->frames;
    }
}

static void core1_entry(void) {
    pl_dsp_rt_core1_init();
    pl_dsp_rt_apply_pending();
    // Consume the program-switch crossfade so it is not in the timings.
    memset(s_scratch->pcm, 0, 128 * 2 * sizeof(int16_t));
    pl_dsp_rt_process(s_scratch->pcm, 128);
    run_case(s_case);
    __dmb();
    s_done = true;
    while (true) {
        __wfe();
    }
}

// Core0 contention: SRAM copies plus a flash walk larger than the 16 KB XIP
// cache.
static void core0_load(void) {
    static uint8_t a[1024], b[1024];
    static uint32_t offset;
    memcpy(a, b, sizeof(a));
    memcpy(b, a, sizeof(b));
    const volatile uint32_t *flash = (const volatile uint32_t *)0x10000000u;
    for (int i = 0; i < 512; i++) {
        (void)flash[offset / 4];
        offset = (offset + 8) % (64u * 1024u);
    }
}

void pl_aac_bench_run(void *scratch, size_t scratch_bytes) {
    if (s_guard_magic == GUARD_MAGIC) {
        s_guard_magic = 0;
        s_skipped_after_crash = true;
        s_crash_case = s_guard_case;
        s_crash_frame = s_guard_frame;
        return;
    }
    if (scratch_bytes < sizeof(scratch_t)) {
        return;
    }
    s_scratch = scratch;
    s_heap_free_at_bench = heap_free_bytes();
    pl_dsp_debug_load_program(2);

    s_guard_magic = GUARD_MAGIC;
    watchdog_enable(8000, true);
    for (uint32_t c = 0; c < N_CASES && !s_timed_out; c++) {
        s_case = c;
        s_guard_case = c;
        s_guard_frame = 0;
        s_done = false;
        __dmb();
        multicore_reset_core1();
        multicore_launch_core1_with_stack(core1_entry, s_scratch->stack, STACK_BYTES);
        uint32_t start = time_us_32();
        uint32_t seen = s_progress;
        uint32_t seen_at = start;
        while (!s_done) {
            uint32_t now = time_us_32();
            if (s_progress != seen) {
                seen = s_progress;
                seen_at = now;
            }
            // Feed only while core1 advances.
            if (now - seen_at < 5u * 1000u * 1000u) {
                watchdog_update();
            }
            if (now - start > CASE_TIMEOUT_US) {
                s_timed_out = true;
                break;
            }
            if (CASES[c].core0_loaded) {
                core0_load();
            }
        }
        multicore_reset_core1();
        watchdog_update();
    }
    watchdog_disable();
    s_guard_magic = 0;
    // The program only existed for the bench.
    pl_dsp_debug_load_program(0);
    // Give the encoder's arena back before core0's stack grows over it.
    malloc_trim(0);
}

void pl_aac_bench_note_sink_cap(uint8_t object_types, uint16_t sampling_frequencies, uint8_t channels,
                                uint32_t bit_rate, uint8_t vbr) {
    s_sink.object_types = object_types;
    s_sink.sampling_frequencies = sampling_frequencies;
    s_sink.channels = channels;
    s_sink.bit_rate = bit_rate;
    s_sink.vbr = vbr;
    s_sink.seen = true;
}

// One line per call, so the log ring never takes a burst.
void pl_aac_bench_report(void) {
    static uint64_t s_last_us;
    static uint32_t s_line;
    uint64_t now = time_us_64();
    if (s_last_us != 0 && now - s_last_us < 500000) {
        return;
    }
    s_last_us = now;
    uint32_t line = s_line++ % (N_CASES * 2 + 1);

    if (line == 0) {
        pl_log("AAC_BENCH: block=%lu us crashed=%d (case %lu frame %lu) timed_out=%d heap_free bench=%lu now=%lu "
               "sink seen=%d aot=%02x fs=%04x ch=%02x br=%lu vbr=%u\r\n",
               (unsigned long)BLOCK_US, (int)s_skipped_after_crash, (unsigned long)s_crash_case,
               (unsigned long)s_crash_frame, (int)s_timed_out, (unsigned long)s_heap_free_at_bench,
               (unsigned long)heap_free_bytes(), (int)s_sink.seen, s_sink.object_types, s_sink.sampling_frequencies,
               s_sink.channels, (unsigned long)s_sink.bit_rate, s_sink.vbr);
        return;
    }
    uint32_t c = (line - 1) / 2;
    const case_cfg_t *cfg = &CASES[c];
    const result_t *r = &s_results[c];
    if ((line - 1) % 2 == 0) {
        pl_log("AAC_BENCH: c%lu br=%lu ab=%u core0=%s n=%lu enc avg=%lu p99=%lu max=%lu dsp avg=%lu max=%lu\r\n",
               (unsigned long)c, (unsigned long)cfg->bitrate, cfg->afterburner, cfg->core0_loaded ? "load" : "idle",
               (unsigned long)r->frames, (unsigned long)r->enc_avg, (unsigned long)r->enc_p99,
               (unsigned long)r->enc_max, (unsigned long)r->dsp_avg, (unsigned long)r->dsp_max);
    } else {
        pl_log("AAC_BENCH: c%lu total_max=%lu over=%lu bytes avg=%lu max=%lu err=%lx heap open=%lu init=%lu "
               "after=%lu stack init=%lu enc=%lu\r\n",
               (unsigned long)c, (unsigned long)r->total_max, (unsigned long)r->over_budget,
               (unsigned long)r->bytes_avg, (unsigned long)r->bytes_max, (unsigned long)r->error,
               (unsigned long)r->heap_open, (unsigned long)r->heap_init, (unsigned long)r->heap_after,
               (unsigned long)r->stack_init, (unsigned long)r->stack_encode);
    }
}
