// Host test for src/voice_dsp.c (HD voice step 7).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_voice_dsp.c \
//      firmware/src/voice_dsp.c -lm -o /tmp/test_voice_dsp && /tmp/test_voice_dsp
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "voice_dsp.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

#define TWO_PI 6.283185307179586

// RMS of a resampled 48 kHz sine of amplitude 16000, after settling.
static double down_rms(uint32_t ratio, double hz) {
    pl_voice_down_t d;
    pl_voice_down_init(&d, ratio);
    int16_t in[2 * 800], out[120];
    double phase = 0, sum = 0;
    size_t count = 0;
    for (int block = 0; block < 100; block++) {
        size_t need = pl_voice_down_needed(&d, 120);
        CHECK(need == 120 * ratio);
        for (size_t i = 0; i < need; i++) {
            in[2 * i] = in[2 * i + 1] = (int16_t)(16000 * sin(phase));
            phase += TWO_PI * hz / 48000.0;
        }
        pl_voice_down_run(&d, in, out, 120);
        for (int i = 0; block >= 2 && i < 120; i++) {
            sum += (double)out[i] * out[i];
            count++;
        }
    }
    return sqrt(sum / (double)count);
}

static void test_down_response(void) {
    double ref = 16000 / sqrt(2.0);
    CHECK(fabs(down_rms(3, 300) / ref - 1) < 0.02);
    CHECK(fabs(down_rms(3, 3000) / ref - 1) < 0.03);
    CHECK(down_rms(3, 11000) / ref < 0.02); // would alias to 5 kHz
    CHECK(down_rms(3, 15000) / ref < 0.02);
    CHECK(fabs(down_rms(6, 1000) / ref - 1) < 0.02);
    CHECK(down_rms(6, 6000) / ref < 0.02); // would alias to 2 kHz
}

static void test_down_downmix(void) {
    pl_voice_down_t d;
    pl_voice_down_init(&d, 3);
    int16_t in[2 * 360], out[120];
    for (int i = 0; i < 360; i++) {
        in[2 * i] = 10000;
        in[2 * i + 1] = 2000;
    }
    for (int block = 0; block < 3; block++) pl_voice_down_run(&d, in, out, 120);
    CHECK(abs(out[119] - 6000) <= 3);
}

static void test_down_ppm(void) {
    pl_voice_down_t d;
    static int16_t in[2 * 800];
    int16_t out[120];
    const int ppm[] = {-1000, -37, 0, 250, 1000};
    for (size_t k = 0; k < sizeof(ppm) / sizeof(ppm[0]); k++) {
        pl_voice_down_init(&d, 3);
        pl_voice_down_set_ppm(&d, ppm[k]);
        uint64_t used = 0;
        const int blocks = 20000; // 150 s
        for (int i = 0; i < blocks; i++) {
            size_t need = pl_voice_down_needed(&d, 120);
            CHECK(need >= 359 && need <= 361);
            pl_voice_down_run(&d, in, out, 120);
            used += need;
        }
        double got = ((double)used / (360.0 * blocks) - 1) * 1e6;
        CHECK(fabs(got - ppm[k]) < 2);
    }
}

static void test_up(void) {
    pl_voice_up_t u;
    pl_voice_up_init(&u);
    int16_t in[60], out[120];
    double phase = 0, worst = 0;
    for (int block = 0; block < 20; block++) {
        for (int i = 0; i < 60; i++, phase += TWO_PI * 1000 / 8000.0) in[i] = (int16_t)(10000 * sin(phase));
        pl_voice_up_run(&u, in, 60, out);
        for (int i = 0; block > 0 && i < 120; i++) {
            // Output is 16 kHz, delayed by 4 input samples.
            double t = (block * 120 + i) / 2.0 - 4.0;
            double want = 10000 * sin(TWO_PI * 1000 / 8000.0 * t);
            if (fabs(out[i] - want) > worst) worst = fabs(out[i] - want);
        }
    }
    CHECK(worst < 300);
}

