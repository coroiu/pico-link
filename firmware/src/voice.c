// See voice.h. Everything except start/stop/status/active runs in BTstack
// run-loop context on core 0, including the SCO rx/tx callbacks, which are the
// SCO clock that paces both directions. Resampling and pacing are in
// voice_dsp.c; the USB mic ring runs its own 15/16/17-sample servo.
#include <stdlib.h>
#include <string.h>

#include "btstack.h"
#include "classic/btstack_cvsd_plc.h"
#include "classic/btstack_sbc_bluedroid.h"
#include "classic/hfp_codec.h"

#include "hardware/sync.h"
#include "hardware/uart.h"
#include "pico/time.h"

#include "a2dp.h"
#include "bt.h"
#include "bt_transport.h"
#include "hfp_audio.h"
#include "hfp_batt.h"
#include "pcm_ring.h"
#include "usb_audio.h"
#include "usb_pump.h" // pl_log
#include "voice.h"
#include "voice_dsp.h"
#include "volume.h"
#ifdef PL_DEBUG_REMOTE
#include "hfp_loopback.h"
#endif

#define TICK_MS 20
#define HOLD_TIMEOUT_US 3000000ull
#define RESUME_TIMEOUT_US 5000000ull
#define START_TIMEOUT_US 4000000ull   // press to ON, A2DP suspend included
#define WARMUP_US 2000000ull          // priming and servo settling: not judged
#define GAIN_IGNORE_US 1000000ull     // a headset replaying its stored gain
#define BUTTON_IGNORE_US 1000000ull   // a headset pausing by itself on the switch
#define HOST_ACTIVE_US 10000ull
#define MSBC_SAMPLES 120u
#define MAX_NEED 400u // input frames for MSBC_SAMPLES outputs at ratio 3, plus slack (48 kHz ring; a 96 kHz ring needs twice this -- f1rf.5 decides how voice gets 96 kHz input)
#define UART_ERR_MASK (UART_UARTRIS_OERIS_BITS | UART_UARTRIS_BERIS_BITS | UART_UARTRIS_PERIS_BITS | UART_UARTRIS_FERIS_BITS)

typedef enum { PH_IDLE, PH_HOLD, PH_OPEN, PH_ON, PH_CLOSING } phase_t;

// Intent, written by any core 0 context.
static volatile bool s_want;
static volatile bool s_want_wideband;
static volatile phase_t s_phase;
static volatile pl_hfp_audio_codec_t s_codec;
static volatile pl_voice_error_t s_error;
static volatile bool s_live; // this session reached ON
static volatile bool s_link_up;
static volatile uint32_t s_ui_peak; // after boost and limiter
static volatile bool s_ui_peak_fresh;
static volatile bool s_ui_limiting;

// Mic boost, linear; aligned 32-bit stores. The forced value (debug remote)
// wins over the UI's while non-zero.
static volatile float s_mic_gain = 1.0f;
static volatile float s_mic_gain_forced;
static pl_voice_limiter_t s_limiter;

static uint64_t s_phase_since_us, s_on_us, s_resume_since_us;
static const pl_hfp_audio_client_t *s_previous_client;
static btstack_timer_source_t s_timer;

static pl_voice_down_t s_down;
static pl_voice_pace_t s_pace;
static pl_voice_up_t s_up;
static btstack_cvsd_plc_state_t s_cvsd_plc;
static const btstack_sbc_decoder_t *s_dec;
static btstack_sbc_decoder_bluedroid_t s_dec_ctx;
static const btstack_sbc_encoder_t *s_enc;
static btstack_sbc_encoder_bluedroid_t s_enc_ctx;
static hfp_codec_t s_hfp_codec;
static uint32_t s_last_packet_count;
static uint64_t s_last_packet_us;

// Cumulative since the link came up.
static struct counters {
    uint32_t dn_underruns, dn_trims, rx_bytes, rx_bad_status, uart_errors;
    uint64_t busy_us;
} s_c;
static uint32_t s_rx_max_us, s_tx_max_us, s_pcm_peak; // per window
static uint32_t s_post_peak, s_limited_frames; // per window

