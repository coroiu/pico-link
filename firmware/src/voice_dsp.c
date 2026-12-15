#include "voice_dsp.h"

#include <math.h>
#include <string.h>

#define PI_F 3.14159265358979f

static int16_t sat16(int32_t v) {
    return (int16_t)(v > 32767 ? 32767 : (v < -32768 ? -32768 : v));
}

// Hamming-windowed sinc sampled at offsets (i - centre), normalised to unity DC.
static void windowed_sinc(int16_t *coef, uint32_t taps, float cycles_per_tap) {
    float h[PL_VOICE_MAX_TAPS];
    float centre = (float)(taps - 1u) / 2.0f;
    float sum = 0.0f;
    for (uint32_t i = 0; i < taps; i++) {
        float x = (float)i - centre;
        float arg = 2.0f * PI_F * cycles_per_tap * x;
        float sinc = (x == 0.0f) ? 1.0f : sinf(arg) / arg;
        float window = 0.54f - 0.46f * cosf(2.0f * PI_F * (float)i / (float)(taps - 1u));
        h[i] = sinc * window;
        sum += h[i];
    }
    for (uint32_t i = 0; i < taps; i++) {
        coef[i] = sat16((int32_t)lroundf(h[i] / sum * 32768.0f));
    }
}

void pl_voice_down_init(pl_voice_down_t *d, uint32_t ratio) {
    pl_voice_down_init_fs(d, ratio, 48000u);
}

void pl_voice_down_init_fs(pl_voice_down_t *d, uint32_t ratio, uint32_t in_fs_hz) {
    memset(d, 0, sizeof(*d));
    d->ratio = ratio;
    // 8 kHz out (ratio 6 at 48 kHz, 12 at 96 kHz) gets the long filter.
    bool narrow = in_fs_hz / ratio <= 8000u;
    d->taps = narrow ? PL_VOICE_MAX_TAPS : 64u;
    // Cutoff a little under the output Nyquist: 7.2 kHz / 3.5 kHz, as a
    // fraction of the input rate.
    windowed_sinc(d->coef, d->taps, narrow ? 3500.0f / (float)in_fs_hz : 7200.0f / (float)in_fs_hz);
    pl_voice_down_set_ppm(d, 0);
}

void pl_voice_down_set_ppm(pl_voice_down_t *d, int32_t ppm) {
    int64_t nominal = (int64_t)d->ratio << 32;
    d->step_q32 = (uint64_t)(nominal + nominal / 1000000 * ppm);
}

size_t pl_voice_down_needed(const pl_voice_down_t *d, size_t n_out) {
    return (size_t)(((uint64_t)d->frac_q32 + (uint64_t)n_out * d->step_q32) >> 32);
}

// FIR ending `age` samples before the newest one.
static int32_t fir(const pl_voice_down_t *d, uint32_t age) {
    uint32_t len = d->taps + 1u;
    const int16_t *x = &d->hist[d->pos + len - 1u - age]; // newest of the doubled line
    int64_t acc = 0;
    for (uint32_t i = 0; i < d->taps; i++) {
        acc += (int32_t)d->coef[i] * x[-(int32_t)i];
    }
    return (int32_t)(acc >> 15);
}

void pl_voice_down_run(pl_voice_down_t *d, const int16_t *stereo, int16_t *out, size_t n_out) {
    uint32_t len = d->taps + 1u;
    for (size_t k = 0; k < n_out; k++) {
        uint64_t at = (uint64_t)d->frac_q32 + d->step_q32;
        for (uint32_t n = (uint32_t)(at >> 32); n > 0; n--) {
            int16_t mono = (int16_t)(((int32_t)stereo[0] + stereo[1]) / 2);
            stereo += 2;
            d->hist[d->pos] = mono;
            d->hist[d->pos + len] = mono;
            d->pos = (d->pos + 1u) % len;
        }
        d->frac_q32 = (uint32_t)at;
        int32_t older = fir(d, 1u);
        int32_t newer = fir(d, 0u);
        int32_t f = (int32_t)(d->frac_q32 >> 17); // Q15
        out[k] = sat16(older + (int32_t)(((int64_t)(newer - older) * f) >> 15));
    }
}

void pl_voice_up_init(pl_voice_up_t *u) {
    memset(u, 0, sizeof(*u));
    // Half-sample interpolator: sinc at offsets -3.5 .. +3.5 input samples.
    windowed_sinc(u->coef, PL_VOICE_UP_TAPS, 0.5f);
}

void pl_voice_up_run(pl_voice_up_t *u, const int16_t *in, size_t n, int16_t *out) {
    for (size_t k = 0; k < n; k++) {
        memmove(&u->hist[0], &u->hist[1], (PL_VOICE_UP_TAPS - 1u) * sizeof(u->hist[0]));
        u->hist[PL_VOICE_UP_TAPS - 1u] = in[k];
        int32_t acc = 0;
        for (uint32_t i = 0; i < PL_VOICE_UP_TAPS; i++) {
            acc += (int32_t)u->coef[i] * u->hist[i];
        }
        out[2u * k] = u->hist[PL_VOICE_UP_TAPS / 2u - 1u];
        out[2u * k + 1u] = sat16(acc >> 15);
    }
}

void pl_voice_limiter_init(pl_voice_limiter_t *l) {
    *l = (pl_voice_limiter_t){.gain = 1.0f};
}