// Host writes 48 frames per host-ms into the ring; SCO takes a packet every
// 7.5 ms (with jitter on the observation). Returns the final servo ppm.
static int32_t simulate(double host_ppm, int seconds, uint32_t *underruns, uint32_t *trims, uint32_t *min_fill,
                        uint32_t *max_fill) {
    pl_voice_pace_t p;
    pl_voice_pace_init(&p);
    pl_voice_down_t d;
    pl_voice_down_init(&d, 3);
    static int16_t in[2 * 800];
    int16_t out[120];
    double produced = 0, fill = 0;
    *underruns = *trims = 0;
    *min_fill = 1000000;
    *max_fill = 0;
    double next_ms = 0;
    srand(1);
    for (int t = 0; t < seconds * 400 / 3; t++) {
        double now_ms = t * 7.5 + (rand() % 100) / 100.0; // up to 1 ms late
        while (next_ms <= now_ms) {
            produced += 48.0;
            next_ms += 1.0 / (1.0 + host_ppm * 1e-6);
        }
        fill += floor(produced);
        produced -= floor(produced);
        pl_voice_down_set_ppm(&d, p.ppm);
        size_t need = pl_voice_down_needed(&d, 120);
        pl_voice_pace_act_t act = pl_voice_pace_step(&p, (uint32_t)fill, (uint32_t)need, true);
        if (act == PL_VOICE_PACE_UNDERRUN) (*underruns)++;
        if (act == PL_VOICE_PACE_TRIM) {
            (*trims)++;
            fill = PL_VOICE_FILL_TARGET;
        }
        if (act == PL_VOICE_PACE_PLAY || act == PL_VOICE_PACE_TRIM) {
            if (t * 7.5 > 1000) {
                if (fill < *min_fill) *min_fill = (uint32_t)fill;
                if (fill > *max_fill) *max_fill = (uint32_t)fill;
            }
            pl_voice_down_run(&d, in, out, 120);
            fill -= (double)need;
        }
    }
    return p.ppm;
}

static void test_pace_tracks_drift(void) {
    const double drift[] = {-200, -50, 0, 50, 200};
    for (size_t k = 0; k < sizeof(drift) / sizeof(drift[0]); k++) {
        uint32_t und, trim, lo, hi;
        int32_t ppm = simulate(drift[k], 300, &und, &trim, &lo, &hi);
        CHECK(und == 0 && trim == 0);
        CHECK(lo > 720);  // never below 15 ms
        CHECK(hi < 2400); // never above 50 ms
        CHECK(fabs(ppm - drift[k]) < 60);
    }
}

static void test_pace_edges(void) {
    pl_voice_pace_t p;
    pl_voice_pace_init(&p);
    CHECK(pl_voice_pace_step(&p, 0, 360, true) == PL_VOICE_PACE_SILENCE);
    CHECK(pl_voice_pace_step(&p, PL_VOICE_FILL_TARGET - 1, 360, true) == PL_VOICE_PACE_SILENCE);
    CHECK(pl_voice_pace_step(&p, PL_VOICE_FILL_TARGET, 360, true) == PL_VOICE_PACE_PLAY);
    CHECK(pl_voice_pace_step(&p, 100, 360, true) == PL_VOICE_PACE_UNDERRUN);
    CHECK(pl_voice_pace_step(&p, 100, 360, true) == PL_VOICE_PACE_SILENCE); // re-priming
    CHECK(pl_voice_pace_step(&p, PL_VOICE_FILL_TARGET, 360, true) == PL_VOICE_PACE_PLAY);
    CHECK(pl_voice_pace_step(&p, 100, 360, false) == PL_VOICE_PACE_SILENCE); // host stopped
    CHECK(pl_voice_pace_step(&p, PL_VOICE_FILL_TRIM + 1, 360, true) == PL_VOICE_PACE_TRIM);
    for (int i = 0; i < 100000; i++) (void)pl_voice_pace_step(&p, 3800, 360, true);
    CHECK(p.ppm == PL_VOICE_PPM_MAX);
}

static void test_volume(void) {
    CHECK(pl_voice_level_to_gain(0) == 0);
    CHECK(pl_voice_level_to_gain(127) == 15);
    CHECK(pl_voice_level_to_gain(200) == 15);
    for (uint8_t g = 0; g <= 15; g++) CHECK(pl_voice_level_to_gain(pl_voice_gain_to_level(g)) == g);
}