// Values of everything cumulative at the start of the current window.
typedef struct {
    uint64_t us, busy_us;
    uint32_t dn_underruns, dn_trims, dn_overruns, tx_packets, tx_errors, rx_bytes, uart_errors;
    uint32_t frames, plc, host_bytes;
    PlUsbMicStats mic;
} snap_t;
static snap_t s_window, s_base; // s_base: end of warm-up
static bool s_base_valid;
static uint32_t s_windows, s_bad_windows, s_fail_bits;

static void take_snap(snap_t *s) {
    pl_hfp_audio_stats_t st = pl_hfp_audio_stats();
    *s = (snap_t){
        .us = time_us_64(),
        .busy_us = s_c.busy_us,
        .dn_underruns = s_c.dn_underruns,
        .dn_trims = s_c.dn_trims,
        .dn_overruns = pl_pcm_overrun_frames(),
        .tx_packets = st.tx_packets,
        .tx_errors = st.tx_errors,
        .rx_bytes = s_c.rx_bytes,
        .uart_errors = s_c.uart_errors,
        .host_bytes = pl_usb_audio_pcm_bytes_total(),
    };
    if (s_codec == PL_HFP_AUDIO_CODEC_MSBC) {
        s->plc = (uint32_t)(s_dec_ctx.bad_frames_nr + s_dec_ctx.zero_frames_nr);
        s->frames = (uint32_t)s_dec_ctx.good_frames_nr + s->plc;
    } else {
        s->plc = (uint32_t)s_cvsd_plc.bad_frames_nr;
        s->frames = (uint32_t)s_cvsd_plc.frame_count;
    }
    pl_usb_mic_stats(&s->mic);
}

// Parts per million of `got` against `per_s` over `us`.
static long rate_ppm(uint32_t got, uint32_t per_s, uint64_t us) {
    int64_t expected = (int64_t)(per_s * us / 1000000u);
    return expected > 0 ? (long)(((int64_t)got - expected) * 1000000 / expected) : 0;
}

