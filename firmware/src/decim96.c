// Bead pico-link-f1rf.5: see decim96.h.
#include "decim96.h"

#include <string.h>

#if defined(__has_include)
#if __has_include("pico.h")
#include "pico.h" // __not_in_flash_func
#endif
#endif
#ifndef __not_in_flash_func
#define __not_in_flash_func(f) f // host test build: no XIP to avoid
#endif
#ifndef __not_in_flash
#define __not_in_flash(g)
#endif

// Odd taps j = 1,3,...,31 in Q15 (tools/decim96/design.py); centre is 16384.
// Non-const on purpose: .data lives in SRAM, a const table would sit in flash.
static int16_t s_odd_q15[PL_DECIM96_PAIRS] = {
    10390, -3358, 1894, -1231, 843, -587, 407, -278, 185, -119, 73, -42, 23, -11, 4, -1,
};

void __not_in_flash_func(pl_dsp_rt_decim96_reset)(pl_decim96_t *st) {
    memset(st->hist, 0, sizeof(st->hist));
}

static inline int16_t pl_decim_sat(int32_t acc) {
    // Round, drop Q15. |acc| < 2^31 for any s16 input (sum|h| ~ 1.3).
    int32_t v = (acc + (1 << 14)) >> 15;
    return (int16_t)(v > 32767 ? 32767 : (v < -32768 ? -32768 : v));
}

void __not_in_flash_func(pl_dsp_rt_decim96_process)(pl_decim96_t *st, int16_t *work, uint32_t out_frames) {
    // work[0 .. HIST) <- history; work[HIST ..) already holds 2*out_frames new frames.
    memcpy(work, st->hist, sizeof(st->hist));
    const uint32_t in_frames = 2u * out_frames;
    // Save the new history first (the last 62 frames of history+input) -- the
    // tail lies above anything the in-place output below overwrites.
    memcpy(st->hist, work + 2u * in_frames, sizeof(st->hist));

    // Output m is centred on work frame 2m + 31 (even offset from the window
    // start 2m): y = 0.5 x[c] + sum_{j odd} h[j] (x[c-j] + x[c+j]).
    // Output frame m is written to work frame m <= 2m, and later outputs only
    // read frames >= 2(m+1), so a write never lands on a frame still needed.
    for (uint32_t m = 0; m < out_frames; m++) {
        const int16_t *w = work + 2u * (2u * m); // window start (frame 2m)
        const int16_t *c = w + 2u * 31u;         // centre frame
        int32_t accl = 16384 * (int32_t)c[0];
        int32_t accr = 16384 * (int32_t)c[1];
        for (uint32_t k = 0; k < PL_DECIM96_PAIRS; k++) {
            const uint32_t j = 2u * k + 1u;
            const int16_t *lo = c - 2u * j;
            const int16_t *hi = c + 2u * j;
            const int32_t h = s_odd_q15[k];
            accl += h * ((int32_t)lo[0] + (int32_t)hi[0]);
            accr += h * ((int32_t)lo[1] + (int32_t)hi[1]);
        }
        work[2u * m] = pl_decim_sat(accl);
        work[2u * m + 1u] = pl_decim_sat(accr);
    }
}
