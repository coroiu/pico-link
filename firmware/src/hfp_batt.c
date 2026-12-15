// HFP AG service-level connection for headphone battery (bead pico-link-6cd0.7).
// Design: .planning/design/2026-12-07-headphone-battery.md.
//
// This file owns the SLC; the audio link on top of it is hfp_audio.c. We
// advertise HF indicators, codec negotiation and eSCO S4 (AG features are
// exchanged once per SLC, so audio features must be there from the start), no
// voice recognition, in-band ring or 3-way, and never drive the GSM model.
#include <stdio.h>
#include <string.h>

#include "btstack.h"
#include "pico/time.h"
#include "bt.h"
#include "hfp_audio.h"
#include "hfp_batt.h"
#ifdef PL_HFP_LOOPBACK
#include "hfp_loopback.h"
#endif
#include "hfp_batt_decode.h"
#include "sdp_register.h"
#include "usb_pump.h" // pl_log
#include "voice.h"

#define PL_HFP_RFCOMM_CHANNEL 1
#define PL_HFP_AG_FEATURES \
    ((1u << HFP_AGSF_HF_INDICATORS) | (1u << HFP_AGSF_CODEC_NEGOTIATION) | (1u << HFP_AGSF_ESCO_S4))
static const uint8_t s_codecs[] = {HFP_CODEC_CVSD, HFP_CODEC_MSBC};

static uint8_t s_sdp_buf[200];
static hci_con_handle_t s_slc_handle = HCI_CON_HANDLE_INVALID;
static bd_addr_t s_addr;
static bool s_have_addr;
static bool s_connecting;
static bool s_no_hfp;
static uint8_t s_percent = PL_BATT_UNKNOWN;
static btstack_packet_callback_registration_t s_hci_cb;
static bool s_a2dp_up;           // A2DP signaling currently up to s_addr
static bool s_line_has_battery;  // current AT line carried the Apple battery key
static unsigned s_open_tries;
static unsigned s_n_slc_ok, s_n_slc_fail, s_n_released;
static uint8_t s_last_slc_fail;
static btstack_timer_source_t s_retry_timer;
static bool s_retry_armed;

// Pending teardown of an unwanted AG context (MAX_NR_HFP_CONNECTIONS 1, so one
// slot is enough).
static bd_addr_t s_reap_addr;
static bool s_reap_pending;
static bool s_reap_issued;
static uint16_t s_reap_cid;
static btstack_timer_source_t s_reap_timer;
static bool s_reap_timer_armed;

static void try_open(void);
static void reap_step(void);

static void reap_timer_handler(btstack_timer_source_t *ts) {
    (void)ts;
    s_reap_timer_armed = false;
    reap_step();
}

static void reap_arm(void) {
    if (s_reap_timer_armed) return;
    s_reap_timer_armed = true;
    btstack_run_loop_set_timer_handler(&s_reap_timer, reap_timer_handler);
    btstack_run_loop_set_timer(&s_reap_timer, 500);
    btstack_run_loop_add_timer(&s_reap_timer);
}

static void reap_clear(void) {
    s_reap_pending = false;
    if (s_reap_timer_armed) {
        btstack_run_loop_remove_timer(&s_reap_timer);
        s_reap_timer_armed = false;
    }
}

static void reap_request(const uint8_t *addr) {
    // Never overwrite a teardown whose context still exists (one slot, one
    // context: the new address cannot have one then).
    if (s_reap_pending && get_hfp_connection_context_for_bd_addr(s_reap_addr, HFP_ROLE_AG) != NULL) return;
    memcpy(s_reap_addr, addr, 6);
    s_reap_pending = true;
    s_reap_issued = false;
}

