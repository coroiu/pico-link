// See hfp_audio.h. Decisions live in hfp_audio_logic.h; this file is the
// BTstack side. SCO TX/RX shape proven by the S1 spike (pico-link-1q4u.4).
#include <string.h>

#include "btstack.h"
#include "classic/hfp.h"

#include "board.h"
#include "hfp_audio.h"
#include "hfp_audio_logic.h"
#include "hfp_batt.h"
#include "hfp_batt_decode.h"
#include "usb_pump.h" // pl_log

#define OPEN_TIMEOUT_MS 10000
#define CLOSE_TIMEOUT_MS 5000

static pl_hfp_audio_machine_t s_m;
static const pl_hfp_audio_client_t *s_client;
static pl_hfp_audio_stats_t s_stats;
static hci_con_handle_t s_acl = HCI_CON_HANDLE_INVALID;
static hci_con_handle_t s_sco = HCI_CON_HANDLE_INVALID;
static hci_con_handle_t s_dropped = HCI_CON_HANDLE_INVALID;
static pl_hfp_audio_codec_t s_codec;
static bool s_allow_wideband = true;
static btstack_timer_source_t s_timer;
static btstack_packet_callback_registration_t s_hci_cb;

static void dispatch(pl_hfp_audio_ev_t ev);

static hfp_connection_t *ag_context(void) {
    if (s_acl == HCI_CON_HANDLE_INVALID) return NULL;
    return get_hfp_connection_context_for_acl_handle(s_acl, HFP_ROLE_AG);
}

static void timeout_handler(btstack_timer_source_t *ts) {
    (void)ts;
    pl_log("hfp_audio: timeout in state %d\r\n", (int)s_m.state);
    dispatch(PL_HFP_AUDIO_EV_TIMEOUT);
}

static void arm_timeout(void) {
    btstack_run_loop_remove_timer(&s_timer);
    if (s_m.state != PL_HFP_AUDIO_OPENING && s_m.state != PL_HFP_AUDIO_CLOSING) return;
    btstack_run_loop_set_timer_handler(&s_timer, timeout_handler);
    btstack_run_loop_set_timer(&s_timer, s_m.state == PL_HFP_AUDIO_OPENING ? OPEN_TIMEOUT_MS : CLOSE_TIMEOUT_MS);
    btstack_run_loop_add_timer(&s_timer);
}

// Once per link: a second gap_disconnect would resend the HCI command.
static void drop_sco(void) {
    if (s_sco == HCI_CON_HANDLE_INVALID || s_sco == s_dropped) return;
    s_dropped = s_sco;
    gap_disconnect(s_sco);
}

static void establish(void) {
    static const uint8_t wide[] = {HFP_CODEC_CVSD, HFP_CODEC_MSBC};
    static const uint8_t narrow[] = {HFP_CODEC_CVSD};
    s_acl = pl_hfp_batt_slc_handle();
    hfp_connection_t *c = ag_context();
    if (c == NULL) {
        dispatch(PL_HFP_AUDIO_EV_FAILED);
        return;
    }
    hfp_ag_init_codecs(s_allow_wideband ? 2 : 1, s_allow_wideband ? wide : narrow);
    // BTstack keeps the first negotiated codec for the life of the SLC (and a
    // refused negotiation half done); ask again every time.
    if (c->codecs_state != HFP_CODECS_IDLE && c->remote_codecs_nr > 0) {
        c->codecs_state = HFP_CODECS_RECEIVED_LIST;
    }
    uint8_t st = hfp_ag_establish_audio_connection(s_acl);
    pl_log("hfp_audio: establish (%s) status=0x%02x\r\n", s_allow_wideband ? "mSBC preferred" : "CVSD only", st);
    if (st != ERROR_CODE_SUCCESS) dispatch(PL_HFP_AUDIO_EV_FAILED);
}

