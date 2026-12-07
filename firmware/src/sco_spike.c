// SCO-over-HCI loopback spike -- see sco_spike.h. Suspends A2DP, opens (e)SCO
// to the headset (mSBC, CVSD fallback), plays the headset's own mic back to it
// and logs once a second what a go/no-go needs. Shaped after BTstack's
// example/sco_demo_util.c (read, not copied).
//
// Everything except pl_sco_spike_command() runs in BTstack run-loop context.
#include <stdlib.h>
#include <string.h>

#include "btstack.h"
#include "classic/btstack_sbc_bluedroid.h"
#include "classic/hfp.h"
#include "classic/hfp_codec.h"

#include "hardware/uart.h"
#include "pico/time.h"

#include "a2dp.h"
#include "hfp_batt.h"
#include "sco_spike.h"
#include "usb_pump.h" // pl_log

#define TICK_MS 100
#define HOLD_TIMEOUT_US (3 * 1000000ull)
#define OPEN_TIMEOUT_US (10 * 1000000ull)
#define CLOSE_TIMEOUT_US (5 * 1000000ull)
#define RING_BYTES 4096u    // 128 ms at 16 kHz mono
#define PREBUFFER_MS 30u
#define MSBC_SAMPLES 120u
#define UART_ERR_MASK (UART_UARTRIS_OERIS_BITS | UART_UARTRIS_BERIS_BITS | UART_UARTRIS_PERIS_BITS | UART_UARTRIS_FERIS_BITS)

typedef enum { ST_IDLE, ST_HOLD, ST_OPENING, ST_ON, ST_CLOSING } state_t;
typedef enum { REQ_NONE, REQ_START, REQ_START_CVSD, REQ_STOP } req_t;

static volatile req_t s_req;
static state_t s_state;
static uint64_t s_state_since_us;
static bool s_force_cvsd;
static hci_con_handle_t s_acl = HCI_CON_HANDLE_INVALID;
static hci_con_handle_t s_sco = HCI_CON_HANDLE_INVALID;
// Not cleared on release: hfp_ag sees the disconnect before our handler does.
static hci_con_handle_t s_last_sco = HCI_CON_HANDLE_INVALID;
static uint8_t s_codec;
static btstack_timer_source_t s_timer;
static btstack_packet_callback_registration_t s_hci_cb;

// Controller facts captured during HCI init (-1 = command never completed).
static int s_sync_fc_status = -1;
static int s_err_report_status = -1;
static unsigned s_sco_buf_len, s_sco_buf_num;

static btstack_ring_buffer_t s_ring;
static uint8_t s_ring_storage[RING_BYTES];
static uint32_t s_prebuffer_bytes;
static bool s_primed;

static const btstack_sbc_decoder_t *s_dec;
static btstack_sbc_decoder_bluedroid_t s_dec_ctx;
static const btstack_sbc_encoder_t *s_enc;
static btstack_sbc_encoder_bluedroid_t s_enc_ctx;
static hfp_codec_t s_hfp_codec;

typedef struct {
    uint32_t rx_pkts, rx_bytes, rx_flag[4];
    uint32_t tx_pkts, tx_bytes, tx_completed;
    uint32_t tx_err, underrun, ovf_bytes, uart_err, hw_err, wrong_handle;
    uint32_t rx_gap_max_us, proc_max_us, pcm_peak;
} counters_t;

static counters_t s_win;   // since the last report line
static counters_t s_total; // since SCO came up
static uint64_t s_on_us, s_last_report_us, s_last_rx_us;
static unsigned s_rx_len, s_tx_len; // last HCI payload sizes seen

#define COUNT(field, n) do { s_win.field += (n); s_total.field += (n); } while (0)
#define HIGH(field, v) do { \
    if ((v) > s_win.field) s_win.field = (v); \
    if ((v) > s_total.field) s_total.field = (v); \
} while (0)

static const char *codec_name(uint8_t codec) {
    return codec == HFP_CODEC_MSBC ? "mSBC" : codec == HFP_CODEC_CVSD ? "CVSD" : "?";
}

static void set_state(state_t st) {
    s_state = st;
    s_state_since_us = time_us_64();
}

static void pcm_write(const uint8_t *data, uint32_t len) {
    for (uint32_t i = 0; i + 1u < len; i += 2u) {
        uint32_t mag = (uint32_t)abs((int16_t)little_endian_read_16(data, (int)i));
        HIGH(pcm_peak, mag);
    }
    if (btstack_ring_buffer_bytes_free(&s_ring) < len) {
        COUNT(ovf_bytes, len);
        return;
    }
    btstack_ring_buffer_write(&s_ring, (uint8_t *)(uintptr_t)data, len);
}

