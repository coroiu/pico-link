// See hfp_loopback.h. A client of hfp_audio.h; the counters are the ones the
// S1 spike's pass thresholds use (bead pico-link-1q4u.4). Everything except
// pl_hfp_loopback_command() runs in BTstack run-loop context.
#include <stdlib.h>
#include <string.h>

#include "btstack.h"
#include "classic/btstack_sbc_bluedroid.h"
#include "classic/hfp_codec.h"

#include "hardware/uart.h"
#include "pico/time.h"

#include "a2dp.h"
#include "hfp_audio.h"
#include "hfp_loopback.h"
#include "usb_pump.h" // pl_log
#include "voice.h"

#define TICK_MS 100
#define HOLD_TIMEOUT_US (3 * 1000000ull)
#define RING_BYTES 4096u // 128 ms at 16 kHz mono
#define PREBUFFER_MS 30u
#define MSBC_SAMPLES 120u
#define UART_ERR_MASK (UART_UARTRIS_OERIS_BITS | UART_UARTRIS_BERIS_BITS | UART_UARTRIS_PERIS_BITS | UART_UARTRIS_FERIS_BITS)

typedef enum { LB_IDLE, LB_HOLD, LB_RUNNING } lb_state_t;
typedef enum { REQ_NONE, REQ_START, REQ_START_CVSD, REQ_STOP } req_t;

static volatile req_t s_req;
static lb_state_t s_state;
static bool s_wideband;
static uint64_t s_since_us, s_on_us, s_last_report_us, s_last_rx_us;
static pl_hfp_audio_codec_t s_codec;
static const pl_hfp_audio_client_t *s_previous_client;
static btstack_timer_source_t s_timer;

static btstack_ring_buffer_t s_ring;
static uint8_t s_ring_storage[RING_BYTES];
static uint32_t s_prebuffer_bytes;
static bool s_primed;

static const btstack_sbc_decoder_t *s_dec;
static btstack_sbc_decoder_bluedroid_t s_dec_ctx;
static const btstack_sbc_encoder_t *s_enc;
static btstack_sbc_encoder_bluedroid_t s_enc_ctx;
static hfp_codec_t s_hfp_codec;

static struct {
    uint32_t rx_bytes, tx_bytes, rx_flag[4], underrun, ovf_bytes, uart_err;
    uint32_t rx_gap_max_us, proc_max_us, pcm_peak;
} s_c;

static void pcm_write(const uint8_t *data, uint32_t len) {
    for (uint32_t i = 0; i + 1u < len; i += 2u) {
        uint32_t mag = (uint32_t)abs((int16_t)little_endian_read_16(data, (int)i));
        if (mag > s_c.pcm_peak) s_c.pcm_peak = mag;
    }
    if (btstack_ring_buffer_bytes_free(&s_ring) < len) {
        s_c.ovf_bytes += len;
        return;
    }
    btstack_ring_buffer_write(&s_ring, (uint8_t *)(uintptr_t)data, len);
}

static void on_pcm(int16_t *data, int num_samples, int num_channels, int sample_rate, void *context) {
    (void)sample_rate;
    (void)context;
    pcm_write((const uint8_t *)data, (uint32_t)(num_samples * num_channels) * 2u);
}

static void audio_start(pl_hfp_audio_codec_t codec) {
    btstack_ring_buffer_init(&s_ring, s_ring_storage, sizeof(s_ring_storage));
    s_primed = false;
    if (codec == PL_HFP_AUDIO_CODEC_MSBC) {
        s_dec = btstack_sbc_decoder_bluedroid_init_instance(&s_dec_ctx);
        s_dec->configure(&s_dec_ctx, SBC_MODE_mSBC, &on_pcm, NULL);
        s_enc = btstack_sbc_encoder_bluedroid_init_instance(&s_enc_ctx);
        hfp_codec_init_msbc_with_codec(&s_hfp_codec, s_enc, &s_enc_ctx);
        s_prebuffer_bytes = PREBUFFER_MS * 16u * 2u;
    } else {
        s_prebuffer_bytes = PREBUFFER_MS * 8u * 2u;
    }
}

