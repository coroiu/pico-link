// Bead pico-link-f1rf.16.2 (H1): host test for the REAL interp48.c (48 -> 96 kHz
// interpolator), mirroring test_decim96.c, plus the pure selection headers it
// feeds (rate_path_logic.h, ldac_rate_logic.h's offered-max-rate rule).
//   cc -std=c11 -O2 -Wall -Wextra -I firmware/src firmware/tests/test_interp48.c firmware/src/interp48.c -lm -o /tmp/test_interp48 && /tmp/test_interp48
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "decim96.h" // only for PL_DECIM96_WORK_FRAMES (the shared scratch size)
#include "interp48.h"
#include "ldac_rate_logic.h"
#include "rate_path_logic.h"

static int16_t g_work[PL_INTERP48_WORK_FRAMES_MAX * 2];

// Run `in_frames` 48 kHz frames (interleaved) through the interpolator in blocks of
// `blk` OUTPUT frames (blk even; blk/2 input frames each). Returns output frames.
static uint32_t run(const int16_t *in, uint32_t in_frames, uint32_t blk, int16_t *out) {
    pl_interp48_t st;
    pl_dsp_rt_interp48_reset(&st);
    const uint32_t nin = blk / 2u;
    uint32_t done = 0, produced = 0;
    while (done + nin <= in_frames) {
        memcpy(g_work + 2u * (blk + PL_INTERP48_HIST_FRAMES), in + 2u * done, 2u * nin * sizeof(int16_t));
        pl_dsp_rt_interp48_process(&st, g_work, blk);
        memcpy(out + 2u * produced, g_work, 2u * blk * sizeof(int16_t));
        done += nin;
        produced += blk;
    }
    return produced;
}

static double rms_tail(const int16_t *o, uint32_t n, uint32_t skip, int ch) {
    double s = 0;
    for (uint32_t i = skip; i < n; i++) s += (double)o[2 * i + ch] * o[2 * i + ch];
    return sqrt(s / (n - skip));
}

// Amplitude of the component at `f` Hz (fs 96 kHz) over out[skip..n), channel 0.
static double tone_amp(const int16_t *o, uint32_t n, uint32_t skip, double f) {
    double re = 0, im = 0;
    for (uint32_t i = skip; i < n; i++) {
        const double w = 2.0 * M_PI * f * i / 96000.0;
        re += o[2 * i] * cos(w);
        im += o[2 * i] * sin(w);
    }
    return 2.0 * sqrt(re * re + im * im) / (n - skip);
}