static void on_pcm(int16_t *data, int num_samples, int num_channels, int sample_rate, void *context) {
    (void)sample_rate;
    (void)context;
    pcm_write((const uint8_t *)data, (uint32_t)(num_samples * num_channels) * 2u);
}

static void audio_start(uint8_t codec) {
    btstack_ring_buffer_init(&s_ring, s_ring_storage, sizeof(s_ring_storage));
    s_primed = false;
    if (codec == HFP_CODEC_MSBC) {
        s_dec = btstack_sbc_decoder_bluedroid_init_instance(&s_dec_ctx);
        s_dec->configure(&s_dec_ctx, SBC_MODE_mSBC, &on_pcm, NULL);
        s_enc = btstack_sbc_encoder_bluedroid_init_instance(&s_enc_ctx);
        hfp_codec_init_msbc_with_codec(&s_hfp_codec, s_enc, &s_enc_ctx);
        s_prebuffer_bytes = PREBUFFER_MS * 16u * 2u;
    } else {
        s_prebuffer_bytes = PREBUFFER_MS * 8u * 2u;
    }
}

static void on_rx(const uint8_t *packet, uint16_t size) {
    if (s_state != ST_ON || size < 3) return;
    if ((little_endian_read_16(packet, 0) & 0x0fffu) != s_sco) {
        COUNT(wrong_handle, 1);
        return;
    }
    uint64_t t0 = time_us_64();
    if (s_last_rx_us != 0) HIGH(rx_gap_max_us, (uint32_t)(t0 - s_last_rx_us));
    s_last_rx_us = t0;

    uint8_t status = (packet[1] >> 4) & 3u;
    uint16_t len = (uint16_t)(size - 3u);
    s_rx_len = len;
    COUNT(rx_pkts, 1);
    COUNT(rx_bytes, len);
    COUNT(rx_flag[status], 1);

    if (s_codec == HFP_CODEC_MSBC) {
        s_dec->decode_signed_16(&s_dec_ctx, status, packet + 3, len);
    } else if (status == 0) {
        pcm_write(packet + 3, len); // 16-bit LE linear
    } else {
        static const uint8_t zeros[64];
        for (uint16_t left = len; left > 0;) {
            uint16_t n = left < sizeof(zeros) ? left : (uint16_t)sizeof(zeros);
            pcm_write(zeros, n);
            left = (uint16_t)(left - n);
        }
    }
    HIGH(proc_max_us, (uint32_t)(time_us_64() - t0));
}

static void fill_payload(uint8_t *payload, uint16_t len) {
    if (!s_primed && btstack_ring_buffer_bytes_available(&s_ring) >= s_prebuffer_bytes) s_primed = true;
    bool have = false;
    if (s_primed && s_codec == HFP_CODEC_MSBC) {
        while (hfp_codec_num_bytes_available(&s_hfp_codec) < len && hfp_codec_can_encode_audio_frame_now(&s_hfp_codec)
               && btstack_ring_buffer_bytes_available(&s_ring) >= MSBC_SAMPLES * 2u) {
            int16_t pcm[MSBC_SAMPLES];
            uint32_t got = 0;
            btstack_ring_buffer_read(&s_ring, (uint8_t *)pcm, sizeof(pcm), &got);
            hfp_codec_encode_audio_frame(&s_hfp_codec, pcm);
        }
        if (hfp_codec_num_bytes_available(&s_hfp_codec) >= len) {
            hfp_codec_read_from_stream(&s_hfp_codec, payload, len);
            have = true;
        }
    } else if (s_primed && btstack_ring_buffer_bytes_available(&s_ring) >= len) {
        uint32_t got = 0;
        btstack_ring_buffer_read(&s_ring, payload, len, &got);
        have = true;
    }
    if (!have) {
        memset(payload, 0, len);
        if (s_primed) {
            COUNT(underrun, 1);
            s_primed = false;
        }
    }
}

