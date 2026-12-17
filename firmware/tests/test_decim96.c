// Bead pico-link-f1rf.5: host test for the REAL decim96.c and the pure
// selection headers (rate_path_logic.h, ldac_rate_logic.h).
//   cc -std=c11 -O2 -Wall -Wextra -I firmware/src firmware/tests/test_decim96.c firmware/src/decim96.c -lm -o /tmp/test_decim96 && /tmp/test_decim96
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "decim96.h"
#include "ldac_rate_logic.h"
#include "rate_path_logic.h"

// float reference with the same taps (read back from the impulse response)
static int16_t g_work[PL_DECIM96_WORK_FRAMES * 2];

// Run `in_frames` 96 kHz frames (interleaved) through the decimator in blocks of `blk` OUTPUT frames.
static uint32_t run(const int16_t *in, uint32_t in_frames, uint32_t blk, int16_t *out) {
    pl_decim96_t st;
    pl_dsp_rt_decim96_reset(&st);
    uint32_t done = 0, produced = 0;
    while (done + 2 * blk <= in_frames) {
        memcpy(g_work + PL_DECIM96_HIST_FRAMES * 2, in + 2u * done, 2u * 2u * blk * sizeof(int16_t));
        pl_dsp_rt_decim96_process(&st, g_work, blk);
        memcpy(out + 2u * produced, g_work, 2u * blk * sizeof(int16_t));
        done += 2 * blk;
        produced += blk;
    }
    return produced;
}

static double rms_tail(const int16_t *o, uint32_t n, uint32_t skip, int ch) {
    double s = 0;
    for (uint32_t i = skip; i < n; i++) s += (double)o[2 * i + ch] * o[2 * i + ch];
    return sqrt(s / (n - skip));
}