// hfp_ag_release_service_level_connection() alone is not enough before the SLC
// is up: it needs the ACL handle, strands a context still in SDP/RFCOMM open,
// and only sends the disconnect once RFCOMM has credits (a stalled headset
// gives none, so it spins forever). rfcomm_disconnect() needs no credits.
static void reap_step(void) {
    if (!s_reap_pending) return;
    hfp_connection_t *c = get_hfp_connection_context_for_bd_addr(s_reap_addr, HFP_ROLE_AG);
    pl_hfp_phase_t phase = c == NULL                          ? PL_HFP_PHASE_GONE
                           : c->state < HFP_W4_RFCOMM_CONNECTED  ? PL_HFP_PHASE_SDP
                           : c->state == HFP_W4_RFCOMM_CONNECTED ? PL_HFP_PHASE_OPENING
                                                                 : PL_HFP_PHASE_OPEN;
    uint16_t cid = c != NULL ? c->rfcomm_cid : 0;
    switch (pl_hfp_batt_reap_action(phase, s_reap_issued, s_reap_cid, cid)) {
        case PL_HFP_REAP_DONE:
            break;
        case PL_HFP_REAP_DROP:
            pl_log("hfp_batt: dropping AG connection before RFCOMM\r\n");
            hfp_finalize_connection_context(c);
            break;
        case PL_HFP_REAP_WAIT:
            reap_arm();
            return;
        case PL_HFP_REAP_CLOSE: {
            if (!s_reap_issued) {
                pl_log("hfp_batt: closing AG connection cid=0x%02x state=%u\r\n", cid, (unsigned)c->state);
                s_reap_issued = true;
                s_reap_cid = cid;
                // Moves the state past SLC so BTstack will not reuse it.
                hfp_ag_release_service_level_connection(c->acl_handle);
            }
            if (rfcomm_disconnect(cid) != ERROR_CODE_UNKNOWN_CONNECTION_IDENTIFIER) {
                reap_arm();
                return;
            }
            // RFCOMM channel already gone but HFP kept the context. Re-look it
            // up: the release call above may have freed it.
            c = get_hfp_connection_context_for_bd_addr(s_reap_addr, HFP_ROLE_AG);
            if (c != NULL && c->rfcomm_cid == cid) hfp_finalize_connection_context(c);
            break;
        }
    }
    reap_clear();
    // The context slot is free again; a new device may have been waiting.
    s_open_tries = 0;
    try_open();
}

static void retry_timer_handler(btstack_timer_source_t *ts) {
    (void)ts;
    s_retry_armed = false;
    try_open();
}

static void arm_retry(void) {
    if (s_retry_armed) return;
    s_retry_armed = true;
    btstack_run_loop_set_timer_handler(&s_retry_timer, retry_timer_handler);
    btstack_run_loop_set_timer(&s_retry_timer, 1000);
    btstack_run_loop_add_timer(&s_retry_timer);
}

// Open the SLC to s_addr if A2DP is up and nothing is open. Bounded retries
// (previous device's HFP may still be tearing down: 1 HFP connection max).
static void try_open(void) {
    // While a teardown is pending, reap_step() calls back here when it is done.
    if (!s_a2dp_up || s_reap_pending || s_slc_handle != HCI_CON_HANDLE_INVALID || s_connecting) return;
    uint8_t st = hfp_ag_establish_service_level_connection(s_addr);
    pl_log("hfp_batt: opening SLC status=0x%02x try=%u\r\n", st, s_open_tries + 1u);
    if (st == ERROR_CODE_SUCCESS) {
        s_connecting = true;
        return;
    }
    s_open_tries++;
    if (pl_hfp_batt_may_retry(s_open_tries)) {
        arm_retry();
    } else {
        pl_log("hfp_batt: giving up opening SLC\r\n");
    }
}

// The full standard AG indicator set, in BTstack hfp_ag_demo's order. The
// previous 4-entry subset (service/call/callsetup/callheld) is a legal +CIND
// list, but a HF looking up battchg/signal/roam by name finds nothing; the
// 2026-12-07 round saw the headset stop after AT+CIND? and never send AT+CMER,
// so the AG stayed in HFP_W4_ENABLE_INDICATORS_STATUS_UPDATE and never
// established the SLC. Cheap to test, and harmless if it is not the cause.
static const hfp_ag_indicator_t s_ag_indicators[] = {
    // index, name, min, max, status, mandatory, enabled, status_changed
    {1, "service", 0, 1, 1, 0, 0, 0},
    {2, "call", 0, 1, 0, 1, 1, 0},
    {3, "callsetup", 0, 3, 0, 1, 1, 0},
    {4, "battchg", 0, 5, 3, 0, 0, 0},
    {5, "signal", 0, 5, 5, 0, 1, 0},
    {6, "roam", 0, 1, 0, 0, 1, 0},
    {7, "callheld", 0, 2, 0, 1, 1, 0},
};
static const hfp_generic_status_indicator_t s_hf_indicators[] = {
    {PL_HFP_HF_INDICATOR_BATTERY, 1},
};

static void push(uint8_t percent) {
    s_percent = percent;
    pl_bt_push_battery_changed(percent);
}

static void slc_gone(const char *why) {
    if (s_slc_handle != HCI_CON_HANDLE_INVALID || s_percent != PL_BATT_UNKNOWN) {
        pl_log("hfp_batt: SLC down (%s)\r\n", why);
    }
    s_slc_handle = HCI_CON_HANDLE_INVALID;
    s_connecting = false;
    push(PL_BATT_UNKNOWN);
    pl_hfp_audio_on_slc_down();
}

