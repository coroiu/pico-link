// HFP AG service-level connection for headphone battery (bead pico-link-6cd0.7).
// Design: .planning/design/2026-12-07-headphone-battery.md.
//
// SLC only. We advertise HFP_AGSF_HF_INDICATORS and nothing else (no codec
// negotiation, voice recognition, in-band ring, 3-way), never call
// hfp_ag_establish_audio_connection and never drive the GSM model, so there is
// no reason for the headset to ask for SCO. The ESP32 controller has 0 sync
// connections, so a stray SCO request is refused cleanly.
#include <string.h>

#include "btstack.h"
#include "bt.h"
#include "hfp_batt.h"
#include "hfp_batt_decode.h"
#include "usb_pump.h" // pl_log

#define PL_HFP_RFCOMM_CHANNEL 1

static uint8_t s_sdp_buf[200];
static hci_con_handle_t s_slc_handle = HCI_CON_HANDLE_INVALID;
static bd_addr_t s_addr;
static bool s_have_addr;
static bool s_connecting;
static uint8_t s_percent = PL_BATT_UNKNOWN;
static btstack_packet_callback_registration_t s_hci_cb;
static bool s_a2dp_up;           // A2DP signaling currently up to s_addr
static bool s_line_has_battery;  // current AT line carried the Apple battery key
static unsigned s_open_tries;
static btstack_timer_source_t s_retry_timer;
static bool s_retry_armed;

static void try_open(void);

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
    if (!s_a2dp_up || s_slc_handle != HCI_CON_HANDLE_INVALID || s_connecting) return;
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
}

static void report(const char *src, unsigned raw, uint8_t percent) {
    if (percent == PL_BATT_UNKNOWN) {
        pl_log("hfp_batt: %s raw=%u -> ignored\r\n", src, raw);
        return;
    }
    pl_log("hfp_batt: %s raw=%u -> %u%%\r\n", src, raw, (unsigned)percent);
    push(percent);
}

static void hfp_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    if (packet_type != HCI_EVENT_PACKET || hci_event_packet_get_type(packet) != HCI_EVENT_HFP_META) {
        return;
    }
    switch (hci_event_hfp_meta_get_subevent_code(packet)) {
        case HFP_SUBEVENT_SERVICE_LEVEL_CONNECTION_ESTABLISHED: {
            uint8_t status = hfp_subevent_service_level_connection_established_get_status(packet);
            s_connecting = false;
            if (status != ERROR_CODE_SUCCESS) {
                pl_log("hfp_batt: SLC failed status=0x%02x\r\n", status);
                break;
            }
            s_slc_handle = hfp_subevent_service_level_connection_established_get_acl_handle(packet);
            hfp_subevent_service_level_connection_established_get_bd_addr(packet, s_addr);
            s_have_addr = true;
            pl_log("hfp_batt: SLC up handle=0x%04x\r\n", s_slc_handle);
            break;
        }
        case HFP_SUBEVENT_SERVICE_LEVEL_CONNECTION_RELEASED: {
            hci_con_handle_t h = hfp_subevent_service_level_connection_released_get_acl_handle(packet);
            if (h == s_slc_handle && s_slc_handle != HCI_CON_HANDLE_INVALID) {
                slc_gone("released");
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
            // Raw AT line from the headset, for hardware debugging only.
            {
                const char *line = hfp_subevent_at_message_received_get_command(packet);
                s_line_has_battery = pl_hfp_batt_line_has_apple_battery(line) != 0;
                pl_log("hfp_batt: AT rx: %s\r\n", line);
            }
            break;
        case HFP_SUBEVENT_AUDIO_CONNECTION_ESTABLISHED:
            // Expected to fail (no SCO); never act on it.
            pl_log(
                "hfp_batt: SCO event status=0x%02x (expected failure; ignored)\r\n",
                hfp_subevent_audio_connection_established_get_status(packet)
            );
            break;
        default:
            break;
    }
}

static void hci_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    (void)size;
    if (packet_type == HCI_EVENT_PACKET && hci_event_packet_get_type(packet) == HCI_EVENT_DISCONNECTION_COMPLETE &&
        s_slc_handle != HCI_CON_HANDLE_INVALID &&
        hci_event_disconnection_complete_get_connection_handle(packet) == s_slc_handle) {
        slc_gone("ACL disconnect");
    }
}

void pl_hfp_batt_init(void) {
    rfcomm_init();
    hfp_ag_init(PL_HFP_RFCOMM_CHANNEL);
    hfp_ag_init_supported_features(1u << HFP_AGSF_HF_INDICATORS);
    hfp_ag_init_ag_indicators((int)(sizeof(s_ag_indicators) / sizeof(s_ag_indicators[0])), s_ag_indicators);
    hfp_ag_init_hf_indicators((int)(sizeof(s_hf_indicators) / sizeof(s_hf_indicators[0])), s_hf_indicators);
    // Without this BTstack answers ERROR to AT+XAPL/AT+IPHONEACCEV. Feature
    // bit 1 = battery reporting.
    hfp_ag_init_apple_identification("iPhone", 0x02);
    hfp_ag_register_packet_handler(&hfp_handler);

    memset(s_sdp_buf, 0, sizeof(s_sdp_buf));
    hfp_ag_create_sdp_record_with_codecs(
        s_sdp_buf, sdp_create_service_record_handle(), PL_HFP_RFCOMM_CHANNEL, "Pico Link", 0,
        (uint16_t)(1u << HFP_AGSF_HF_INDICATORS), 0, NULL
    );
    uint8_t st = sdp_register_service(s_sdp_buf);
    pl_log("hfp_batt: init sdp_register=0x%02x\r\n", st);

    s_hci_cb.callback = &hci_handler;
    hci_add_event_handler(&s_hci_cb);
}

void pl_hfp_batt_on_a2dp_connected(const uint8_t *addr) {
    memcpy(s_addr, addr, 6);
    s_have_addr = true;
    s_a2dp_up = true;
    s_open_tries = 0;
    try_open();
    pl_bt_push_battery_changed(s_percent);
}

void pl_hfp_batt_on_a2dp_released(void) {
    s_a2dp_up = false;
    s_open_tries = 0;
    if (s_retry_armed) {
        btstack_run_loop_remove_timer(&s_retry_timer);
        s_retry_armed = false;
    }
    if (s_slc_handle != HCI_CON_HANDLE_INVALID) {
        hfp_ag_release_service_level_connection(s_slc_handle);
    }
    slc_gone("a2dp released");
}