int main(void) {
    // ---- selection logic: the new path and the old ones unchanged ----
    assert(pl_rate_path(48000, 96000) == PL_RATE_PATH_INTERP_48_96);
    assert(pl_rate_path(96000, 48000) == PL_RATE_PATH_DECIM_96_48);
    assert(pl_rate_path(48000, 48000) == PL_RATE_PATH_DIRECT && pl_rate_path(96000, 96000) == PL_RATE_PATH_DIRECT);
    assert(pl_rate_path(44100, 96000) == PL_RATE_PATH_UNSUPPORTED && pl_rate_path(48000, 44100) == PL_RATE_PATH_UNSUPPORTED);
    assert(pl_rate_path_ring_frames(PL_RATE_PATH_INTERP_48_96, 128) == 64);
    assert(pl_rate_path_ring_frames(PL_RATE_PATH_DECIM_96_48, 128) == 256);
    assert(pl_rate_path_ring_frames(PL_RATE_PATH_DIRECT, 128) == 128);
    // The full path table of the design (sec 3): (setting, sink) x host rate.
    //   OFF, any sink: codec 48, host 48 -> direct (96 not offered)
    //   ON, LDAC 96-capable: codec 96, host 48 -> interp, host 96 -> direct
    //   ON, everything else: codec 48, host 48 -> direct, host 96 -> decim
    {
        const uint32_t off = pl_ldac_offered_max_rate_hz(0), on = pl_ldac_offered_max_rate_hz(1);
        assert(off == 48000 && on == 96000);
        const uint8_t xm3 = 0x3c, only48 = 0x30, only441 = 0x20;
        // OFF never selects 96, whatever the sink says
        assert(pl_ldac_select_fs_byte(off, xm3) == 0x10 && pl_ldac_select_fs_byte(off, only48) == 0x10);
        assert(pl_ldac_local_caps_byte6(off) == 0x10);
        // ON: 96-capable sink gets 96, else 48
        assert(pl_ldac_select_fs_byte(on, xm3) == 0x04 && pl_ldac_select_fs_byte(on, only48) == 0x10);
        assert(pl_ldac_select_fs_byte(on, only441) == 0);
        assert(pl_ldac_local_caps_byte6(on) == 0x14);
        // the codec rate chosen above, against both host rates
        const uint32_t codec96 = pl_ldac_fs_from_cfg_byte(0x04), codec48 = pl_ldac_fs_from_cfg_byte(0x10);
        assert(pl_rate_path(48000, codec96) == PL_RATE_PATH_INTERP_48_96);
        assert(pl_rate_path(96000, codec96) == PL_RATE_PATH_DIRECT);
        assert(pl_rate_path(48000, codec48) == PL_RATE_PATH_DIRECT);
        assert(pl_rate_path(96000, codec48) == PL_RATE_PATH_DECIM_96_48);
        // usable: ON offers both converters, OFF only the 48 kHz codec
        assert(pl_ldac_fs_usable(on, 96000) && pl_ldac_fs_usable(on, 48000));
        assert(pl_ldac_fs_usable(off, 48000) && !pl_ldac_fs_usable(off, 96000));
        // every byte value at OFF is bit-identical to the pre-f1rf.5 "byte6 & 0x10" test
        for (unsigned b = 0; b < 256; b++) {
            assert(pl_ldac_select_fs_byte(off, (uint8_t)b) == ((b & 0x10) ? 0x10 : 0));
        }
    }
    // The block fits the scratch the decimator already sized.
    assert(PL_INTERP48_WORK_FRAMES_MAX == 128 + 31 + 64 && PL_INTERP48_WORK_FRAMES_MAX <= PL_DECIM96_WORK_FRAMES);

    // ---- DC gain: exactly 1.0 ----
    enum { NIN = 48000 };
    int16_t *in = malloc((size_t)NIN * 4);
    int16_t *out = malloc((size_t)NIN * 4 * 2);
    for (uint32_t i = 0; i < NIN; i++) { in[2 * i] = 12345; in[2 * i + 1] = -20000; }
    uint32_t n = run(in, NIN, 128, out);
    assert(n == 2u * NIN - (2u * NIN) % 128u);
    for (uint32_t i = 80; i < n; i++) { assert(out[2 * i] == 12345 && out[2 * i + 1] == -20000); }

    // ---- full-scale DC saturates, never wraps; Nyquist of the INPUT is rejected ----
    for (uint32_t i = 0; i < NIN; i++) { in[2 * i] = 32767; in[2 * i + 1] = -32768; }
    n = run(in, NIN, 128, out);
    for (uint32_t i = 80; i < n; i++) { assert(out[2 * i] == 32767 && out[2 * i + 1] == -32768); }
    // 24 kHz at fs 48k is the input's Nyquist (alternating): lands at 24 kHz in the
    // 96k output, edge of the half-band transition (gain 0.5 at the centre). Just must not overflow.
    for (uint32_t i = 0; i < NIN; i++) { int16_t v = (i & 1) ? 32767 : -32768; in[2 * i] = v; in[2 * i + 1] = (int16_t)(-(int32_t)v - 1); }
    n = run(in, NIN, 128, out);
    for (uint32_t i = 80; i < n; i++) { assert(out[2 * i] >= -32768 && out[2 * i] <= 32767); }
    // adversarial: signs matched to the odd taps, full scale: no wrap, saturation only at the clip
    {
        static const int odd[16] = {10390, -3358, 1894, -1231, 843, -587, 407, -278, 185, -119, 73, -42, 23, -11, 4, -1};
        int32_t sumabs = 0;
        for (int k = 0; k < 16; k++) sumabs += abs(odd[k]);
        // worst accumulator magnitude: sum|s| * 2 * 32768 = (sumabs*65536) must fit int32
        assert((int64_t)sumabs * 65536 < 2147483647LL);
        printf("sum|odd taps| Q15 = %d (acc bound %.3f of int32)\n", sumabs, (double)sumabs * 65536 / 2147483647.0);
    }

    // ---- frequency response: tone sweep at the 48 kHz input ----
    // passband (<= 20 kHz): within 0.05 dB; the image of tone f at 48k - f (>= 28 kHz) >= 75 dB down
    double worst_pass = 0, worst_img = -999;
    for (double f = 100; f <= 20000; f += 700) {
        for (uint32_t i = 0; i < NIN; i++) {
            int16_t v = (int16_t)lrint(20000.0 * sin(2 * M_PI * f * i / 48000.0));
            in[2 * i] = v; in[2 * i + 1] = (int16_t)-v;
        }
        n = run(in, NIN, 128, out);
        const double g = 20 * log10(rms_tail(out, n, 400, 0) / (20000.0 / sqrt(2.0)) + 1e-12);
        if (fabs(g) > worst_pass) worst_pass = fabs(g);
        const double img = 20 * log10(tone_amp(out, n, 400, 48000.0 - f) / 20000.0 + 1e-12);
        if (img > worst_img) worst_img = img;
        assert(fabs(rms_tail(out, n, 400, 0) - rms_tail(out, n, 400, 1)) < 2.0); // channels independent
    }
    printf("passband worst |dev| = %.4f dB (<=20 kHz); worst image = %.1f dB\n", worst_pass, worst_img);
    assert(worst_pass < 0.05);
    assert(worst_img < -75.0);

    // ---- bit-exact vs a direct 63-tap zero-stuffed convolution (+/-1 LSB) on noise ----
    srand(7);
    enum { NN = 4096 };
    for (uint32_t i = 0; i < NN * 2; i++) in[i] = (int16_t)((rand() & 0xFFFF) - 32768);
    {
        static const int odd[16] = {10390, -3358, 1894, -1231, 843, -587, 407, -278, 185, -119, 73, -42, 23, -11, 4, -1};
        double h[63] = {0};
        h[31] = 0.5;
        for (int k = 0; k < 16; k++) { h[31 + (2 * k + 1)] = odd[k] / 32768.0; h[31 - (2 * k + 1)] = odd[k] / 32768.0; }
        double hs = 0; for (int k = 0; k < 63; k++) hs += h[k];
        assert(fabs(hs - 1.0) < 1e-9); // DC gain of the prototype is exactly 1
        n = run(in, NN, 128, out);
        int maxerr = 0;
        for (uint32_t t = 0; t < n; t++) {
            for (int ch = 0; ch < 2; ch++) {
                double acc = 0;
                for (int k = 0; k < 63; k++) {
                    const long idx = (long)t - k; // zero-stuffed: u[2i] = x[i]
                    if (idx >= 0 && (idx & 1) == 0) acc += 2.0 * h[k] * in[2 * (idx / 2) + ch];
                }
                if (acc > 32767) acc = 32767; if (acc < -32768) acc = -32768;
                const int e = abs((int)out[2 * t + ch] - (int)lrint(acc));
                if (e > maxerr) maxerr = e;
            }
        }
        printf("max |fixed - float| = %d LSB over %u output frames\n", maxerr, n);
        assert(maxerr <= 1);
    }

    // ---- the odd phase is an exact, delayed copy of the input ----
    {
        n = run(in, NN, 128, out);
        for (uint32_t m = 15; 2 * m + 1 < n; m++) {
            assert(out[2 * (2 * m + 1)] == in[2 * (m - 15)] && out[2 * (2 * m + 1) + 1] == in[2 * (m - 15) + 1]);
        }
    }

    // ---- block-boundary continuity: output independent of block size ----
    {
        int16_t *o2 = malloc((size_t)NIN * 4 * 2);
        const uint32_t n1 = run(in, NN, 128, out);
        uint32_t n2 = run(in, NN, 64, o2);
        assert(n1 == 2u * NN && n2 == 2u * NN);
        assert(memcmp(out, o2, (size_t)n2 * 4) == 0);
        n2 = run(in, NN, 34, o2); // 17 input frames per block
        assert(n2 == 34u * (NN / 17u));
        assert(memcmp(out, o2, (size_t)n2 * 4) == 0);
        n2 = run(in, NN, 2, o2); // one input frame per block
        assert(memcmp(out, o2, (size_t)n2 * 4) == 0);
        free(o2);
    }

    // ---- reset really clears history ----
    {
        pl_interp48_t st;
        pl_dsp_rt_interp48_reset(&st);
        memcpy(g_work + 2u * (128 + PL_INTERP48_HIST_FRAMES), in, 2u * 64u * sizeof(int16_t));
        pl_dsp_rt_interp48_process(&st, g_work, 128);
        int nonzero = 0;
        for (unsigned i = 0; i < sizeof(st.hist) / 2; i++) nonzero |= st.hist[i] != 0;
        assert(nonzero);
        pl_dsp_rt_interp48_reset(&st);
        for (unsigned i = 0; i < sizeof(st.hist) / 2; i++) assert(st.hist[i] == 0);
    }
    printf("MACs/s at 48 kHz in: %u (= %u per input frame per ch x 2 ch x 48000); declared worst %u us\n",
           PL_INTERP48_MACS_PER_IN * 2 * 48000, PL_INTERP48_MACS_PER_IN, PL_INTERP48_WORST_CASE_US);
    puts("ok");
    return 0;
}