static void dispatch(pl_hfp_audio_ev_t ev) {
    hfp_connection_t *c = ag_context();
    pl_hfp_audio_state_t before = s_m.state;
    pl_hfp_audio_act_t act = pl_hfp_audio_step(&s_m, ev, c != NULL && c->state == HFP_W4_SCO_CONNECTED);
    pl_hfp_audio_state_t after = s_m.state;
    bool reopen = before == PL_HFP_AUDIO_CLOSING && after == PL_HFP_AUDIO_OFF && s_m.want;

    if (act == PL_HFP_AUDIO_ACT_ABORT && c != NULL) {
        c->establish_audio_connection = 0;
    } else if (act == PL_HFP_AUDIO_ACT_RELEASE) {
        uint8_t st = hfp_ag_release_audio_connection(s_acl);
        pl_log("hfp_audio: release%s status=0x%02x\r\n", s_m.quiet ? " (unwanted audio)" : "", st);
    } else if (act == PL_HFP_AUDIO_ACT_DROP_SCO) {
        drop_sco();
    }

    if (before != after) {
        arm_timeout();
        pl_log("hfp_audio: state %d -> %d reason=%d\r\n", (int)before, (int)after, (int)s_m.reason);
        // A reopen is one continuous OPENING to the client.
        if (!s_m.quiet && !reopen && s_client != NULL && s_client->state != NULL) {
            s_client->state(after, after == PL_HFP_AUDIO_ON ? s_codec : PL_HFP_AUDIO_CODEC_NONE, s_m.reason);
        }
    }

    if (reopen && s_m.state == PL_HFP_AUDIO_OFF) {
        dispatch(PL_HFP_AUDIO_EV_OPEN);
        return;
    }
    // Re-checked: the state callback may have called close().
    if (act == PL_HFP_AUDIO_ACT_ESTABLISH && s_m.state == PL_HFP_AUDIO_OPENING) establish();
}

static void sco_gone(void) {
    if (s_sco == HCI_CON_HANDLE_INVALID) return; // already reported
    s_sco = HCI_CON_HANDLE_INVALID;
    dispatch(PL_HFP_AUDIO_EV_RELEASED);
}

void pl_hfp_audio_hfp_event(const uint8_t *packet, uint16_t size) {
    (void)size;
    switch (hci_event_hfp_meta_get_subevent_code(packet)) {
        case HFP_SUBEVENT_AUDIO_CONNECTION_ESTABLISHED: {
            uint8_t status = hfp_subevent_audio_connection_established_get_status(packet);
            if (status != ERROR_CODE_SUCCESS) {
                pl_log("hfp_audio: connection failed status=0x%02x\r\n", status);
                dispatch(PL_HFP_AUDIO_EV_FAILED);
                break;
            }
            s_acl = hfp_subevent_audio_connection_established_get_acl_handle(packet);
            s_sco = hfp_subevent_audio_connection_established_get_sco_handle(packet);
            s_codec = (pl_hfp_audio_codec_t)hfp_subevent_audio_connection_established_get_negotiated_codec(packet);
            s_dropped = HCI_CON_HANDLE_INVALID;
            memset(&s_stats, 0, sizeof(s_stats));
            pl_log("hfp_audio: link up codec=%d handle=0x%04x\r\n", (int)s_codec, s_sco);
            dispatch(PL_HFP_AUDIO_EV_UP);
            if (s_m.state == PL_HFP_AUDIO_ON) hci_request_sco_can_send_now_event();
            break;
        }
        case HFP_SUBEVENT_AUDIO_CONNECTION_RELEASED:
            sco_gone();
            break;
        case HFP_SUBEVENT_AT_MESSAGE_RECEIVED: {
            // Refuses AT+BCC. This runs before BTstack parses the line, and
            // AT+BCS is the last step before it opens SCO on the headset's
            // behalf, so clearing the flag here stops it.
            const char *line = hfp_subevent_at_message_received_get_command(packet);
            if (s_m.state == PL_HFP_AUDIO_OPENING || strstr(line, "AT+BCS=") == NULL) break;
            hfp_connection_t *c = get_hfp_connection_context_for_acl_handle(
                hfp_subevent_at_message_received_get_acl_handle(packet), HFP_ROLE_AG);
            if (c != NULL && c->establish_audio_connection) {
                c->establish_audio_connection = 0;
                pl_log("hfp_audio: refused headset-initiated audio\r\n");
            }
            break;
        }
        default:
            break;
    }
}

void pl_hfp_audio_on_slc_down(void) {
    dispatch(PL_HFP_AUDIO_EV_SLC_DOWN);
    // BTstack can leave the link up when the SLC is torn down under it, and
    // it holds one of the two HCI connection slots.
    drop_sco();
    s_acl = HCI_CON_HANDLE_INVALID;
}