static void on_rx(const uint8_t *payload, uint16_t len, uint8_t status) {
    uint64_t t0 = time_us_64();
    if (s_last_rx_us != 0 && (uint32_t)(t0 - s_last_rx_us) > s_c.rx_gap_max_us) {
        s_c.rx_gap_max_us = (uint32_t)(t0 - s_last_rx_us);
    }
    s_last_rx_us = t0;
    s_c.rx_bytes += len;
    s_c.rx_flag[status & 3u]++;
    if (s_codec == PL_HFP_AUDIO_CODEC_MSBC) {
        s_dec->decode_signed_16(&s_dec_ctx, status, payload, len);
    } else if (status == 0) {
        pcm_write(payload, len);
    } else {
        static const uint8_t zeros[64];
        for (uint16_t left = len; left > 0;) {
            uint16_t n = left < sizeof(zeros) ? left : (uint16_t)sizeof(zeros);
            pcm_write(zeros, n);
            left = (uint16_t)(left - n);
        }
    }
    uint32_t took = (uint32_t)(time_us_64() - t0);
    if (took > s_c.proc_max_us) s_c.proc_max_us = took;
}

static void on_tx(uint8_t *payload, uint16_t len) {
    s_c.tx_bytes += len;
    if (!s_primed && btstack_ring_buffer_bytes_available(&s_ring) >= s_prebuffer_bytes) s_primed = true;
    bool have = false;
    uint32_t got = 0;
    if (s_primed && s_codec == PL_HFP_AUDIO_CODEC_MSBC) {
        while (hfp_codec_num_bytes_available(&s_hfp_codec) < len && hfp_codec_can_encode_audio_frame_now(&s_hfp_codec)
               && btstack_ring_buffer_bytes_available(&s_ring) >= MSBC_SAMPLES * 2u) {
            int16_t pcm[MSBC_SAMPLES];
            btstack_ring_buffer_read(&s_ring, (uint8_t *)pcm, sizeof(pcm), &got);
            hfp_codec_encode_audio_frame(&s_hfp_codec, pcm);
        }
        if (hfp_codec_num_bytes_available(&s_hfp_codec) >= len) {
            hfp_codec_read_from_stream(&s_hfp_codec, payload, len);
            have = true;
        }
    } else if (s_primed && btstack_ring_buffer_bytes_available(&s_ring) >= len) {
        btstack_ring_buffer_read(&s_ring, payload, len, &got);
        have = true;
    }
    if (!have) {
        memset(payload, 0, len);
        if (s_primed) {
            s_c.underrun++;
            s_primed = false;
        }
    }
}

// Cumulative since the link came up; one line a second.
static void report(const char *tag) {
    pl_hfp_audio_stats_t st = pl_hfp_audio_stats();
    pl_log("sco: %s t=%lums codec=%d rx=%lu/%luB ok=%lu bad=%lu none=%lu part=%lu tx=%lu/%luB\r\n", tag,
           (unsigned long)((time_us_64() - s_on_us) / 1000u), (int)s_codec, (unsigned long)st.rx_packets,
           (unsigned long)s_c.rx_bytes, (unsigned long)s_c.rx_flag[0], (unsigned long)s_c.rx_flag[1],
           (unsigned long)s_c.rx_flag[2], (unsigned long)s_c.rx_flag[3], (unsigned long)st.tx_packets,
           (unsigned long)s_c.tx_bytes);
    pl_log("sco: %s und=%lu ovfB=%lu txerr=%lu uarterr=%lu badh=%lu gapmax=%luus procmax=%luus peak=%lu msbc=%d/%d/%d\r\n",
           tag, (unsigned long)s_c.underrun, (unsigned long)s_c.ovf_bytes, (unsigned long)st.tx_errors,
           (unsigned long)s_c.uart_err, (unsigned long)st.rx_wrong_handle, (unsigned long)s_c.rx_gap_max_us,
           (unsigned long)s_c.proc_max_us, (unsigned long)s_c.pcm_peak,
           s_codec == PL_HFP_AUDIO_CODEC_MSBC ? s_dec_ctx.good_frames_nr : 0,
           s_codec == PL_HFP_AUDIO_CODEC_MSBC ? s_dec_ctx.bad_frames_nr : 0,
           s_codec == PL_HFP_AUDIO_CODEC_MSBC ? s_dec_ctx.zero_frames_nr : 0);
}