static void report_window(void) {
    snap_t now;
    take_snap(&now);
    const snap_t *w = &s_window;
    uint32_t us = (uint32_t)(now.us - w->us);
    bool msbc = s_codec == PL_HFP_AUDIO_CODEC_MSBC;
    pl_voice_window_t v = {
        .window_us = us,
        .dn_underruns = now.dn_underruns - w->dn_underruns,
        .dn_overruns = now.dn_overruns - w->dn_overruns,
        .dn_trims = now.dn_trims - w->dn_trims,
        .tx_errors = now.tx_errors - w->tx_errors,
        .rx_bytes = now.rx_bytes - w->rx_bytes,
        .rx_nominal_bytes_per_s = msbc ? 8000u : 16000u,
        .frames = now.frames - w->frames,
        .plc_frames = now.plc - w->plc,
        .mic_underruns = now.mic.underruns - w->mic.underruns,
        .mic_trimmed = now.mic.trimmed - w->mic.trimmed,
        .mic_dropped = now.mic.dropped - w->mic.dropped,
        .mic_open = now.mic.open && w->mic.open && now.mic.opens == w->mic.opens,
        .uart_errors = now.uart_errors - w->uart_errors,
        .cpu_permille = us ? (uint32_t)((now.busy_us - w->busy_us) * 1000u / us) : 0,
    };
    bool judged = s_base_valid;
    uint32_t fail = pl_voice_window_verdict(&v);
    if (judged) {
        s_windows++;
        if (fail != 0) s_bad_windows++;
        s_fail_bits |= fail;
    }
    // Rates since the end of warm-up; the window alone is too coarse.
    const snap_t *b = judged ? &s_base : w;
    uint64_t span = now.us - b->us;
    pl_log("voice: 1s %s fail=0x%02lx t=%lus codec=%s\r\n", !judged ? "warmup" : (fail ? "FAIL" : "PASS"),
           (unsigned long)fail, (unsigned long)((now.us - s_on_us) / 1000000u), msbc ? "mSBC" : "CVSD");
    pl_log("voice: dn und=%lu ovr=%lu trim=%lu fill=%lums servo=%ldppm tx=%lu txerr=%lu\r\n",
           (unsigned long)v.dn_underruns, (unsigned long)v.dn_overruns, (unsigned long)v.dn_trims,
           (unsigned long)(pl_pcm_fill_bytes() / pl_pcm_bytes_per_ms()), (long)s_pace.ppm,
           (unsigned long)(now.tx_packets - w->tx_packets), (unsigned long)v.tx_errors);
    pl_log("voice: up frames=%lu plc=%lu rx=%luB badstat=%lu peak=%lu/%lu lim=%lu mic=%d und=%lu trim=%lu drop=%lu\r\n",
           (unsigned long)v.frames, (unsigned long)v.plc_frames, (unsigned long)v.rx_bytes,
           (unsigned long)s_c.rx_bad_status, (unsigned long)s_pcm_peak, (unsigned long)s_post_peak,
           (unsigned long)s_limited_frames, (int)now.mic.open,
           (unsigned long)v.mic_underruns, (unsigned long)v.mic_trimmed, (unsigned long)v.mic_dropped);
    pl_log("voice: sys cpu=%lu.%lu%% rxmax=%luus txmax=%luus uarterr=%lu drift sco=%ldppm host=%ldppm\r\n",
           (unsigned long)(v.cpu_permille / 10u), (unsigned long)(v.cpu_permille % 10u), (unsigned long)s_rx_max_us,
           (unsigned long)s_tx_max_us, (unsigned long)v.uart_errors,
           rate_ppm(now.rx_bytes - b->rx_bytes, v.rx_nominal_bytes_per_s, span),
           rate_ppm(now.host_bytes - b->host_bytes, pl_pcm_bytes_per_ms() * 1000u, span));
    s_rx_max_us = s_tx_max_us = s_pcm_peak = 0;
    s_post_peak = s_limited_frames = 0;
    s_window = now;
    if (!s_base_valid && now.us - s_on_us >= WARMUP_US) {
        s_base = now;
        s_base_valid = true;
    }
}

static void report_result(void) {
    if (!s_base_valid) {
        pl_log("voice: RESULT TOO-SHORT\r\n");
        return;
    }
    snap_t now;
    take_snap(&now);
    const char *verdict = s_windows < 5u ? "TOO-SHORT" : (s_bad_windows ? "FAIL" : "PASS");
    pl_log("voice: RESULT %s windows=%lu bad=%lu fail=0x%02lx secs=%lu\r\n", verdict, (unsigned long)s_windows,
           (unsigned long)s_bad_windows, (unsigned long)s_fail_bits, (unsigned long)((now.us - s_on_us) / 1000000u));
    pl_log("voice: RESULT totals dn_und=%lu dn_ovr=%lu dn_trim=%lu txerr=%lu plc=%lu/%lu mic_und=%lu mic_trim=%lu "
           "mic_drop=%lu uarterr=%lu\r\n",
           (unsigned long)(now.dn_underruns - s_base.dn_underruns), (unsigned long)(now.dn_overruns - s_base.dn_overruns),
           (unsigned long)(now.dn_trims - s_base.dn_trims), (unsigned long)(now.tx_errors - s_base.tx_errors),
           (unsigned long)(now.plc - s_base.plc), (unsigned long)(now.frames - s_base.frames),
           (unsigned long)(now.mic.underruns - s_base.mic.underruns),
           (unsigned long)(now.mic.trimmed - s_base.mic.trimmed), (unsigned long)(now.mic.dropped - s_base.mic.dropped),
           (unsigned long)(now.uart_errors - s_base.uart_errors));
}