bool pl_voice_limiter_run(pl_voice_limiter_t *l, float target, const int16_t *in, size_t n, int16_t *out) {
    bool off = target == 1.0f;
    if ((off && l->gain == 1.0f) || n == 0) {
        if (off) {
            l->held = 0;
            l->limiting = l->at_ceiling = false;
        }
        return false;
    }
    int32_t peak = 0;
    for (size_t i = 0; i < n; i++) {
        int32_t mag = in[i] < 0 ? -(int32_t)in[i] : in[i];
        if (mag > peak) peak = mag;
    }
    float max = peak > 0 ? (float)PL_VOICE_LIM_CEILING / (float)peak : INFINITY;
    // Off never attenuates below unity, but what is left of the boost on its
    // way out is still limited.
    if (off && max < 1.0f) max = 1.0f;
    if (n != l->release_n) {
        l->release_n = n;
        l->release = exp2f(PL_VOICE_LIM_RELEASE_DB_PER_S * (float)n / ((float)PL_VOICE_MIC_FS * 6.0206f));
    }
    float g0 = fminf(l->gain, max); // instant attack
    float g1 = fminf(fminf(l->gain * l->release, target), max);
    float step = (g1 - g0) / (float)n;
    for (size_t i = 0; i < n; i++) {
        out[i] = sat16((int32_t)lrintf((float)in[i] * (g0 + step * (float)i)));
    }
    l->gain = off && g1 <= 1.0f ? 1.0f : g1;
    l->at_ceiling = !off && max < target;
    if (!off && g1 <= 0.5f * target) {
        if (l->held < PL_VOICE_LIM_FLAG_SAMPLES) l->held += (uint32_t)n;
    } else {
        l->held = 0;
    }
    l->limiting = l->held >= PL_VOICE_LIM_FLAG_SAMPLES;
    return true;
}

// Fill falls by 0.048 frames/s per ppm, so these give a ~10 s critically damped
// loop; the EMA (~0.5 s) hides the 7.5 ms read sawtooth.
#define KP_PPM_PER_FRAME 2.0f
#define KI_PPM_PER_FRAME_S 0.05f

void pl_voice_pace_init(pl_voice_pace_t *p) {
    pl_voice_pace_init_fs(p, 48000u);
}

void pl_voice_pace_init_fs(pl_voice_pace_t *p, uint32_t fs_hz) {
    memset(p, 0, sizeof(*p));
    p->fs_hz = fs_hz;
}

uint32_t pl_voice_pace_target_frames(const pl_voice_pace_t *p) {
    return PL_VOICE_FILL_TARGET_MS * (p->fs_hz / 1000u);
}

uint32_t pl_voice_pace_trim_frames(const pl_voice_pace_t *p) {
    return PL_VOICE_FILL_TRIM_MS * (p->fs_hz / 1000u);
}

static float clampf(float v, float limit) {
    return v > limit ? limit : (v < -limit ? -limit : v);
}

pl_voice_pace_act_t pl_voice_pace_step(pl_voice_pace_t *p, uint32_t fill, uint32_t need, bool host_active) {
    pl_voice_pace_act_t act = PL_VOICE_PACE_PLAY;
    const uint32_t target = pl_voice_pace_target_frames(p);
    if (!p->primed) {
        if (fill < target) {
            return PL_VOICE_PACE_SILENCE;
        }
        p->primed = true;
        p->fill_ema = (float)target;
    }
    if (fill > pl_voice_pace_trim_frames(p)) {
        fill = target;
        p->fill_ema = (float)fill;
        act = PL_VOICE_PACE_TRIM;
    } else if (fill < need) {
        p->primed = false; // the learned integral survives
        return host_active ? PL_VOICE_PACE_UNDERRUN : PL_VOICE_PACE_SILENCE;
    }
    p->fill_ema += ((float)fill - p->fill_ema) / 64.0f;
    // The gains are tuned per 48 kHz frame: scale the error to 48 kHz frames
    // (x1.0f exactly at 48 kHz) and divide `need` by the real rate.
    float err = (p->fill_ema - (float)target) * (48000.0f / (float)p->fs_hz);
    p->integral_ppm = clampf(p->integral_ppm + KI_PPM_PER_FRAME_S * err * (float)need / (float)p->fs_hz,
                             (float)PL_VOICE_PPM_MAX);
    p->ppm = (int32_t)clampf(KP_PPM_PER_FRAME * err + p->integral_ppm, (float)PL_VOICE_PPM_MAX);
    return act;
}

uint8_t pl_voice_level_to_gain(uint8_t level) {
    uint32_t l = level > 127u ? 127u : level;
    return (uint8_t)((l * 15u + 63u) / 127u);
}

uint8_t pl_voice_gain_to_level(uint8_t gain) {
    uint32_t g = gain > 15u ? 15u : gain;
    return (uint8_t)((g * 127u + 7u) / 15u);
}

uint32_t pl_voice_window_verdict(const pl_voice_window_t *w) {
    uint32_t fail = 0;
    if (w->dn_underruns != 0) fail |= PL_VOICE_FAIL_DN_UNDERRUN;
    if (w->dn_overruns != 0 || w->dn_trims != 0) fail |= PL_VOICE_FAIL_DN_OVERRUN;
    if (w->tx_errors != 0) fail |= PL_VOICE_FAIL_TX;
    uint64_t expected = (uint64_t)w->rx_nominal_bytes_per_s * w->window_us / 1000000u;
    if ((uint64_t)w->rx_bytes * 10u < expected * 9u) fail |= PL_VOICE_FAIL_RX_STALL;
    if ((uint64_t)w->plc_frames * 50u > w->frames) fail |= PL_VOICE_FAIL_PLC;
    if (w->mic_open && (w->mic_underruns != 0 || w->mic_trimmed != 0 || w->mic_dropped != 0)) {
        fail |= PL_VOICE_FAIL_MIC;
    }
    if (w->uart_errors != 0) fail |= PL_VOICE_FAIL_UART;
    if (w->cpu_permille > 400u) fail |= PL_VOICE_FAIL_CPU;
    return fail;
}
