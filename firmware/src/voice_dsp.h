// Pure signal and pacing logic behind voice.c (HD voice step 7, design
// .planning/design/2026-12-07-hd-voice.md sec 3). No SDK or BTstack
// dependency: host-tested by tests/test_voice_dsp.c.
#ifndef PL_VOICE_DSP_H
#define PL_VOICE_DSP_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// --- Host playback: 48 kHz (or 96 kHz) stereo -> 16 or 8 kHz mono ---
// Anti-alias FIR at the input rate, evaluated at fractional positions (linear
// interpolation between neighbours), so the ratio can be trimmed in ppm.
// Bead pico-link-f1rf.3: the input rate is a parameter. At 96 kHz the ratios
// are 6 (16 kHz) and 12 (8 kHz), the cutoffs are the same Hz, and the tap
// count is unchanged (so the transition band is twice as wide in Hz -- the
// 96 -> 48 half-band stage of f1rf.5 is what makes 96 kHz voice sound right;
// this only makes the maths rate-correct).
#define PL_VOICE_MAX_TAPS 96u

typedef struct {
    int16_t coef[PL_VOICE_MAX_TAPS]; // Q15, unity DC gain
    int16_t hist[2u * (PL_VOICE_MAX_TAPS + 1u)];
    uint32_t taps, pos;
    uint32_t ratio;    // input samples per output: 3 or 6 at 48 kHz, 6 or 12 at 96 kHz
    uint32_t frac_q32; // position of the next output between two inputs
    uint64_t step_q32; // input samples per output
} pl_voice_down_t;

// 48 kHz input (ratio 3 -> 16 kHz out, 6 -> 8 kHz out).
void pl_voice_down_init(pl_voice_down_t *d, uint32_t ratio);
// Input rate `in_fs_hz`; the output rate is in_fs_hz / ratio (8 kHz selects
// the long, low-cutoff filter, anything above it the short one).
void pl_voice_down_init_fs(pl_voice_down_t *d, uint32_t ratio, uint32_t in_fs_hz);
// Positive ppm consumes input faster.
void pl_voice_down_set_ppm(pl_voice_down_t *d, int32_t ppm);
// Exactly how many input frames the next `n_out` outputs consume.
size_t pl_voice_down_needed(const pl_voice_down_t *d, size_t n_out);
// `stereo` holds pl_voice_down_needed(d, n_out) interleaved frames.
void pl_voice_down_run(pl_voice_down_t *d, const int16_t *stereo, int16_t *out, size_t n_out);

// --- CVSD microphone: 8 kHz -> 16 kHz ---
#define PL_VOICE_UP_TAPS 8u
typedef struct {
    int16_t coef[PL_VOICE_UP_TAPS];
    int16_t hist[PL_VOICE_UP_TAPS];
} pl_voice_up_t;

void pl_voice_up_init(pl_voice_up_t *u);
// Writes 2*n samples to `out`.
void pl_voice_up_run(pl_voice_up_t *u, const int16_t *in, size_t n, int16_t *out);

// --- Microphone boost with a peak limiter (design
// .planning/design/2026-12-08-mic-boost-fx-arch.md sec 3), 16 kHz mono ---
// Per frame, no added latency: the frame peak is known before any sample is
// written, so the gain drops at the frame boundary and releases slowly.
#define PL_VOICE_MIC_FS 16000u
#define PL_VOICE_LIM_CEILING 29205 // -1 dBFS
#define PL_VOICE_LIM_RELEASE_DB_PER_S 30.0f
#define PL_VOICE_LIM_FLAG_SAMPLES PL_VOICE_MIC_FS // 6 dB of reduction held 1 s

typedef struct {
    float gain;          // applied at the end of the last frame
    float release;       // per-frame release factor for `release_n` samples
    size_t release_n;
    uint32_t held;       // consecutive samples at 6 dB or more below target
    bool limiting;       // the UI flag
    bool at_ceiling;     // the last frame could not take the target gain
} pl_voice_limiter_t;

