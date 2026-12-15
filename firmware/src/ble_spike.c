// THROWAWAY coexistence soak spike (bead pico-link-l838.2). Not for merge.
#include "ble_spike.h"

#include <stdio.h>
#include <stdbool.h>
#include <string.h>

#include "ble_spike.h" // NOLINT
#include "btstack.h"
#include "usb_pump.h"
#include "ble_spike_db.h"

#define SPIKE_VALUE_HANDLE ATT_CHARACTERISTIC_0000FF11_0000_1000_8000_00805F9B34FB_01_VALUE_HANDLE

static btstack_packet_callback_registration_t s_hci_cb;
static btstack_timer_source_t s_timer;

static volatile uint8_t s_want_adv;     // 0/1/2
static volatile uint8_t s_want_traffic; // 0/1
static uint8_t s_applied_adv = 0xFF;
static bool s_working;
static hci_con_handle_t s_con = HCI_CON_HANDLE_INVALID;
static uint16_t s_mtu = 23;
static uint16_t s_interval; // 1.25 ms units
static uint32_t s_tick;
static int s_pending;
static uint32_t s_notif_ok, s_notif_fail, s_writes, s_connects, s_disconnects;
static uint8_t s_last_disc_reason;
static uint8_t s_payload[200];
static volatile bool s_update_pending;
// round 2: requested LE conn params (units 1.25 ms / 10 ms), set by BLE PARAMS
static uint16_t s_req_min = 24, s_req_max = 40, s_req_lat = 0, s_req_to = 600;
static bool s_use_ll_update; // 1: HCI LE_Connection_Update instead of L2CAP request

static const uint8_t adv_data[] = {
    2, BLUETOOTH_DATA_TYPE_FLAGS, 0x06,
    8, BLUETOOTH_DATA_TYPE_COMPLETE_LOCAL_NAME, 'P', 'L', 's', 'p', 'i', 'k', 'e',
};

static void apply_adv(void) {
    if (!s_working) return;
    uint8_t want = s_want_adv;
    if (s_con != HCI_CON_HANDLE_INVALID) want = 0; // advertising stops on connect
    if (want == s_applied_adv) return;
    s_applied_adv = want;
    if (want == 0) {
        gap_advertisements_enable(0);
        pl_log("ble: adv OFF\r\n");
        return;
    }
    bd_addr_t null_addr;
    memset(null_addr, 0, 6);
    uint16_t iv = (want == 1) ? 0x0800 : 0x00A0; // 1.28 s / 100 ms
    gap_advertisements_set_params(iv, iv, 0, 0, null_addr, 0x07, 0x00);
    gap_advertisements_set_data(sizeof(adv_data), (uint8_t *)adv_data);
    gap_advertisements_enable(1);
    pl_log("ble: adv ON mode=%u interval_units=0x%04x\r\n", want, iv);
}

static void pump(void) {
    while (s_pending > 0 && s_con != HCI_CON_HANDLE_INVALID) {
        if (!att_server_can_send_packet_now(s_con)) {
            att_server_request_can_send_now_event(s_con);
            return;
        }
        uint16_t len = (s_mtu > 3) ? (uint16_t)(s_mtu - 3) : 20;
        if (len > 170) len = 170;
        s_payload[0] = (uint8_t)s_notif_ok;
        uint8_t st = att_server_notify(s_con, SPIKE_VALUE_HANDLE, s_payload, len);
        if (st == 0) {
            s_notif_ok++;
        } else {
            s_notif_fail++;
        }
        s_pending--;
    }
    if (s_con == HCI_CON_HANDLE_INVALID) s_pending = 0;
}