static void report(const char *src, unsigned raw, uint8_t percent) {
    if (percent == PL_BATT_UNKNOWN) {
        pl_log("hfp_batt: %s raw=%u -> ignored\r\n", src, raw);
        return;
    }
    pl_log("hfp_batt: %s raw=%u -> %u%%\r\n", src, raw, (unsigned)percent);
    push(percent);
}

static hci_con_handle_t acl_handle_for(const bd_addr_t addr) {
    const hci_connection_t *conn = hci_connection_for_bd_addr_and_type(addr, BD_ADDR_TYPE_ACL);
    return conn != NULL ? conn->con_handle : HCI_CON_HANDLE_INVALID;
}

static void hfp_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    if (packet_type != HCI_EVENT_PACKET || hci_event_packet_get_type(packet) != HCI_EVENT_HFP_META) {
        return;
    }
    switch (hci_event_hfp_meta_get_subevent_code(packet)) {
        case HFP_SUBEVENT_SERVICE_LEVEL_CONNECTION_ESTABLISHED: {
            uint8_t status = hfp_subevent_service_level_connection_established_get_status(packet);
            bd_addr_t addr;
            hfp_subevent_service_level_connection_established_get_bd_addr(packet, addr);
            if (s_reap_pending && memcmp(addr, s_reap_addr, 6) == 0) {
                pl_log("hfp_batt: SLC result for released device ignored\r\n");
                break;
            }
            s_connecting = false;
            if (status != ERROR_CODE_SUCCESS) {
                pl_log("hfp_batt: SLC failed status=0x%02x\r\n", status);
                s_n_slc_fail++;
                s_last_slc_fail = status;
                s_no_hfp = status == SDP_SERVICE_NOT_FOUND;
                {
                    // Async failure (not "headset has no HFP"): retry, bounded
                    // by the same budget as a synchronous open failure.
                    pl_hfp_slc_fail_t act = pl_hfp_batt_slc_fail_action(s_no_hfp, s_a2dp_up, s_open_tries);
                    if (!s_no_hfp && s_a2dp_up) s_open_tries++;
                    if (act == PL_HFP_SLC_FAIL_RETRY) arm_retry();
                }
                break;
            }
            s_slc_handle = hfp_subevent_service_level_connection_established_get_acl_handle(packet);
            memcpy(s_addr, addr, 6);
            s_have_addr = true;
            s_no_hfp = false;
            s_n_slc_ok++;
            pl_log("hfp_batt: SLC up handle=0x%04x\r\n", s_slc_handle);
            break;
        }
        case HFP_SUBEVENT_SERVICE_LEVEL_CONNECTION_RELEASED: {
            hci_con_handle_t h = hfp_subevent_service_level_connection_released_get_acl_handle(packet);
            s_n_released++;
            if (h == s_slc_handle && s_slc_handle != HCI_CON_HANDLE_INVALID) {
                slc_gone("released");
            } else if (s_connecting && h == acl_handle_for(s_addr)) {
                // Closed before the SLC completed: BTstack reports that as
                // RELEASED, never as a failed ESTABLISHED.
                pl_log("hfp_batt: closed before SLC up\r\n");
                s_connecting = false;
            } else {
                pl_log("hfp_batt: stale SLC release handle=0x%04x ignored\r\n", h);
            }
            // A previous device's teardown may have been blocking our open.
            if (s_a2dp_up && s_open_tries > 0 && pl_hfp_batt_may_retry(s_open_tries)) try_open();
            break;
        }
        case HFP_SUBEVENT_HF_INDICATOR: {
            uint16_t uuid = hfp_subevent_hf_indicator_get_uuid(packet);
            uint8_t value = hfp_subevent_hf_indicator_get_value(packet);
            if (uuid == PL_HFP_HF_INDICATOR_BATTERY) {
                report("BIEV", value, pl_hfp_batt_decode_biev(uuid, value));
            } else {
                pl_log("hfp_batt: BIEV uuid=0x%04x value=%u (not battery)\r\n", uuid, value);
            }
            break;
        }
        case HFP_SUBEVENT_APPLE_BATTERY_LEVEL: {
            // NOT hfp_subevent_apple_battery_level_get_battery_level(): that
            // accessor reads past the end of what BTstack 1.6.2 emits. See
            // pl_hfp_batt_apple_event_level().
            uint16_t raw = pl_hfp_batt_apple_event_level(packet, size);
            if (raw == PL_HFP_APPLE_LEVEL_ABSENT) {
                pl_log("hfp_batt: IPHONEACCEV event too short (size=%u) ignored\r\n", (unsigned)size);
                break;
            }
            if (!s_line_has_battery) {
                pl_log("hfp_batt: IPHONEACCEV without battery key; stale level %u ignored\r\n", (unsigned)raw);
                break;
            }
            report("IPHONEACCEV", raw, pl_hfp_batt_decode_apple((uint8_t)raw));
            break;
        }
        case HFP_SUBEVENT_AT_MESSAGE_RECEIVED:
            // Required: the battery event alone cannot say whether this line had a battery key.
            {
                const char *line = hfp_subevent_at_message_received_get_command(packet);
                s_line_has_battery = pl_hfp_batt_line_has_apple_battery(line) != 0;
            }
            pl_hfp_audio_hfp_event(packet, size);
            pl_voice_hfp_at_line(hfp_subevent_at_message_received_get_command(packet));
            break;
        case HFP_SUBEVENT_AUDIO_CONNECTION_ESTABLISHED:
        case HFP_SUBEVENT_AUDIO_CONNECTION_RELEASED:
            pl_hfp_audio_hfp_event(packet, size);
            break;
        case HFP_SUBEVENT_SPEAKER_VOLUME:
            pl_voice_hfp_speaker_gain(hfp_subevent_speaker_volume_get_gain(packet));
            break;
        default:
            break;
    }
}