static void test_verdict(void) {
    pl_voice_window_t good = {.window_us = 1000000, .rx_bytes = 8000, .rx_nominal_bytes_per_s = 8000,
                              .frames = 133, .plc_frames = 2, .mic_open = true, .cpu_permille = 50};
    CHECK(pl_voice_window_verdict(&good) == 0);
    pl_voice_window_t w = good;
    w.plc_frames = 3;
    CHECK(pl_voice_window_verdict(&w) == PL_VOICE_FAIL_PLC);
    // Bead pico-link-1q4u.10: 30% is the measured healthy load, not a fault.
    w = good;
    w.cpu_permille = 300;
    CHECK(pl_voice_window_verdict(&w) == 0);
    w = good;
    w.rx_bytes = 7000;
    CHECK(pl_voice_window_verdict(&w) == PL_VOICE_FAIL_RX_STALL);
    w = good;
    w.mic_underruns = 1;
    CHECK(pl_voice_window_verdict(&w) == PL_VOICE_FAIL_MIC);
    w.mic_open = false;
    CHECK(pl_voice_window_verdict(&w) == 0);
    w = good;
    w.dn_underruns = 1;
    w.dn_trims = 1;
    w.tx_errors = 1;
    w.uart_errors = 1;
    w.cpu_permille = 450;
    CHECK(pl_voice_window_verdict(&w) == (PL_VOICE_FAIL_DN_UNDERRUN | PL_VOICE_FAIL_DN_OVERRUN | PL_VOICE_FAIL_TX |
                                          PL_VOICE_FAIL_UART | PL_VOICE_FAIL_CPU));
}

static int32_t peak_abs(const int16_t *x, size_t n) {
    int32_t peak = 0;
    for (size_t i = 0; i < n; i++) {
        if (abs(x[i]) > peak) peak = abs(x[i]);
    }
    return peak;
}

static void fill(int16_t *x, size_t n, int16_t v) {
    for (size_t i = 0; i < n; i++) x[i] = v;
}

static const float BOOSTS[] = {1.0f, 1.4125375f, 1.9952623f, 2.8183829f, 3.9810717f,
                              5.6234133f, 7.9432823f};

static void test_limiter_off_is_bit_exact(void) {
    pl_voice_limiter_t l;
    pl_voice_limiter_init(&l);
    int16_t in[120], out[120];
    // Fresh and Off: the input is used as it is, full scale included.
    for (int f = 0; f < 200; f++) {
        for (int i = 0; i < 120; i++) in[i] = (int16_t)(rand() % 65536 - 32768);
        in[0] = INT16_MIN;
        fill(out, 120, 0x1234);
        CHECK(!pl_voice_limiter_run(&l, 1.0f, in, 120, out));
        for (int i = 0; i < 120; i++) CHECK(out[i] == 0x1234);
    }
    // After a boost, Off gets back to bit-exact, from above and below unity.
    for (int loud = 0; loud < 2; loud++) {
        fill(in, 120, loud ? 32767 : 100);
        for (int f = 0; f < 100; f++) CHECK(pl_voice_limiter_run(&l, BOOSTS[4], in, 120, out));
        CHECK(loud ? l.gain < 1.0f : l.gain > 3.9f);
        CHECK(pl_voice_limiter_run(&l, 1.0f, in, 120, out)); // one ramp frame
        CHECK(!pl_voice_limiter_run(&l, 1.0f, in, 120, out));
        CHECK(l.gain == 1.0f && !l.limiting && !l.at_ceiling);
    }
}

static void test_limiter_ceiling(void) {
    pl_voice_limiter_t l;
    pl_voice_limiter_init(&l);
    int16_t in[120], out[120];
    float target = 1.0f;
    int32_t worst = 0;
    srand(1);
    for (int f = 0; f < 200000; f++) {
        if (rand() % 20 == 0) target = BOOSTS[rand() % 7];
        size_t n = rand() % 4 == 0 ? (size_t)(rand() % 120) + 1u : 120u;
        int32_t amp = rand() % 3 == 0 ? 32767 : rand() % 3000;
        for (size_t i = 0; i < n; i++) in[i] = (int16_t)(rand() % (2 * amp + 1) - amp);
        if (rand() % 10 == 0) in[rand() % n] = INT16_MIN;
        if (!pl_voice_limiter_run(&l, target, in, n, out)) {
            CHECK(target == 1.0f);
            continue;
        }
        int32_t got = peak_abs(out, n);
        if (target > 1.0f) {
            if (got > worst) worst = got;
            CHECK(got <= PL_VOICE_LIM_CEILING);
        } else {
            int32_t in_peak = peak_abs(in, n);
            CHECK(got <= (in_peak > PL_VOICE_LIM_CEILING ? in_peak : PL_VOICE_LIM_CEILING));
        }
    }
    printf("limiter: worst boosted peak %d (ceiling %d)\n", (int)worst, PL_VOICE_LIM_CEILING);
}