static void on_can_send(void) {
    if (s_state != ST_ON || s_sco == HCI_CON_HANDLE_INVALID) return;
    int packet_len = hci_get_sco_packet_length_for_connection(s_sco);
    if (packet_len <= 3 || packet_len > 3 + 255) {
        COUNT(tx_err, 1);
        return;
    }
    uint64_t t0 = time_us_64();
    uint16_t len = (uint16_t)(packet_len - 3);
    s_tx_len = len;
    hci_reserve_packet_buffer();
    uint8_t *packet = hci_get_outgoing_packet_buffer();
    fill_payload(packet + 3, len);
    little_endian_store_16(packet, 0, s_sco);
    packet[2] = (uint8_t)len;
    if (hci_send_sco_packet_buffer(packet_len) == ERROR_CODE_SUCCESS) {
        COUNT(tx_pkts, 1);
        COUNT(tx_bytes, len);
    } else {
        COUNT(tx_err, 1);
    }
    HIGH(proc_max_us, (uint32_t)(time_us_64() - t0));
    hci_request_sco_can_send_now_event();
}

static void sco_packet_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    if (packet_type == HCI_SCO_DATA_PACKET) {
        on_rx(packet, size);
    } else if (packet_type == HCI_EVENT_PACKET && hci_event_packet_get_type(packet) == HCI_EVENT_SCO_CAN_SEND_NOW) {
        on_can_send();
    }
}

static void hci_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    if (packet_type != HCI_EVENT_PACKET) return;
    switch (hci_event_packet_get_type(packet)) {
        case HCI_EVENT_COMMAND_COMPLETE: {
            uint16_t opcode = hci_event_command_complete_get_command_opcode(packet);
            if (size < 6) break;
            if (opcode == hci_write_synchronous_flow_control_enable.opcode) {
                s_sync_fc_status = packet[5];
            } else if (opcode == hci_write_default_erroneous_data_reporting.opcode) {
                s_err_report_status = packet[5];
            } else if (opcode == hci_read_buffer_size.opcode && size >= 13) {
                s_sco_buf_len = packet[8];
                s_sco_buf_num = little_endian_read_16(packet, 11);
            }
            break;
        }
        case HCI_EVENT_NUMBER_OF_COMPLETED_PACKETS: {
            if (s_sco == HCI_CON_HANDLE_INVALID) break;
            for (unsigned i = 0, off = 3; i < packet[2] && off + 4u <= size; i++, off += 4) {
                if (little_endian_read_16(packet, (int)off) == s_sco) {
                    COUNT(tx_completed, little_endian_read_16(packet, (int)off + 2));
                }
            }
            break;
        }
        case HCI_EVENT_SYNCHRONOUS_CONNECTION_COMPLETE:
            pl_log("sco: sync complete status=0x%02x handle=0x%04x link=%u interval=%u retx=%u rxlen=%u txlen=%u air=0x%02x\r\n",
                   hci_event_synchronous_connection_complete_get_status(packet),
                   hci_event_synchronous_connection_complete_get_handle(packet),
                   hci_event_synchronous_connection_complete_get_link_type(packet),
                   hci_event_synchronous_connection_complete_get_transmission_interval(packet),
                   hci_event_synchronous_connection_complete_get_retransmission_interval(packet),
                   hci_event_synchronous_connection_complete_get_rx_packet_length(packet),
                   hci_event_synchronous_connection_complete_get_tx_packet_length(packet),
                   hci_event_synchronous_connection_complete_get_air_mode(packet));
            break;
        case HCI_EVENT_DISCONNECTION_COMPLETE:
            if (s_last_sco != HCI_CON_HANDLE_INVALID && hci_event_disconnection_complete_get_connection_handle(packet) == s_last_sco) {
                s_last_sco = HCI_CON_HANDLE_INVALID;
                pl_log("sco: link disconnected reason=0x%02x\r\n", hci_event_disconnection_complete_get_reason(packet));
            }
            break;
        case HCI_EVENT_HARDWARE_ERROR:
            COUNT(hw_err, 1);
            pl_log("sco: HCI hardware error 0x%02x\r\n", packet[2]);
            break;
        default:
            break;
    }
}

static void poll_uart_errors(void) {
    uint32_t err = uart_get_hw(uart1)->ris & UART_ERR_MASK;
    if (err != 0) {
        uart_get_hw(uart1)->icr = err;
        COUNT(uart_err, 1);
    }
}

