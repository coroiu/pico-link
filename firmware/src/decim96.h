// Bead pico-link-f1rf.5 (design .planning/design/2026-12-15-ldac-96khz.md sec 2):
// the 96 -> 48 kHz decimator, for a Hi-res (96 kHz) USB stream whose Bluetooth
// sink does not take 96 kHz (SBC / aptX / aptX HD / LDAC without the 96k bit).
//
// 63-tap linear-phase half-band FIR (Kaiser beta 8.4, tools/decim96/design.py):
// centre tap 0.5, even taps zero, 16 odd tap pairs. 17 multiplies per output
// sample per channel (symmetric pre-add), Q15 coefficients with an exact DC
// gain of 1.0. Group delay 31 input samples (0.32 ms). Stereo interleaved s16.
//
// Where it runs: inside pl_a2dp_fill, between pl_pcm_read and pl_dsp_rt_process,
// so DSP, the meter and every encoder see 48 kHz exactly as they do today.
// Same context as the encoder (core1 under PL_ENCODER_ON_CORE1). Hot code is
// __not_in_flash_func and named pl_dsp_rt_* so cmake/check_dsp_not_in_flash
// covers it; the coefficient table is in RAM for the same reason (a flash-
// lockout pause must not stall core1 on an XIP read).
//
// Block API, in place: the caller reads 2 * out_frames ring frames to
// work + PL_DECIM96_HIST_FRAMES frames; the decimator fills the first
// PL_DECIM96_HIST_FRAMES frames of `work` from its own history, then writes
// out_frames output frames at work[0 ..). Writes only trail reads, so the
// in-place layout is safe (see decim96.c).
#ifndef PL_DECIM96_H
#define PL_DECIM96_H

#include <stdint.h>

#define PL_DECIM96_TAPS 63u
#define PL_DECIM96_HIST_FRAMES (PL_DECIM96_TAPS - 1u) // 62 input frames carried across blocks
#define PL_DECIM96_PAIRS 16u                          // odd tap pairs
// Multiplies per output sample per channel: 16 pairs + the centre tap.
#define PL_DECIM96_MACS_PER_OUT (PL_DECIM96_PAIRS + 1u)
// Largest block (output frames) one call may be given.
#define PL_DECIM96_MAX_OUT_FRAMES 128u
// Work buffer size in frames for the largest block.
#define PL_DECIM96_WORK_FRAMES (PL_DECIM96_HIST_FRAMES + 2u * PL_DECIM96_MAX_OUT_FRAMES)

// Declared worst case for one 128-output-frame block, microseconds; feeds
// a2dp.c's quiesce _Static_assert. Derivation (f1rf.12): 128 out x 16 pairs =
// 2048 loop iterations, ~13 cycles each (4 ldrsh, 2 add, 2 mla, ptr math) plus
// ~1k cycles of memcpy/saturate = ~27k cycles = 180 us at 150 MHz, XIP-free
// (SRAM code, SRAM data), which matches the device mean of 180 us. The only
// inflation is IRQ preemption on core1 plus SRAM-bank contention: measured
// window max 475 us over 6 min on a Pico 2 W. 600 us = 3.3x the compute and
// 1.26x the worst observed; a flash/XIP miss is not a term here. The old
// 250 us was a compute-only estimate that ignored preemption. Re-measured in
// f1rf.16.13 (H5b, 2026-12-17, SBC host 96): mean 185 us, window max 315-468 us.
#define PL_DECIM96_WORST_CASE_US 600u

typedef struct {
    int16_t hist[PL_DECIM96_HIST_FRAMES * 2u]; // last 62 input frames of the previous block
} pl_decim96_t;

// Zero the history (stream start / resume / any discontinuity). Silence in,
// so the first output block ramps in over the 31-sample filter delay.
void pl_dsp_rt_decim96_reset(pl_decim96_t *st);

// See the block API above. out_frames <= PL_DECIM96_MAX_OUT_FRAMES.
void pl_dsp_rt_decim96_process(pl_decim96_t *st, int16_t *work, uint32_t out_frames);

#endif
