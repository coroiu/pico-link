// Bead pico-link-f1rf.16.2: see interp48.h.
#include "interp48.h"

#include <string.h>

#if defined(__has_include)
#if __has_include("pico.h")
#include "pico.h" // __not_in_flash_func
#endif
#endif
#ifndef __not_in_flash_func
#define __not_in_flash_func(f) f // host test build: no XIP to avoid
#endif

// The same odd-tap table as decim96.c (tools/decim96/design.py), Q15; centre is
// 0.5 and falls out as the exact pass-through phase. Non-const on purpose: .data
// lives in SRAM, a const table would sit in flash.
static int16_t s_odd_q15[PL_INTERP48_PAIRS] = {
    10390, -3358, 1894, -1231, 843, -587, 407, -278, 185, -119, 73, -42, 23, -11, 4, -1,
};

void __not_in_flash_func(pl_dsp_rt_interp48_reset)(pl_interp48_t *st) {
    memset(st->hist, 0, sizeof(st->hist));
}

static inline int16_t pl_interp_sat(int32_t acc) {
    // acc is sum(s_odd * (a + b)) in Q15; the interpolation gain of 2 turns the
    // final >> 15 into >> 14. |acc| < 2^31 for any s16 input (sum|h| ~ 0.65).
    int32_t v = (acc + (1 << 13)) >> 14;
    return (int16_t)(v > 32767 ? 32767 : (v < -32768 ? -32768 : v));
}

void __not_in_flash_func(pl_dsp_rt_interp48_process)(pl_interp48_t *st, int16_t *work, uint32_t out_frames) {
    const uint32_t in_frames = out_frames / 2u;
    int16_t *const x = work + 2u * out_frames; // history then the new input, frame 0 = x[-31]
    memcpy(x, st->hist, sizeof(st->hist));
    // New history = the last 31 frames of (history + input).
    memcpy(st->hist, x + 2u * in_frames, sizeof(st->hist));

    // Input frame m (m = 0 .. in_frames-1) is x + 2*(31 + m). Output frames 2m, 2m+1.
    for (uint32_t m = 0; m < in_frames; m++) {
        const int16_t *c = x + 2u * (PL_INTERP48_HIST_FRAMES + m); // x[m]
        int32_t accl = 0;
        int32_t accr = 0;
        for (uint32_t k = 0; k < PL_INTERP48_PAIRS; k++) {
            const int16_t *a = c - 2u * (15u - k); // x[m - (15 - k)]
            const int16_t *b = c - 2u * (16u + k); // x[m - (16 + k)]
            const int32_t h = s_odd_q15[k];
            accl += h * ((int32_t)a[0] + (int32_t)b[0]);
            accr += h * ((int32_t)a[1] + (int32_t)b[1]);
        }
        work[4u * m] = pl_interp_sat(accl);
        work[4u * m + 1u] = pl_interp_sat(accr);
        const int16_t *p = c - 2u * 15u; // x[m - 15]: the centre tap, exact
        work[4u * m + 2u] = p[0];
        work[4u * m + 3u] = p[1];
    }
}