static void on_rx(const uint8_t *packet, uint16_t size) {
    if (s_m.state != PL_HFP_AUDIO_ON || size < 3) return;
    if ((little_endian_read_16(packet, 0) & 0x0fffu) != s_sco) {
        s_stats.rx_wrong_handle++;
        return;
    }
    s_stats.rx_packets++;
    if (s_client != NULL && s_client->rx != NULL) {
        s_client->rx(packet + 3, (uint16_t)(size - 3u), (packet[1] >> 4) & 3u);
    }
}

static void on_can_send(void) {
    if (s_m.state != PL_HFP_AUDIO_ON || s_sco == HCI_CON_HANDLE_INVALID) return;
    int packet_len = hci_get_sco_packet_length_for_connection(s_sco);
    if (packet_len <= 3 || packet_len > 3 + 255) {
        s_stats.tx_errors++;
        return;
    }
    uint16_t len = (uint16_t)(packet_len - 3);
    hci_reserve_packet_buffer();
    uint8_t *packet = hci_get_outgoing_packet_buffer();
    if (s_client != NULL && s_client->tx != NULL) {
        s_client->tx(packet + 3, len);
    } else {
        memset(packet + 3, 0, len);
    }
    little_endian_store_16(packet, 0, s_sco);
    packet[2] = (uint8_t)len;
    if (hci_send_sco_packet_buffer(packet_len) == ERROR_CODE_SUCCESS) {
        s_stats.tx_packets++;
    } else {
        s_stats.tx_errors++;
    }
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
    (void)size;
    // Backstop for a link HFP no longer reports (its context already gone).
    if (packet_type == HCI_EVENT_PACKET && hci_event_packet_get_type(packet) == HCI_EVENT_DISCONNECTION_COMPLETE &&
        hci_event_disconnection_complete_get_connection_handle(packet) == s_sco) {
        sco_gone();
    }
#if PL_BOARD_HAS_CYW43
    // p0vt: some headsets (WH-1000XM4, CVSD) refuse every CVSD eSCO setting
    // and only accept legacy SCO (HV3, 30 B packets, link_type 0). The
    // cyw43439-btpatch SCO-over-HCI hooks only carry eSCO 60 B links: a legacy
    // link comes up but moves no data (tx=0 rx=0, tx_under climbing). Drop it
    // at once so the voice session fails fast instead of spiralling.
    if (packet_type == HCI_EVENT_PACKET && hci_event_packet_get_type(packet) == HCI_EVENT_SYNCHRONOUS_CONNECTION_COMPLETE &&
        hci_event_synchronous_connection_complete_get_status(packet) == ERROR_CODE_SUCCESS &&
        pl_hfp_sco_link_is_legacy(hci_event_synchronous_connection_complete_get_link_type(packet))) {
        hci_con_handle_t h = hci_event_synchronous_connection_complete_get_handle(packet);
        pl_log("hfp_audio: legacy SCO link handle=0x%04x unsupported by the controller patch, dropping\r\n", h);
        gap_disconnect(h);
    }
#endif
}

void pl_hfp_audio_init(void) {
    hci_set_sco_voice_setting(0x0060); // CVSD: 16-bit linear; mSBC overrides to transparent
    s_hci_cb.callback = &hci_handler;
    hci_add_event_handler(&s_hci_cb);
    hci_register_sco_packet_handler(&sco_packet_handler);
}

const pl_hfp_audio_client_t *pl_hfp_audio_set_client(const pl_hfp_audio_client_t *client) {
    const pl_hfp_audio_client_t *previous = s_client;
    s_client = client;
    return previous;
}

bool pl_hfp_audio_available(void) {
    return pl_hfp_batt_slc_handle() != HCI_CON_HANDLE_INVALID;
}

bool pl_hfp_audio_open(bool allow_wideband) {
    if (!pl_hfp_audio_available()) return false;
    s_allow_wideband = allow_wideband;
    dispatch(PL_HFP_AUDIO_EV_OPEN);
    return true;
}

void pl_hfp_audio_close(void) {
    dispatch(PL_HFP_AUDIO_EV_CLOSE);
}

pl_hfp_audio_state_t pl_hfp_audio_state(void) {
    return s_m.state;
}

pl_hfp_audio_stats_t pl_hfp_audio_stats(void) {
    return s_stats;
}

bool pl_hfp_audio_has_hfp_link(uint8_t *addr) {
    return get_hfp_connection_context_for_bd_addr(addr, HFP_ROLE_AG) != NULL;
}