static void timer_handler(btstack_timer_source_t *ts) {
    s_tick++;
    apply_adv();
    if (s_update_pending) {
        s_update_pending = false;
        if (s_con != HCI_CON_HANDLE_INVALID) {
            if (s_use_ll_update) gap_update_connection_parameters(s_con, s_req_min, s_req_max, s_req_lat, s_req_to);
            else gap_request_connection_parameter_update(s_con, s_req_min, s_req_max, s_req_lat, s_req_to);
            pl_log("ble: update requested min=%u max=%u lat=%u to=%u ll=%d\r\n", s_req_min, s_req_max, s_req_lat, s_req_to, s_use_ll_update);
        }
    }
    if (s_want_traffic && s_con != HCI_CON_HANDLE_INVALID) {
        s_pending += 1;
        if ((s_tick % 25) == 0) s_pending += 6; // ~1 KB burst every 5 s
        if (s_pending > 40) s_pending = 40;
        pump();
    }
    if ((s_tick % 50) == 0) { // every 10 s
        pl_log(
            "ble: st adv=%u conn=%d mtu=%u itv=%u notif_ok=%lu fail=%lu writes=%lu connects=%lu disc=%lu last_reason=0x%02x\r\n",
            s_applied_adv, s_con != HCI_CON_HANDLE_INVALID, s_mtu, s_interval, (unsigned long)s_notif_ok,
            (unsigned long)s_notif_fail, (unsigned long)s_writes, (unsigned long)s_connects,
            (unsigned long)s_disconnects, s_last_disc_reason
        );
    }
    btstack_run_loop_set_timer(ts, 200);
    btstack_run_loop_add_timer(ts);
}

static void att_handler(uint8_t type, uint16_t ch, uint8_t *packet, uint16_t size) {
    (void)ch; (void)size;
    if (type != HCI_EVENT_PACKET) return;
    switch (hci_event_packet_get_type(packet)) {
        case ATT_EVENT_CAN_SEND_NOW:
            pump();
            break;
        case ATT_EVENT_MTU_EXCHANGE_COMPLETE:
            s_mtu = att_event_mtu_exchange_complete_get_MTU(packet);
            pl_log("ble: ATT MTU = %u\r\n", s_mtu);
            break;
        default:
            break;
    }
}

static void hci_handler(uint8_t type, uint16_t ch, uint8_t *packet, uint16_t size) {
    (void)ch; (void)size;
    if (type != HCI_EVENT_PACKET) return;
    switch (hci_event_packet_get_type(packet)) {
        case BTSTACK_EVENT_STATE:
            if (btstack_event_state_get_state(packet) == HCI_STATE_WORKING) {
                s_working = true;
                hci_send_cmd(&hci_le_read_buffer_size);
                pl_log("ble: stack working\r\n");
            }
            break;
        case HCI_EVENT_COMMAND_COMPLETE:
            if (hci_event_command_complete_get_command_opcode(packet) == hci_le_read_buffer_size.opcode) {
                const uint8_t *rp = hci_event_command_complete_get_return_parameters(packet);
                pl_log("ble: LE_Read_Buffer_Size status=%u acl_len=%u acl_num=%u\r\n", rp[0],
                       (unsigned)(rp[1] | (rp[2] << 8)), rp[3]);
            }
            break;
        case HCI_EVENT_LE_META:
            switch (hci_event_le_meta_get_subevent_code(packet)) {
                case HCI_SUBEVENT_LE_CONNECTION_COMPLETE:
                    if (hci_subevent_le_connection_complete_get_status(packet) == 0) {
                        s_con = hci_subevent_le_connection_complete_get_connection_handle(packet);
                        s_interval = hci_subevent_le_connection_complete_get_conn_interval(packet);
                        s_connects++;
                        s_mtu = 23;
                        pl_log("ble: LE CONNECTED handle=0x%04x interval=%u (x1.25ms) latency=%u\r\n", s_con, s_interval,
                               hci_subevent_le_connection_complete_get_conn_latency(packet));
                        if (s_use_ll_update) {
                            gap_update_connection_parameters(s_con, s_req_min, s_req_max, s_req_lat, s_req_to);
                        } else {
                            gap_request_connection_parameter_update(s_con, s_req_min, s_req_max, s_req_lat, s_req_to);
                        }
                        pl_log("ble: requested params min=%u max=%u lat=%u to=%u ll=%d\r\n", s_req_min, s_req_max, s_req_lat, s_req_to, s_use_ll_update);
                        s_applied_adv = 0xFF;
                    } else {
                        pl_log("ble: LE connect failed status=0x%02x\r\n",
                               hci_subevent_le_connection_complete_get_status(packet));
                    }
                    break;
                case HCI_SUBEVENT_LE_CONNECTION_UPDATE_COMPLETE:
                    s_interval = hci_subevent_le_connection_update_complete_get_conn_interval(packet);
                    pl_log("ble: LE conn update status=0x%02x interval=%u latency=%u timeout=%u\r\n",
                           hci_subevent_le_connection_update_complete_get_status(packet), s_interval,
                           hci_subevent_le_connection_update_complete_get_conn_latency(packet),
                           hci_subevent_le_connection_update_complete_get_supervision_timeout(packet));
                    break;
                default:
                    break;
            }
            break;
        case HCI_EVENT_MODE_CHANGE:
            pl_log("ble: MODE_CHANGE status=%u handle=0x%04x mode=%u interval=%u\r\n", hci_event_mode_change_get_status(packet),
                   hci_event_mode_change_get_handle(packet), hci_event_mode_change_get_mode(packet),
                   hci_event_mode_change_get_interval(packet));
            break;
        case HCI_EVENT_DISCONNECTION_COMPLETE: {
            hci_con_handle_t h = hci_event_disconnection_complete_get_connection_handle(packet);
            if (h == s_con) {
                s_last_disc_reason = hci_event_disconnection_complete_get_reason(packet);
                s_disconnects++;
                pl_log("ble: LE DISCONNECTED reason=0x%02x\r\n", s_last_disc_reason);
                s_con = HCI_CON_HANDLE_INVALID;
                s_pending = 0;
                s_applied_adv = 0xFF; // re-apply advertising
            }
            break;
        }
        default:
            break;
    }
}