static void finish(void) {
    if (s_state == LB_IDLE) return;
    s_state = LB_IDLE;
    s_on_us = 0;
    pl_hfp_audio_set_client(s_previous_client);
    pl_a2dp_voice_hold(false);
    pl_log("sco: stopped, resuming A2DP\r\n");
}

static void on_state(pl_hfp_audio_state_t state, pl_hfp_audio_codec_t codec, pl_hfp_audio_reason_t reason) {
    if (state == PL_HFP_AUDIO_ON) {
        s_codec = codec;
        audio_start(codec);
        memset(&s_c, 0, sizeof(s_c));
        s_on_us = s_last_report_us = time_us_64();
        s_last_rx_us = 0;
        uart_get_hw(uart1)->icr = UART_ERR_MASK;
        pl_log("sco: UP codec=%s\r\n", codec == PL_HFP_AUDIO_CODEC_MSBC ? "mSBC" : "CVSD");
    } else if (state == PL_HFP_AUDIO_OFF) {
        if (s_on_us != 0) report("total");
        pl_log("sco: audio off reason=%d\r\n", (int)reason);
        finish();
    }
}

static const pl_hfp_audio_client_t s_client = {.state = on_state, .rx = on_rx, .tx = on_tx};

static void start(bool wideband) {
    if (s_state != LB_IDLE || pl_hfp_audio_state() != PL_HFP_AUDIO_OFF || pl_voice_active()) {
        pl_log("sco: start ignored, audio busy\r\n");
        return;
    }
    if (!pl_hfp_audio_available()) {
        pl_log("sco: no HFP service level connection -- connect the headset first\r\n");
        return;
    }
    s_wideband = wideband;
    s_previous_client = pl_hfp_audio_set_client(&s_client);
    s_state = LB_HOLD;
    s_since_us = time_us_64();
    pl_log("sco: suspending A2DP\r\n");
}

static void tick(btstack_timer_source_t *ts) {
    btstack_run_loop_set_timer(ts, TICK_MS);
    btstack_run_loop_add_timer(ts);

    req_t req = s_req;
    s_req = REQ_NONE;
    if (req == REQ_START || req == REQ_START_CVSD) start(req == REQ_START);
    if (req == REQ_STOP && s_state != LB_IDLE) {
        pl_hfp_audio_close();
        if (pl_hfp_audio_state() == PL_HFP_AUDIO_OFF) finish();
    }
    if (s_state == LB_IDLE) return;

    // Repeated every tick: a STREAM_STARTED already in flight must be paused too.
    bool quiet = pl_a2dp_voice_hold(true);
    uint64_t now = time_us_64();
    if (s_state == LB_HOLD) {
        if (quiet) {
            s_state = LB_RUNNING;
            if (!pl_hfp_audio_open(s_wideband)) finish();
        } else if (now - s_since_us > HOLD_TIMEOUT_US) {
            pl_log("sco: A2DP did not suspend\r\n");
            finish();
        }
        return;
    }
    if (pl_hfp_audio_state() == PL_HFP_AUDIO_ON) {
        uint32_t err = uart_get_hw(uart1)->ris & UART_ERR_MASK;
        if (err != 0) {
            uart_get_hw(uart1)->icr = err;
            s_c.uart_err++;
        }
        if (now - s_last_report_us >= 1000000u) {
            report("1s");
            s_last_report_us = now;
        }
    }
}

bool pl_hfp_loopback_active(void) {
    return s_state != LB_IDLE;
}

bool pl_hfp_loopback_command(const char *arg) {
    if (strcmp(arg, "START") == 0) {
        s_req = REQ_START;
    } else if (strcmp(arg, "START CVSD") == 0) {
        s_req = REQ_START_CVSD;
    } else if (strcmp(arg, "STOP") == 0) {
        s_req = REQ_STOP;
    } else {
        return false;
    }
    return true;
}

void pl_hfp_loopback_init(void) {
    btstack_run_loop_set_timer_handler(&s_timer, tick);
    btstack_run_loop_set_timer(&s_timer, TICK_MS);
    btstack_run_loop_add_timer(&s_timer);
}