static void hci_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    (void)size;
    if (packet_type != HCI_EVENT_PACKET || hci_event_packet_get_type(packet) != HCI_EVENT_DISCONNECTION_COMPLETE) {
        return;
    }
    hci_con_handle_t handle = hci_event_disconnection_complete_get_connection_handle(packet);
    if (s_slc_handle != HCI_CON_HANDLE_INVALID && handle == s_slc_handle) {
        slc_gone("ACL disconnect");
    }
    // Deferred, never inline: let L2CAP/RFCOMM close their channels first, then
    // sweep whatever HFP still holds.
    hfp_connection_t *c = get_hfp_connection_context_for_acl_handle(handle, HFP_ROLE_AG);
    if (c != NULL) {
        reap_request(c->remote_addr);
        reap_arm();
    }
}

void pl_hfp_batt_init(void) {
    rfcomm_init();
    hfp_ag_init(PL_HFP_RFCOMM_CHANNEL);
    hfp_ag_init_supported_features(PL_HFP_AG_FEATURES);
    hfp_ag_init_codecs(sizeof(s_codecs), s_codecs);
    hfp_ag_init_ag_indicators((int)(sizeof(s_ag_indicators) / sizeof(s_ag_indicators[0])), s_ag_indicators);
    hfp_ag_init_hf_indicators((int)(sizeof(s_hf_indicators) / sizeof(s_hf_indicators[0])), s_hf_indicators);
    // Without this BTstack answers ERROR to AT+XAPL/AT+IPHONEACCEV. Feature
    // bit 1 = battery reporting.
    hfp_ag_init_apple_identification("iPhone", 0x02);
    hfp_ag_register_packet_handler(&hfp_handler);

    memset(s_sdp_buf, 0, sizeof(s_sdp_buf));
    hfp_ag_create_sdp_record_with_codecs(
        s_sdp_buf, sdp_create_service_record_handle(), PL_HFP_RFCOMM_CHANNEL, "Pico Link", 0,
        (uint16_t)PL_HFP_AG_FEATURES, sizeof(s_codecs), s_codecs
    );
    pl_sdp_register("HFP AG", s_sdp_buf, sizeof(s_sdp_buf));

    s_hci_cb.callback = &hci_handler;
    hci_add_event_handler(&s_hci_cb);
    pl_hfp_audio_init();
    pl_voice_init();
#ifdef PL_HFP_LOOPBACK
    pl_hfp_loopback_init();
#endif
}

uint16_t pl_hfp_batt_slc_handle(void) {
    return s_slc_handle;
}

bool pl_hfp_batt_headset_lacks_hfp(void) {
    return s_no_hfp;
}