// --- uplink: headset mic -> USB mic ---

static uint32_t peak_of(const int16_t *pcm, size_t n) {
    uint32_t peak = 0;
    for (size_t i = 0; i < n; i++) {
        uint32_t mag = (uint32_t)abs(pcm[i]);
        if (mag > peak) peak = mag;
    }
    return peak;
}

#define MIC_BLOCK MSBC_SAMPLES // one mSBC frame, or one upsampled CVSD frame

static void mic_out(const int16_t *pcm, size_t n) {
    float forced = s_mic_gain_forced;
    float gain = forced > 0.0f ? forced : s_mic_gain;
    while (n > 0) {
        size_t m = n < MIC_BLOCK ? n : MIC_BLOCK;
        int16_t boosted[MIC_BLOCK];
        const int16_t *out = pcm; // Off: untouched, bit-exact
        if (pl_voice_limiter_run(&s_limiter, gain, pcm, m, boosted)) out = boosted;
        uint32_t pre = peak_of(pcm, m);
        uint32_t post = out == pcm ? pre : peak_of(out, m);
        if (pre > s_pcm_peak) s_pcm_peak = pre;
        if (post > s_post_peak) s_post_peak = post;
        if (post > s_ui_peak) s_ui_peak = post;
        if (s_limiter.at_ceiling) s_limited_frames++;
        s_ui_limiting = s_limiter.limiting;
        s_ui_peak_fresh = true;
        (void)pl_usb_mic_write(out, m); // 0 when no app is recording
        pcm += m;
        n -= m;
    }
}

static void on_msbc_pcm(int16_t *data, int num_samples, int num_channels, int sample_rate, void *context) {
    (void)sample_rate;
    (void)context;
    mic_out(data, (size_t)(num_samples * num_channels));
}

static void cvsd_in(const uint8_t *payload, uint16_t len, bool bad) {
    size_t left = len / 2u;
    while (left > 0) {
        size_t n = left < CVSD_FS ? left : CVSD_FS;
        int16_t in[CVSD_FS], clean[CVSD_FS], wide[2 * CVSD_FS];
        memcpy(in, payload, n * 2u);
        btstack_cvsd_plc_process_data(&s_cvsd_plc, bad, in, (uint16_t)n, clean);
        pl_voice_up_run(&s_up, clean, n, wide);
        mic_out(wide, 2u * n);
        payload += n * 2u;
        left -= n;
    }
}

static void on_rx(const uint8_t *payload, uint16_t len, uint8_t status) {
    uint64_t t0 = time_us_64();
    s_c.rx_bytes += len;
    if (status != 0) s_c.rx_bad_status++;
    if (s_codec == PL_HFP_AUDIO_CODEC_MSBC) {
        s_dec->decode_signed_16(&s_dec_ctx, status, payload, len); // PLC inside
    } else {
        cvsd_in(payload, len, status != 0);
    }
    uint32_t took = (uint32_t)(time_us_64() - t0);
    s_c.busy_us += took;
    if (took > s_rx_max_us) s_rx_max_us = took;
}

// --- downlink: host playback -> headset ---