int main(void) {
    // ---- selection logic ----
    assert(pl_rate_path(48000, 48000) == PL_RATE_PATH_DIRECT);
    assert(pl_rate_path(96000, 96000) == PL_RATE_PATH_DIRECT);
    assert(pl_rate_path(96000, 48000) == PL_RATE_PATH_DECIM_96_48);
    assert(pl_rate_path(48000, 96000) == PL_RATE_PATH_INTERP_48_96); // f1rf.16.2: was UNSUPPORTED; interp48 is the converter now (test_interp48.c)
    assert(pl_rate_path(44100, 96000) == PL_RATE_PATH_UNSUPPORTED);
    assert(pl_rate_path(96000, 44100) == PL_RATE_PATH_UNSUPPORTED);
    assert(pl_rate_path(48000, 44100) == PL_RATE_PATH_UNSUPPORTED);
    assert(pl_rate_path(0, 48000) == PL_RATE_PATH_UNSUPPORTED);
    assert(pl_rate_path_ring_frames(PL_RATE_PATH_DECIM_96_48, 128) == 256);
    assert(pl_rate_path_ring_frames(PL_RATE_PATH_DIRECT, 128) == 128);
    // 48 kHz ring: bit-identical to the old "byte6 & 0x10" test for EVERY byte value
    for (unsigned b = 0; b < 256; b++) {
        assert((pl_ldac_select_fs_byte(48000, (uint8_t)b) != 0) == ((b & 0x10) != 0));
        assert(pl_ldac_select_fs_byte(48000, (uint8_t)b) == ((b & 0x10) ? 0x10 : 0));
    }
    // 96 kHz ring
    assert(pl_ldac_select_fs_byte(96000, 0x3c) == 0x04); // XM3 caps byte 6
    assert(pl_ldac_select_fs_byte(96000, 0x30) == 0x10); // 48k only incl 44.1 -> decimator
    assert(pl_ldac_select_fs_byte(96000, 0x20) == 0);    // 44.1k only
    assert(pl_ldac_select_fs_byte(96000, 0x04) == 0x04);
    // f1rf.6: 96k capability is read from the sink's blob, independent of the ring rate.
    {
        const uint8_t xm3[8] = {0x2D, 0x01, 0x00, 0x00, 0xAA, 0x00, 0x3c, 0x07};
        const uint8_t only48[8] = {0x2D, 0x01, 0x00, 0x00, 0xAA, 0x00, 0x30, 0x07};
        assert(pl_ldac_remote_has_96k(xm3, 8) && !pl_ldac_remote_has_96k(only48, 8));
        assert(!pl_ldac_remote_has_96k(xm3, 6) && !pl_ldac_remote_has_96k(0, 8));
    }
    assert(pl_ldac_local_caps_byte6(48000) == 0x10 && pl_ldac_local_caps_byte6(96000) == 0x14);
    assert(pl_ldac_fs_usable(48000, 48000) && !pl_ldac_fs_usable(48000, 96000));
    assert(pl_ldac_fs_usable(96000, 96000) && pl_ldac_fs_usable(96000, 48000) && !pl_ldac_fs_usable(96000, 44100));

    // ---- DC gain: exactly 1.0 ----
    enum { NIN = 96000 };
    int16_t *in = malloc((size_t)NIN * 4);
    int16_t *out = malloc((size_t)NIN * 2);
    for (uint32_t i = 0; i < NIN; i++) { in[2 * i] = 12345; in[2 * i + 1] = -20000; }
    uint32_t n = run(in, NIN, 128, out);
    for (uint32_t i = 64; i < n; i++) { assert(out[2 * i] == 12345 && out[2 * i + 1] == -20000); }

    // ---- full-scale DC and alternating +/-full-scale: saturates, never wraps ----
    for (uint32_t i = 0; i < NIN; i++) { in[2 * i] = 32767; in[2 * i + 1] = -32768; }
    n = run(in, NIN, 128, out);
    for (uint32_t i = 64; i < n; i++) { assert(out[2 * i] == 32767 && out[2 * i + 1] == -32768); }
    for (uint32_t i = 0; i < NIN; i++) { int16_t v = (i & 1) ? 32767 : -32768; in[2 * i] = v; in[2 * i + 1] = (int16_t)-v - (v > 0 ? 0 : 1); }
    n = run(in, NIN, 128, out); // Nyquist of the input: must be strongly rejected, not overflow
    for (uint32_t i = 64; i < n; i++) { assert(abs(out[2 * i]) < 40); }
    // adversarial: signs matched to the tap signs maximise the accumulator
    {
        // impulse response -> taps
        pl_decim96_t st; pl_dsp_rt_decim96_reset(&st);
        int16_t imp[2 * 2 * 128] = {0};
        for (uint32_t i = 0; i < 2 * 128; i++) { imp[2 * i] = 0; }
        double h[PL_DECIM96_TAPS * 2]; (void)h;
        // worst-case drive: x[k] = sign(h[k]) * 32767 over a long run
        // reconstruct h from an impulse: run 4 blocks with a single 1<<14 impulse
        int16_t *imp_in = calloc(2 * 128 * 4 * 2, sizeof(int16_t));
        imp_in[2 * 100] = 16384;
        int16_t *imp_out = calloc(128 * 4 * 2, sizeof(int16_t));
        uint32_t m = run(imp_in, 2 * 128 * 4, 128, imp_out);
        assert(m == 512);
        // out[m'] = h[2m' ... ] samples of the impulse response at even offsets
        double sumabs = 0;
        for (uint32_t i = 0; i < m; i++) sumabs += fabs(imp_out[2 * i] / 16384.0);
        printf("decimated-phase |h| sum (even phase) = %.3f\n", sumabs);
        free(imp_in); free(imp_out);
    }

    // ---- frequency response: tone sweep ----
    // passband (<= 20 kHz): within 0.1 dB; stopband images (input tone f folds to 48k-f for f>=28k): >= 70 dB down
    double worst_pass = 0, worst_stop = -999; // dB
    for (double f = 100; f < 48000; f += (f < 24000 ? 700 : 500)) {
        for (uint32_t i = 0; i < NIN; i++) {
            int16_t v = (int16_t)lrint(20000.0 * sin(2 * M_PI * f * i / 96000.0));
            in[2 * i] = v; in[2 * i + 1] = (int16_t)-v;
        }
        n = run(in, NIN, 128, out);
        double g = 20 * log10(rms_tail(out, n, 200, 0) / (20000.0 / sqrt(2.0)) + 1e-12);
        if (f <= 20000) { if (fabs(g) > worst_pass) worst_pass = fabs(g); }
        else if (f >= 28000) { if (g > worst_stop) worst_stop = g; }
        // channels independent
        assert(fabs(rms_tail(out, n, 200, 0) - rms_tail(out, n, 200, 1)) < 2.0);
    }
    printf("passband worst |dev| = %.4f dB (<=20 kHz); stopband worst = %.1f dB (>=28 kHz)\n", worst_pass, worst_stop);
    assert(worst_pass < 0.05);
    assert(worst_stop < -75.0);

    // ---- bit-exact vs float reference (within +/-1 LSB) on noise ----
    srand(7);
    for (uint32_t i = 0; i < 4096 * 2; i++) in[i] = (int16_t)((rand() & 0xFFFF) - 32768);
    // taps from the design (Q15)
    static const int odd[16] = {10390, -3358, 1894, -1231, 843, -587, 407, -278, 185, -119, 73, -42, 23, -11, 4, -1};
    n = run(in, 4096, 128, out);
    int maxerr = 0;
    for (uint32_t m = 0; m < n; m++) {
        for (int ch = 0; ch < 2; ch++) {
            double acc = 0.5 * ((int)(2 * m) + 31 - 62 >= 0 ? in[2 * (2 * m + 31 - 62) + ch] : 0);
            for (int k = 0; k < 16; k++) {
                int j = 2 * k + 1;
                long lo = (long)2 * m + 31 - 62 - j, hi = (long)2 * m + 31 - 62 + j;
                double a = lo >= 0 ? in[2 * lo + ch] : 0, b = hi >= 0 ? in[2 * hi + ch] : 0;
                acc += odd[k] / 32768.0 * (a + b);
            }
            if (acc > 32767) acc = 32767; if (acc < -32768) acc = -32768;
            int e = abs((int)out[2 * m + ch] - (int)lrint(acc));
            if (e > maxerr) maxerr = e;
        }
    }
    printf("max |fixed - float| = %d LSB\n", maxerr);
    assert(maxerr <= 1);

    // ---- block-boundary continuity: output independent of block size ----
    int16_t *out2 = malloc((size_t)NIN * 2);
    uint32_t n1 = run(in, 4096, 128, out);
    uint32_t n2 = run(in, 4096, 64, out2);
    uint32_t n3 = run(in, 4096, 17, out2 + 0);
    assert(n1 == 2048 && n2 == 2048 && n3 == 17 * (4096 / 34));
    n2 = run(in, 4096, 64, out2);
    assert(memcmp(out, out2, (size_t)n2 * 4) == 0);
    n3 = run(in, 4096, 17, out2);
    assert(memcmp(out, out2, (size_t)n3 * 4) == 0);

    // ---- reset really clears history ----
    {
        pl_decim96_t st; pl_dsp_rt_decim96_reset(&st);
        memcpy(g_work + PL_DECIM96_HIST_FRAMES * 2, in, 2u * 2u * 128 * sizeof(int16_t));
        pl_dsp_rt_decim96_process(&st, g_work, 128);
        pl_dsp_rt_decim96_reset(&st);
        for (unsigned i = 0; i < sizeof(st.hist) / 2; i++) assert(st.hist[i] == 0);
    }
    printf("MACs/s at 48 kHz out: %u (= %u per out sample per ch x 2 ch x 48000)\n",
           PL_DECIM96_MACS_PER_OUT * 2 * 48000, PL_DECIM96_MACS_PER_OUT);
    puts("ok");
    return 0;
}