void pl_hfp_batt_on_a2dp_connected(const uint8_t *addr) {
    if (s_a2dp_up && memcmp(s_addr, addr, 6) != 0) {
        // Switched device without a release for the old one.
        reap_request(s_addr);
        slc_gone("device changed");
    } else if (s_reap_pending && !s_reap_issued && memcmp(s_reap_addr, addr, 6) == 0) {
        reap_clear(); // same device is back and nothing was closed yet: reuse it
    }
    memcpy(s_addr, addr, 6);
    s_have_addr = true;
    s_a2dp_up = true;
    s_no_hfp = false;
    s_open_tries = 0;
    reap_step();
    try_open();
    pl_bt_push_battery_changed(s_percent);
}

void pl_hfp_batt_on_a2dp_released(void) {
    s_a2dp_up = false;
    s_no_hfp = false;
    s_open_tries = 0;
    if (s_retry_armed) {
        btstack_run_loop_remove_timer(&s_retry_timer);
        s_retry_armed = false;
    }
    slc_gone("a2dp released");
    if (s_have_addr) {
        reap_request(s_addr); // by address: works whether or not the SLC came up
        reap_step();
    }
}

#ifdef PL_HFP_BATT_TAP
// Lossless tap of BTstack's own HFP log lines: the console drops lines in the
// connect burst, this ring is printed 1 Hz until the SLC is up.
#define TAP_N 64
#define TAP_W 60
static char s_tap[TAP_N][TAP_W];
static uint32_t s_tap_ms[TAP_N];
static unsigned s_tap_head, s_tap_printed;
void pl_hfp_batt_tap(const char *msg) {
    if (strstr(msg, "hfp.c") == NULL && strstr(msg, "hfp_ag.c") == NULL) return;
    const char *p = strstr(msg, ": ");
    p = p != NULL ? p + 2 : msg;
    unsigned idx = s_tap_head++ % TAP_N;
    unsigned o = 0;
    const hfp_connection_t *c = s_have_addr ? get_hfp_connection_context_for_bd_addr(s_addr, HFP_ROLE_AG) : NULL;
    if (c != NULL) {
        o = (unsigned)snprintf(s_tap[idx], 18, "[%d,%d,%d,%d,%d]", (int)c->state, (int)c->command, (int)c->ok_pending,
                               (int)c->send_error, (int)c->codecs_state);
        if (o > 17u) o = 17u;
    }
    for (unsigned q = 0; p[q] != 0 && o < TAP_W - 1; q++, o++) s_tap[idx][o] = (p[q] == '\r' || p[q] == '\n') ? '|' : p[q];
    s_tap[idx][o] = 0;
    s_tap_ms[idx] = (uint32_t)(time_us_64() / 1000u);
}
static void tap_dump(void) {
    // 16-entry window advancing 10 per call (6 overlap): the console drops
    // lines in the burst, the overlap lets a later pass repeat them.
    unsigned from = s_tap_printed;
    if (s_tap_head - from > TAP_N) from = s_tap_head - TAP_N;
    unsigned to = s_tap_head < from + 16u ? s_tap_head : from + 16u;
    for (unsigned k = from; k < to; k++) {
        pl_log("hfp_tap: %u %lu %s\r\n", k, (unsigned long)s_tap_ms[k % TAP_N], s_tap[k % TAP_N]);
    }
    if (to - from >= 16u) s_tap_printed = from + 10u;
}
#endif // PL_HFP_BATT_TAP
#ifdef PL_DEBUG_REMOTE
// 1 Hz diagnostic (called from the voice state line): one-off logs are lost in
// the console flood, this survives. Shows where the AG state machine sits.
void pl_hfp_batt_debug_line(void) {
    const hfp_connection_t *c = s_have_addr ? get_hfp_connection_context_for_bd_addr(s_addr, HFP_ROLE_AG) : NULL;
    pl_log("hfp_batt: dbg a2dp=%d slc=0x%04x conn=%d nohfp=%d tries=%u reap=%d/%d ok=%u fail=%u(0x%02x) rel=%u ctx=%d st=%d cmd=%d cid=0x%x feat=0x%x\r\n",
           (int)s_a2dp_up, (unsigned)s_slc_handle, (int)s_connecting, (int)s_no_hfp, s_open_tries, (int)s_reap_pending,
           (int)s_reap_issued, s_n_slc_ok, s_n_slc_fail, (unsigned)s_last_slc_fail, s_n_released, c != NULL,
           c != NULL ? (int)c->state : -1, c != NULL ? (int)c->command : -1, c != NULL ? (unsigned)c->rfcomm_cid : 0u,
           c != NULL ? (unsigned)c->remote_supported_features : 0u);
#ifdef PL_HFP_BATT_TAP
    if (s_a2dp_up && s_slc_handle == HCI_CON_HANDLE_INVALID) tap_dump();
#endif
}
#endif
