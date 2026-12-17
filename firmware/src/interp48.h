// Bead pico-link-f1rf.16.2 (H1; design .planning/design/2026-12-17-hires-as-setting.md
// sec 3): the 48 -> 96 kHz interpolator, decim96's mirror. Used when the 96 kHz
// setting is ON, the headphones take LDAC at 96 kHz (so the codec runs at 96 kHz
// for the whole connection) but the host plays at 48 kHz.
//
// Same 63-tap half-band as decim96 (design.py, Kaiser beta 8.4, Q15), run as a
// zero-stuffed polyphase: with the zero-stuff x2 and a gain of 2 the filter has
// exactly two phases per input frame m:
//   y[2m+1] = x[m-15]                                 (centre tap, exact pass-through)
//   y[2m]   = 2 * sum_{k<16} h[k] * (x[m-15+k] + x[m-16-k])   (16 pair MACs)
// so the cost is 16 pair MACs per INPUT frame per channel (half of decim96 per
// output frame). DC gain exactly 1.0. Group delay 31 output samples (0.32 ms).
// Stereo interleaved s16.
//
// Where it runs: inside pl_a2dp_fill, between pl_pcm_read and pl_dsp_rt_process,
// same context as the encoder (core1 under PL_ENCODER_ON_CORE1). SRAM code, SRAM
// coefficients, named pl_dsp_rt_* so cmake/check_dsp_not_in_flash covers it.
//
// Block API (NOT in place -- output is twice the input, so it cannot overwrite
// its input in order): `work` holds, in frames,
//     [0, out_frames)                       output (written by the call)
//     [out_frames, out_frames + HIST)       history (the call fills it from st)
//     [out_frames + HIST, + out_frames/2)   the new input, written by the caller
// i.e. work needs PL_INTERP48_WORK_FRAMES(out_frames) frames, and the caller reads
// out_frames/2 ring frames to work + (out_frames + HIST) frames.
#ifndef PL_INTERP48_H
#define PL_INTERP48_H

#include <stdint.h>

#define PL_INTERP48_PAIRS 16u // odd tap pairs (same table as decim96)
// Input frames carried across blocks: x[m-31] .. x[m-1].
#define PL_INTERP48_HIST_FRAMES 31u
// Multiplies per output PAIR (two output frames) per channel: 16 pairs.
#define PL_INTERP48_MACS_PER_IN PL_INTERP48_PAIRS
// Largest block (OUTPUT frames, even) one call may be given: one LDAC unit.
#define PL_INTERP48_MAX_OUT_FRAMES 128u
// Work buffer in frames for a block of `out` output frames.
#define PL_INTERP48_WORK_FRAMES(out) ((out) + PL_INTERP48_HIST_FRAMES + (out) / 2u)
#define PL_INTERP48_WORK_FRAMES_MAX PL_INTERP48_WORK_FRAMES(PL_INTERP48_MAX_OUT_FRAMES)

// Declared worst case for one 128-output-frame block, microseconds; feeds a2dp.c's
// quiesce _Static_assert and the dwell_over_bound anomaly gate. Derivation:
// 64 input frames x 16 pairs = 1024 loop iterations at ~13 cycles = 13k cycles +
// ~1k cycles of memcpy/saturate = ~14k cycles = ~95 us at 150 MHz, XIP-free (SRAM
// code and data): half of decim96's compute for the same block, because the
// polyphase only filters one of the two output phases. Measured (f1rf.16.13, H5b,
// 2026-12-17, Pico 2 W, XM3 LDAC 990 at codec 96k, host 48k, 10 min): mean 90 us,
// per-1-s window max up to 379 us (203 of 593 windows over 200, 24 over 300;
// 0 resync_drops/ovr/und). The window max is inflated by IRQ preemption on core1
// and SRAM-bank contention, not by compute. The original 300 us (3.2x compute)
// was exceeded, so it is now 500 us = 1.32x the worst observed, the same margin
// decim96 carries (468 us observed vs 600 declared = 1.28x). The two converters
// are exclusive, so a2dp.c asserts 2000+2000+300+500 = 4800 us < 5000 us.
#define PL_INTERP48_WORST_CASE_US 500u

typedef struct {
    int16_t hist[PL_INTERP48_HIST_FRAMES * 2u]; // last 31 input frames of the previous block
} pl_interp48_t;

// Zero the history (stream start / resume / rate switch / any discontinuity). 124 B of state.
void pl_dsp_rt_interp48_reset(pl_interp48_t *st);

// See the block API above. out_frames even, <= PL_INTERP48_MAX_OUT_FRAMES.
void pl_dsp_rt_interp48_process(pl_interp48_t *st, int16_t *work, uint32_t out_frames);

#endif