// `n` <= MSBC_SAMPLES samples at the SCO rate; zeros when there is nothing.
static void render(int16_t *out, size_t n) {
    static int16_t stereo[2u * MAX_NEED];
    // The headset may restart A2DP under us; its encoder then owns the ring.
    if (pl_a2dp_media_streaming()) {
        (void)pl_a2dp_voice_hold(true);
        memset(out, 0, n * sizeof(out[0]));
        return;
    }
    uint64_t now = time_us_64();
    uint32_t packets = pl_usb_audio_packet_count();
    if (packets != s_last_packet_count) {
        s_last_packet_count = packets;
        s_last_packet_us = now;
    }
    bool host_active = pl_usb_audio_streaming() && now - s_last_packet_us < HOST_ACTIVE_US;

    pl_voice_down_set_ppm(&s_down, s_pace.ppm);
    size_t need = pl_voice_down_needed(&s_down, n);
    pl_voice_pace_act_t act =
        pl_voice_pace_step(&s_pace, pl_pcm_fill_bytes() / PL_PCM_FRAME_BYTES, (uint32_t)need, host_active);
    if (act == PL_VOICE_PACE_UNDERRUN) s_c.dn_underruns++;
    if (act == PL_VOICE_PACE_SILENCE || act == PL_VOICE_PACE_UNDERRUN || need > MAX_NEED) {
        memset(out, 0, n * sizeof(out[0]));
        return;
    }
    if (act == PL_VOICE_PACE_TRIM) {
        s_c.dn_trims++;
        (void)pl_pcm_trim_to(pl_voice_pace_target_frames(&s_pace) * PL_PCM_FRAME_BYTES);
    }
    uint32_t got = pl_pcm_read((uint8_t *)stereo, (uint32_t)need * PL_PCM_FRAME_BYTES);
    memset((uint8_t *)stereo + got, 0, need * PL_PCM_FRAME_BYTES - got);
    pl_voice_down_run(&s_down, stereo, out, n);
}

static void on_tx(uint8_t *payload, uint16_t len) {
    uint64_t t0 = time_us_64();
    int16_t pcm[MSBC_SAMPLES];
    if (s_codec == PL_HFP_AUDIO_CODEC_MSBC) {
        while (hfp_codec_num_bytes_available(&s_hfp_codec) < len && hfp_codec_can_encode_audio_frame_now(&s_hfp_codec)) {
            render(pcm, MSBC_SAMPLES);
            hfp_codec_encode_audio_frame(&s_hfp_codec, pcm);
        }
        if (hfp_codec_num_bytes_available(&s_hfp_codec) >= len) {
            hfp_codec_read_from_stream(&s_hfp_codec, payload, len);
        } else {
            memset(payload, 0, len);
        }
    } else {
        for (uint16_t done = 0; done + 1u < len;) {
            size_t n = (size_t)(len - done) / 2u;
            if (n > MSBC_SAMPLES) n = MSBC_SAMPLES;
            render(pcm, n);
            memcpy(payload + done, pcm, n * 2u);
            done = (uint16_t)(done + n * 2u);
        }
    }
    uint32_t took = (uint32_t)(time_us_64() - t0);
    s_c.busy_us += took;
    if (took > s_tx_max_us) s_tx_max_us = took;
}

// --- mode control ---

static void set_phase(phase_t phase) {
    s_phase = phase;
    s_phase_since_us = time_us_64();
}

static void audio_start(pl_hfp_audio_codec_t codec) {
    s_codec = codec;
    if (codec == PL_HFP_AUDIO_CODEC_MSBC) {
        s_dec = btstack_sbc_decoder_bluedroid_init_instance(&s_dec_ctx);
        s_dec->configure(&s_dec_ctx, SBC_MODE_mSBC, &on_msbc_pcm, NULL);
        s_enc = btstack_sbc_encoder_bluedroid_init_instance(&s_enc_ctx);
        hfp_codec_init_msbc_with_codec(&s_hfp_codec, s_enc, &s_enc_ctx);
        pl_voice_down_init_fs(&s_down, pl_pcm_rate_hz() / 16000u, pl_pcm_rate_hz());
    } else {
        btstack_cvsd_plc_init(&s_cvsd_plc);
        pl_voice_up_init(&s_up);
        pl_voice_down_init_fs(&s_down, pl_pcm_rate_hz() / 8000u, pl_pcm_rate_hz());
    }
    pl_voice_pace_init_fs(&s_pace, pl_pcm_rate_hz());
    (void)pl_pcm_reset();
    memset(&s_c, 0, sizeof(s_c));
    s_rx_max_us = s_tx_max_us = s_pcm_peak = 0;
    s_post_peak = s_limited_frames = 0;
    s_windows = s_bad_windows = s_fail_bits = 0;
    s_base_valid = false;
    uart_get_hw(uart1)->icr = UART_ERR_MASK;
    take_snap(&s_window);
    s_on_us = s_window.us;
    s_live = true;
    s_ui_peak = 0;
    s_ui_peak_fresh = false;
    s_ui_limiting = false;
    pl_voice_limiter_init(&s_limiter);
}