static void log_counters(const char *tag, const counters_t *c, uint32_t ms) {
    pl_log("sco: %s t=%lus %s ms=%lu rx=%lu/%luB ok=%lu bad=%lu none=%lu part=%lu tx=%lu/%luB done=%lu\r\n", tag,
           (unsigned long)((time_us_64() - s_on_us) / 1000000u), codec_name(s_codec), (unsigned long)ms,
           (unsigned long)c->rx_pkts, (unsigned long)c->rx_bytes, (unsigned long)c->rx_flag[0],
           (unsigned long)c->rx_flag[1], (unsigned long)c->rx_flag[2], (unsigned long)c->rx_flag[3],
           (unsigned long)c->tx_pkts, (unsigned long)c->tx_bytes, (unsigned long)c->tx_completed);
    pl_log("sco: %s und=%lu ovfB=%lu txerr=%lu uarterr=%lu hwerr=%lu badh=%lu gapmax=%luus procmax=%luus peak=%lu plen=%u/%u\r\n",
           tag, (unsigned long)c->underrun, (unsigned long)c->ovf_bytes, (unsigned long)c->tx_err,
           (unsigned long)c->uart_err, (unsigned long)c->hw_err, (unsigned long)c->wrong_handle,
           (unsigned long)c->rx_gap_max_us, (unsigned long)c->proc_max_us, (unsigned long)c->pcm_peak, s_rx_len,
           s_tx_len);
    if (s_codec == HFP_CODEC_MSBC) {
        pl_log("sco: %s msbc frames good=%d bad=%d zero=%d (since open)\r\n", tag, s_dec_ctx.good_frames_nr,
               s_dec_ctx.bad_frames_nr, s_dec_ctx.zero_frames_nr);
    }
}

static void finish(const char *why) {
    if (s_state == ST_IDLE) return;
    if (s_on_us != 0) log_counters("total", &s_total, (uint32_t)((time_us_64() - s_on_us) / 1000u));
    pl_log("sco: stopped (%s), resuming A2DP\r\n", why);
    s_sco = HCI_CON_HANDLE_INVALID;
    s_on_us = 0;
    set_state(ST_IDLE);
    pl_a2dp_sco_hold(false);
}

static void stop(const char *why) {
    switch (s_state) {
        case ST_HOLD:
            finish(why);
            break;
        case ST_OPENING:
        case ST_ON: {
            uint8_t st = hfp_ag_release_audio_connection(s_acl);
            pl_log("sco: release (%s) status=0x%02x\r\n", why, st);
            set_state(ST_CLOSING);
            break;
        }
        default:
            break;
    }
}

static void start(bool force_cvsd) {
    if (s_state != ST_IDLE) {
        pl_log("sco: start ignored, state=%d\r\n", (int)s_state);
        return;
    }
    s_acl = pl_hfp_batt_slc_handle();
    pl_log("sco: ctrl scobuf=%ux%u syncfc=%d errreport=%d (0=ok, -1=never sent)\r\n", s_sco_buf_len, s_sco_buf_num,
           s_sync_fc_status, s_err_report_status);
    if (s_acl == HCI_CON_HANDLE_INVALID) {
        pl_log("sco: no HFP service level connection -- connect the headset first\r\n");
        return;
    }
    s_force_cvsd = force_cvsd;
    memset(&s_win, 0, sizeof(s_win));
    memset(&s_total, 0, sizeof(s_total));
    s_on_us = 0;
    s_codec = 0;
    pl_log("sco: suspending A2DP\r\n");
    set_state(ST_HOLD);
}

static void open_audio(void) {
    static const uint8_t wide[] = {HFP_CODEC_CVSD, HFP_CODEC_MSBC};
    static const uint8_t narrow[] = {HFP_CODEC_CVSD};
    hfp_ag_init_codecs(s_force_cvsd ? 1 : 2, s_force_cvsd ? narrow : wide);
    hfp_connection_t *c = get_hfp_connection_context_for_acl_handle(s_acl, HFP_ROLE_AG);
    if (c == NULL) {
        finish("HFP connection gone");
        return;
    }
    pl_log("sco: HF features=0x%04lx codecs=%u:%u,%u\r\n", (unsigned long)c->remote_supported_features,
           (unsigned)c->remote_codecs_nr, (unsigned)c->remote_codecs[0],
           c->remote_codecs_nr > 1 ? (unsigned)c->remote_codecs[1] : 0u);
    // BTstack keeps the first negotiated codec for the life of the SLC; ask
    // again so "START" and "START CVSD" can be tried on one connection.
    if (c->codecs_state == HFP_CODECS_EXCHANGED && c->remote_codecs_nr > 0) {
        c->codecs_state = HFP_CODECS_RECEIVED_LIST;
    }
    hci_set_sco_voice_setting(0x0060); // CVSD: 16-bit linear; mSBC overrides to transparent
    set_state(ST_OPENING);
    uint8_t st = hfp_ag_establish_audio_connection(s_acl);
    pl_log("sco: establish audio (%s) status=0x%02x\r\n", s_force_cvsd ? "CVSD only" : "mSBC preferred", st);
    if (st != ERROR_CODE_SUCCESS) finish("establish refused");
}