// The attack is a gain step at a frame boundary; the release is continuous.
static void test_limiter_steps_and_release(void) {
    pl_voice_limiter_t l;
    pl_voice_limiter_init(&l);
    int16_t in[120], out[120];
    float t = BOOSTS[4];
    fill(in, 120, 1000);
    for (int f = 0; f < 100; f++) CHECK(pl_voice_limiter_run(&l, t, in, 120, out));
    CHECK(out[119] == 3981); // settled at +12 dB
    double before = out[119] / 1000.0;
    fill(in, 120, 14656); // 6 dB over what fits at +12
    CHECK(pl_voice_limiter_run(&l, t, in, 120, out));
    double after = out[0] / 14656.0;
    double step_db = 20.0 * log10(after / before);
    printf("limiter: attack step %.2f dB at the frame boundary\n", step_db);
    CHECK(step_db < -5.9 && step_db > -6.1);
    for (int i = 0; i < 120; i++) CHECK(abs(out[i] - PL_VOICE_LIM_CEILING) <= 1); // flat: no ramp, no clip

    // Release: monotonic, no jump at any boundary, ~30 dB/s.
    fill(in, 120, 1000);
    int prev = (int)lrint(1000 * after), max_jump = 0, frames = 0;
    do {
        CHECK(pl_voice_limiter_run(&l, t, in, 120, out));
        for (int i = 0; i < 120; i++) {
            int jump = out[i] - prev;
            CHECK(jump >= 0);
            if (jump > max_jump) max_jump = jump;
            prev = out[i];
        }
        frames++;
    } while (l.gain < t && frames < 1000);
    printf("limiter: released 6 dB in %.0f ms, largest sample step %d/1000\n", frames * 7.5, max_jump);
    CHECK(frames * 7.5 > 185 && frames * 7.5 < 225);
    CHECK(max_jump <= 2);

    // Lowering the boost ramps across the frame rather than stepping.
    CHECK(pl_voice_limiter_run(&l, BOOSTS[1], in, 120, out));
    CHECK(out[0] == 3981 && out[119] < 1450 && l.gain == BOOSTS[1]);
}

// The top rung, +18 dB: full-scale input of either sign stays at the ceiling.
static void test_limiter_ceiling_at_top_step(void) {
    pl_voice_limiter_t l;
    pl_voice_limiter_init(&l);
    int16_t in[120], out[120];
    fill(in, 120, 1000);
    for (int f = 0; f < 200; f++) CHECK(pl_voice_limiter_run(&l, BOOSTS[6], in, 120, out));
    CHECK(out[119] == 7943); // settled at +18 dB
    for (int f = 0; f < 4; f++) {
        fill(in, 120, f % 2 ? INT16_MIN : INT16_MAX);
        CHECK(pl_voice_limiter_run(&l, BOOSTS[6], in, 120, out));
        CHECK(peak_abs(out, 120) <= PL_VOICE_LIM_CEILING && l.at_ceiling);
    }
}

static void test_limiter_flag(void) {
    pl_voice_limiter_t l;
    pl_voice_limiter_init(&l);
    int16_t in[120], out[120];
    fill(in, 120, 20000); // needs ~8.7 dB of reduction at +12
    int first = -1;
    for (int f = 0; f < 200; f++) {
        CHECK(pl_voice_limiter_run(&l, BOOSTS[4], in, 120, out));
        CHECK(l.at_ceiling);
        if (l.limiting && first < 0) first = f;
    }
    CHECK(first >= 132 && first <= 134 && l.limiting); // 1 s of 7.5 ms frames
    fill(in, 120, 100);
    int frames = 0;
    while (l.limiting && frames < 100) {
        CHECK(pl_voice_limiter_run(&l, BOOSTS[4], in, 120, out));
        CHECK(!l.at_ceiling);
        frames++;
    }
    CHECK(frames > 1 && frames < 20); // clears once back within 6 dB
}

int main(void) {
    test_limiter_off_is_bit_exact();
    test_limiter_ceiling();
    test_limiter_steps_and_release();
    test_limiter_ceiling_at_top_step();
    test_limiter_flag();
    test_down_response();
    test_down_downmix();
    test_down_ppm();
    test_up();
    test_pace_tracks_drift();
    test_pace_edges();
    test_volume();
    test_verdict();
    printf("PASS (%d checks)\n", g_checks);
    return 0;
}