static void set_hfp_gain(void) {
    uint8_t level = pl_volume_level();
    hci_con_handle_t handle = pl_hfp_batt_slc_handle();
    // 0 usually means "nobody has set a volume yet"; leave the headset's own.
    if (level == 0 || handle == HCI_CON_HANDLE_INVALID) return;
    (void)hfp_ag_set_speaker_gain(handle, pl_voice_level_to_gain(level));
}

static void finish(pl_voice_error_t error) {
    if (s_phase == PH_IDLE) return;
    if (error != PL_VOICE_ERR_NONE) {
        s_want = false;
        s_error = error;
    }
    set_phase(PH_IDLE);
    s_on_us = 0;
    s_codec = PL_HFP_AUDIO_CODEC_NONE;
    pl_hfp_audio_set_client(s_previous_client);
    (void)pl_a2dp_voice_hold(false);
    pl_volume_resend_avrcp(); // changes made during voice reach A2DP volume
    s_resume_since_us = time_us_64();
    pl_log("voice: off error=%d, resuming A2DP\r\n", (int)error);
}

static void on_state(pl_hfp_audio_state_t state, pl_hfp_audio_codec_t codec, pl_hfp_audio_reason_t reason) {
    if (state == PL_HFP_AUDIO_ON && s_phase == PH_OPEN) {
        audio_start(codec);
        set_phase(PH_ON);
        set_hfp_gain();
        pl_log("voice: ON codec=%s after %lums\r\n", codec == PL_HFP_AUDIO_CODEC_MSBC ? "mSBC" : "CVSD",
               (unsigned long)((s_on_us - s_resume_since_us) / 1000u));
    } else if (state == PL_HFP_AUDIO_OFF) {
        pl_voice_error_t error = PL_VOICE_ERR_NONE;
        if (!s_want) {
            // We are stopping: however the link went, it is not a fault.
        } else if (reason == PL_HFP_AUDIO_REASON_FAILED || reason == PL_HFP_AUDIO_REASON_TIMEOUT) {
            error = PL_VOICE_ERR_AUDIO_LINK;
        } else if (reason == PL_HFP_AUDIO_REASON_REMOTE) {
            error = PL_VOICE_ERR_REMOTE;
        } else if (reason == PL_HFP_AUDIO_REASON_LINK_LOST) {
            error = PL_VOICE_ERR_LINK_LOST;
        }
        if (s_phase == PH_ON) report_result();
        finish(error);
    }
}

static const pl_hfp_audio_client_t s_client = {.state = on_state, .rx = on_rx, .tx = on_tx};

static void begin(void) {
    pl_voice_error_t error = PL_VOICE_ERR_NONE;
    s_live = false;
    if (!s_link_up || !pl_hfp_audio_available()) error = PL_VOICE_ERR_NO_HEADSET;
    if (pl_hfp_audio_state() != PL_HFP_AUDIO_OFF) error = PL_VOICE_ERR_BUSY;
    if (pl_bt_inquiry_active()) error = PL_VOICE_ERR_BUSY;
#ifdef PL_DEBUG_REMOTE
    if (pl_hfp_loopback_active()) error = PL_VOICE_ERR_BUSY;
#endif
    if (error != PL_VOICE_ERR_NONE) {
        s_want = false;
        s_error = error;
        pl_log("voice: cannot start, error=%d\r\n", (int)error);
        return;
    }
    s_previous_client = pl_hfp_audio_set_client(&s_client);
    s_resume_since_us = time_us_64(); // reused to time the switch to ON
    set_phase(PH_HOLD);
    pl_log("voice: starting, suspending A2DP\r\n");
}