void pl_sco_spike_hfp_event(const uint8_t *packet, uint16_t size) {
    (void)size;
    switch (hci_event_hfp_meta_get_subevent_code(packet)) {
        case HFP_SUBEVENT_AUDIO_CONNECTION_ESTABLISHED: {
            uint8_t status = hfp_subevent_audio_connection_established_get_status(packet);
            if (status != ERROR_CODE_SUCCESS) {
                pl_log("sco: audio connection FAILED status=0x%02x\r\n", status);
                if (s_state != ST_IDLE) finish("open failed");
                break;
            }
            hci_con_handle_t sco = hfp_subevent_audio_connection_established_get_sco_handle(packet);
            uint8_t codec = hfp_subevent_audio_connection_established_get_negotiated_codec(packet);
            if (s_state != ST_OPENING) {
                // Headset-initiated, or it completed after a STOP.
                pl_log("sco: unwanted audio connection, releasing\r\n");
                hfp_ag_release_audio_connection(hfp_subevent_audio_connection_established_get_acl_handle(packet));
                break;
            }
            s_sco = s_last_sco = sco;
            s_codec = codec;
            audio_start(codec);
            s_on_us = s_last_report_us = time_us_64();
            s_last_rx_us = 0;
            s_rx_len = s_tx_len = 0;
            poll_uart_errors();
            memset(&s_win, 0, sizeof(s_win));
            memset(&s_total, 0, sizeof(s_total));
            set_state(ST_ON);
            pl_log("sco: UP codec=%s handle=0x%04x sco_packet=%d\r\n", codec_name(codec), sco,
                   (int)hci_get_sco_packet_length_for_connection(sco));
            hci_request_sco_can_send_now_event();
            break;
        }
        case HFP_SUBEVENT_AUDIO_CONNECTION_RELEASED:
            if (s_state == ST_ON || s_state == ST_CLOSING) finish("audio released");
            break;
        default:
            break;
    }
}

static void tick(btstack_timer_source_t *ts) {
    btstack_run_loop_set_timer(ts, TICK_MS);
    btstack_run_loop_add_timer(ts);

    req_t req = s_req;
    s_req = REQ_NONE;
    if (req == REQ_START || req == REQ_START_CVSD) start(req == REQ_START_CVSD);
    if (req == REQ_STOP) stop("console");

    if (s_state == ST_IDLE) return;
    if (pl_hfp_batt_slc_handle() != s_acl) {
        finish("HFP link gone");
        return;
    }
    uint64_t now = time_us_64();
    // Repeated every tick: a STREAM_STARTED already in flight must be paused too.
    bool quiet = pl_a2dp_sco_hold(true);
    switch (s_state) {
        case ST_HOLD:
            if (quiet) {
                open_audio();
            } else if (now - s_state_since_us > HOLD_TIMEOUT_US) {
                finish("A2DP did not suspend");
            }
            break;
        case ST_OPENING:
            if (now - s_state_since_us > OPEN_TIMEOUT_US) stop("open timeout");
            break;
        case ST_ON:
            poll_uart_errors();
            if (now - s_last_report_us >= 1000000u) {
                log_counters("1s", &s_win, (uint32_t)((now - s_last_report_us) / 1000u));
                memset(&s_win, 0, sizeof(s_win));
                s_last_report_us = now;
            }
            break;
        case ST_CLOSING:
            if (now - s_state_since_us > CLOSE_TIMEOUT_US) finish("close timeout");
            break;
        default:
            break;
    }
}

bool pl_sco_spike_command(const char *arg) {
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

void pl_sco_spike_init(void) {
    s_hci_cb.callback = &hci_handler;
    hci_add_event_handler(&s_hci_cb);
    hci_register_sco_packet_handler(&sco_packet_handler);
    btstack_run_loop_set_timer_handler(&s_timer, tick);
    btstack_run_loop_set_timer(&s_timer, TICK_MS);
    btstack_run_loop_add_timer(&s_timer);
}