void pl_voice_limiter_init(pl_voice_limiter_t *l);
// `target` is the linear boost, exactly 1.0f for Off. False: Off and settled,
// `out` is untouched and `in` must be used as it is (bit-exact). True: `out`
// holds `n` samples, none above the ceiling (with Off still releasing, none
// above the larger of the ceiling and the input).
bool pl_voice_limiter_run(pl_voice_limiter_t *l, float target, const int16_t *in, size_t n, int16_t *out);

// --- Playback pacing: the host's clock against the SCO clock ---
// The plant is the PCM ring fill, in input frames, sampled before each read.
// The thresholds are durations; the *_TARGET/_TRIM frame counts are their 48 kHz
// values (pl_voice_pace_target_frames()/_trim_frames() give them at the
// pacer's rate).
#define PL_VOICE_FILL_TARGET_MS 30u
#define PL_VOICE_FILL_TRIM_MS 80u // drop the oldest back to target
#define PL_VOICE_FILL_TARGET 1440u // 30 ms at 48 kHz
#define PL_VOICE_FILL_TRIM 3840u   // 80 ms at 48 kHz
#define PL_VOICE_PPM_MAX 1000

typedef enum {
    PL_VOICE_PACE_SILENCE,  // priming, or the host is not sending: not a fault
    PL_VOICE_PACE_UNDERRUN, // ran dry while the host was sending
    PL_VOICE_PACE_PLAY,
    PL_VOICE_PACE_TRIM, // trim the ring to the target, then play
} pl_voice_pace_act_t;

typedef struct {
    bool primed;
    float fill_ema;
    float integral_ppm;
    int32_t ppm;
    uint32_t fs_hz; // input (ring) rate in Hz
} pl_voice_pace_t;

// 48 kHz.
void pl_voice_pace_init(pl_voice_pace_t *p);
void pl_voice_pace_init_fs(pl_voice_pace_t *p, uint32_t fs_hz);
uint32_t pl_voice_pace_target_frames(const pl_voice_pace_t *p);
uint32_t pl_voice_pace_trim_frames(const pl_voice_pace_t *p);
pl_voice_pace_act_t pl_voice_pace_step(pl_voice_pace_t *p, uint32_t fill, uint32_t need, bool host_active);

// --- Volume: canonical 0..127 <-> HFP gain 0..15 ---
uint8_t pl_voice_level_to_gain(uint8_t level);
uint8_t pl_voice_gain_to_level(uint8_t gain);

// --- Pass/fail for one reporting window ---
typedef struct {
    uint32_t window_us;
    uint32_t dn_underruns, dn_overruns, dn_trims, tx_errors;
    uint32_t rx_bytes, rx_nominal_bytes_per_s;
    uint32_t frames, plc_frames;
    uint32_t mic_underruns, mic_trimmed, mic_dropped;
    bool mic_open; // open for the whole window
    uint32_t uart_errors;
    uint32_t cpu_permille;
} pl_voice_window_t;

#define PL_VOICE_FAIL_DN_UNDERRUN (1u << 0)
#define PL_VOICE_FAIL_DN_OVERRUN (1u << 1) // overrun or trim
#define PL_VOICE_FAIL_TX (1u << 2)
#define PL_VOICE_FAIL_RX_STALL (1u << 3) // under 90% of the SCO rate
#define PL_VOICE_FAIL_PLC (1u << 4)      // more than 2% concealed
#define PL_VOICE_FAIL_MIC (1u << 5)
#define PL_VOICE_FAIL_UART (1u << 6)
// Bead pico-link-1q4u.10. The 25% this started at was picked before anything
// was measured, and it fired in 9 of 10 soak cycles on a system that was
// otherwise healthy. Measured on hardware (n=89 one-second windows, custom
// board, mSBC): mean 25.8%, max 29.9%, of which the downlink encode is
// 1.57 ms x 135/s = 21% and the uplink decode 0.69 ms x 135/s = 9%. Core 1 is
// idle in voice mode (A2DP is suspended, so the LDAC encoder is not running),
// so core 0 keeps ~70% of its time. What actually broke the audio was not the
// average but a single 5.6 ms callback on a concealed frame, and that is
// measured separately as rxmax. 40% leaves room for the measured spread and
// still catches a real runaway.
#define PL_VOICE_FAIL_CPU (1u << 7) // over 40% of core 0

uint32_t pl_voice_window_verdict(const pl_voice_window_t *w);

#endif