static void stop_now(void) {
    if (s_phase == PH_HOLD) {
        finish(PL_VOICE_ERR_NONE);
        return;
    }
    if (s_phase == PH_ON) report_result();
    set_phase(PH_CLOSING);
    pl_hfp_audio_close();
    // Aborting before the link was up may report nothing further.
    if (pl_hfp_audio_state() == PL_HFP_AUDIO_OFF) finish(PL_VOICE_ERR_NONE);
}

static void watch_resume(uint64_t now) {
    if (s_resume_since_us == 0) return;
    unsigned long ms = (unsigned long)((now - s_resume_since_us) / 1000u);
    if (pl_a2dp_media_streaming()) {
        pl_log("voice: A2DP resumed after %lums %s\r\n", ms, ms < 3000u ? "PASS" : "SLOW");
        pl_volume_resend_avrcp();
        s_resume_since_us = 0;
    } else if (now - s_resume_since_us > RESUME_TIMEOUT_US) {
        pl_log("voice: A2DP not streaming after %lums (host playing=%d)\r\n", ms, (int)pl_usb_audio_streaming());
        s_resume_since_us = 0;
    }
}

static void tick(btstack_timer_source_t *ts) {
    btstack_run_loop_set_timer(ts, TICK_MS);
    btstack_run_loop_add_timer(ts);
    uint64_t now = time_us_64();
#ifdef PL_DEBUG_REMOTE
    {   // 1 Hz state line: one-off logs are lost in the console flood (log_drops).
        static uint64_t last_us;
        if (now - last_us >= 1000000u) {
            last_us = now;
            pl_log("voice: st want=%d phase=%d link=%d err=%d avail=%d hfp=%d\r\n", (int)s_want, (int)s_phase,
                   (int)s_link_up, (int)s_error, (int)pl_hfp_audio_available(), (int)pl_hfp_audio_state());
            pl_hfp_batt_debug_line();
        }
    }
#endif

    // Polled idle too (self-limited to ~1 Hz): a reset is caught while idle.
    if (pl_bt_transport_voice_poll() && pl_hfp_audio_state() == PL_HFP_AUDIO_ON) {
        // Controller reset: the SCO link died with it; the patch is re-applied.
        pl_log("voice: controller reset during SCO, dropping the voice link\r\n");
        pl_hfp_audio_close();
    }

    if (s_phase == PH_IDLE) {
        if (s_want) {
            begin();
        } else {
            watch_resume(now);
        }
        return;
    }
    // Repeated every tick: a STREAM_STARTED already in flight is paused too.
    bool quiet = pl_a2dp_voice_hold(true);
    if (!s_want && s_phase != PH_CLOSING) {
        stop_now();
        return;
    }
    if ((s_phase == PH_HOLD || s_phase == PH_OPEN) && now - s_resume_since_us > START_TIMEOUT_US) {
        pl_log("voice: start timed out\r\n");
        s_error = PL_VOICE_ERR_AUDIO_LINK;
        s_want = false;
        stop_now();
        return;
    }
    if (s_phase == PH_HOLD) {
        if (quiet) {
            set_phase(PH_OPEN);
            if (!pl_hfp_audio_open(s_want_wideband)) finish(PL_VOICE_ERR_NO_HEADSET);
        } else if (now - s_phase_since_us > HOLD_TIMEOUT_US) {
            finish(PL_VOICE_ERR_A2DP);
        }
    } else if (s_phase == PH_OPEN) {
        if (quiet) (void)pl_pcm_reset(); // nothing stale, and no overrun count
    } else if (s_phase == PH_ON) {
        uint32_t err = uart_get_hw(uart1)->ris & UART_ERR_MASK;
        if (err != 0) {
            uart_get_hw(uart1)->icr = err;
            s_c.uart_errors++;
        }
        if (now - s_window.us >= 1000000u) report_window();
    }
}