static uint16_t att_read_cb(hci_con_handle_t c, uint16_t h, uint16_t off, uint8_t *buf, uint16_t sz) {
    (void)c; (void)h; (void)off; (void)buf; (void)sz;
    return 0;
}
static int att_write_cb(hci_con_handle_t c, uint16_t h, uint16_t tm, uint16_t off, uint8_t *buf, uint16_t sz) {
    (void)c; (void)h; (void)tm; (void)off; (void)buf; (void)sz;
    s_writes++;
    return 0;
}

void pl_ble_spike_init(void) {
    sm_init();
    sm_set_io_capabilities(IO_CAPABILITY_NO_INPUT_NO_OUTPUT);
    sm_set_authentication_requirements(0);
    att_server_init(profile_data, att_read_cb, att_write_cb);
    att_server_register_packet_handler(att_handler);
    s_hci_cb.callback = &hci_handler;
    hci_add_event_handler(&s_hci_cb);
    memset(s_payload, 0xA5, sizeof(s_payload));
    btstack_run_loop_set_timer_handler(&s_timer, timer_handler);
    btstack_run_loop_set_timer(&s_timer, 200);
    btstack_run_loop_add_timer(&s_timer);
}

void pl_ble_spike_set_adv(uint8_t mode) { s_want_adv = mode; }
void pl_ble_spike_set_traffic(uint8_t on) { s_want_traffic = on; }
void pl_ble_spike_set_params(uint16_t mn, uint16_t mx, uint16_t lat, uint16_t to, bool ll) {
    s_req_min = mn; s_req_max = mx; s_req_lat = lat; s_req_to = to; s_use_ll_update = ll;
    pl_log("ble: params set min=%u max=%u lat=%u to=%u ll=%d\r\n", mn, mx, lat, to, ll);
}
void pl_ble_spike_update_now(void) { s_update_pending = true; }
void pl_ble_spike_status(void) {
    pl_log("ble: want_adv=%u want_traffic=%u applied_adv=%u conn=%d\r\n", s_want_adv, s_want_traffic, s_applied_adv,
           s_con != HCI_CON_HANDLE_INVALID);
}