void pl_voice_start(bool allow_wideband) {
    s_want_wideband = allow_wideband;
    s_error = PL_VOICE_ERR_NONE;
    s_want = true;
}

void pl_voice_stop(void) {
    s_want = false;
}

pl_voice_status_t pl_voice_status(void) {
    phase_t phase = s_phase;
    bool want = s_want;
    pl_voice_status_t st = {
        .state = PL_VOICE_OFF,
        .codec = PL_HFP_AUDIO_CODEC_NONE,
        .error = s_error,
        .available = pl_hfp_audio_available(),
        .live = s_live,
    };
    if (phase == PH_CLOSING || (!want && phase != PH_IDLE)) {
        // A start being abandoned never had a live mic to stop.
        st.state = st.live ? PL_VOICE_STOPPING : PL_VOICE_STARTING;
    } else if (phase == PH_ON) {
        st.state = PL_VOICE_ON;
        st.codec = s_codec;
    } else if (want) {
        st.state = PL_VOICE_STARTING;
    }
    return st;
}

bool pl_voice_active(void) {
    return s_phase != PH_IDLE;
}

bool pl_voice_volume_service(void) {
    if (s_phase == PH_IDLE) return false;
    // Before ON the latch is left alone: set_hfp_gain() reads the level then.
    uint8_t level;
    if (s_phase == PH_ON && pl_volume_take_avrcp_desired(&level)) {
        hci_con_handle_t handle = pl_hfp_batt_slc_handle();
        if (handle != HCI_CON_HANDLE_INVALID) {
            (void)hfp_ag_set_speaker_gain(handle, pl_voice_level_to_gain(level));
        }
    }
    return true;
}

void pl_voice_hfp_speaker_gain(uint8_t gain) {
    if (s_phase != PH_ON || time_us_64() - s_on_us < GAIN_IGNORE_US) return;
    // Only a real change: the coarse echo of our own level must not move it.
    if (gain == pl_voice_level_to_gain(pl_volume_level())) return;
    pl_volume_notify_sink(pl_voice_gain_to_level(gain));
}

void pl_voice_set_link(bool connected) {
    if (!connected) {
        s_want = false;
    } else if (!s_link_up) {
        s_error = PL_VOICE_ERR_NONE; // a new link starts clean
    }
    s_link_up = connected;
}

bool pl_voice_call_button(void) {
    if (s_phase != PH_ON || !s_want || time_us_64() - s_on_us < BUTTON_IGNORE_US) return false;
    pl_log("voice: headset button, leaving voice mode\r\n");
    pl_voice_stop();
    return true;
}

void pl_voice_hfp_at_line(const char *line) {
    if (strstr(line, "AT+CHUP") != NULL || strstr(line, "AT+CKPD=") != NULL) {
        (void)pl_voice_call_button();
    }
}

void pl_voice_set_mic_gain(float gain) {
    s_mic_gain = gain;
    pl_log("voice: mic gain %lu/1000%s\r\n", (unsigned long)(gain * 1000.0f + 0.5f),
           s_mic_gain_forced > 0.0f ? " (overridden by MIC BOOST)" : "");
}

void pl_voice_debug_force_mic_gain(float gain) {
    s_mic_gain_forced = gain;
}

bool pl_voice_take_mic_peak(uint8_t *peak, bool *limiting) {
    uint32_t irq = save_and_disable_interrupts();
    bool fresh = s_ui_peak_fresh;
    uint32_t mag = s_ui_peak;
    s_ui_peak = 0;
    s_ui_peak_fresh = false;
    *limiting = s_ui_limiting;
    restore_interrupts(irq);
    mag >>= 7; // 0..32768 -> 0..256
    *peak = (uint8_t)(mag > 255u ? 255u : mag);
    return fresh;
}

void pl_voice_init(void) {
    btstack_run_loop_set_timer_handler(&s_timer, tick);
    btstack_run_loop_set_timer(&s_timer, TICK_MS);
    btstack_run_loop_add_timer(&s_timer);
}
