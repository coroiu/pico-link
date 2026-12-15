// Pico Link firmware -- bead pico-link-l838.3: BLE control transport shell. See
// ble_control.h and ble_control_logic.h; design
// .planning/design/2026-12-15-ble-control.md.
//
// Everything below runs in BTstack's context (ATT callbacks, HCI/SM/L2CAP event
// handlers and one run-loop timer are all serialised), so the state here needs no
// lock. The router (cfg_router.c) is the only thing shared with other contexts.
#include "ble_control.h"

#include <string.h>

#include "pico/time.h"

#include "btstack.h"
#include "ble/le_device_db_tlv.h"
#include "btstack_tlv.h"

#include "ble_control_db.h"
#include "ble_control_logic.h"
#include "bt.h"
#include "cfg_router.h"
#include "usb_pump.h"

// Temporary dev switch (CMake PL_BLE_DEV_OPEN, needs PL_DEBUG_REMOTE): treat every
// link as authorised and confirm every Just Works pairing. NEVER in a release
// build; replaced by the l838.4 window and bond policy.
#ifndef PL_BLE_DEV_OPEN
#define PL_BLE_DEV_OPEN 0
#endif
#if PL_BLE_DEV_OPEN && !defined(PL_DEBUG_REMOTE)
#error "PL_BLE_DEV_OPEN opens the control channel to anyone: debug builds (PL_DEBUG_REMOTE) only"
#endif

#define H_HELLO ATT_CHARACTERISTIC_c96f5fc6_02be_495b_8488_78a8fd4b0a98_01_VALUE_HANDLE
#define H_RPC_IN ATT_CHARACTERISTIC_a184202b_e2a7_463f_8844_a44d34d0f42d_01_VALUE_HANDLE
#define H_RPC_OUT ATT_CHARACTERISTIC_7ea002db_417b_4634_bba4_65483d55245f_01_VALUE_HANDLE
#define H_RPC_OUT_CCC ATT_CHARACTERISTIC_7ea002db_417b_4634_bba4_65483d55245f_01_CLIENT_CONFIGURATION_HANDLE

#define PL_BLE_TICK_MS 250

// The one response in flight is copied here at request time (the router's
// published snapshots keep changing). Sized by the router's own reply bound.
static uint8_t s_reply[PL_CFG_REPLY_BUF_LEN];
_Static_assert(sizeof(s_reply) >= PL_CONFIG_LIBRARY_BUF_LEN, "BLE reply buffer smaller than the largest router reply");
static uint8_t s_frag[PL_BLE_MAX_FRAG];

static btstack_packet_callback_registration_t s_hci_cb;
static btstack_packet_callback_registration_t s_sm_cb;
static btstack_packet_callback_registration_t s_l2cap_cb;
static btstack_timer_source_t s_timer;

static hci_con_handle_t s_con = HCI_CON_HANDLE_INVALID;
static uint16_t s_mtu = 23;
static uint16_t s_interval; // 1.25 ms units
static uint8_t s_latency;
static pl_ble_rx_t s_rx;
static pl_ble_tx_t s_tx;
static uint8_t *s_out_buf; // router mailbox of the OUT being reassembled
static pl_ble_params_t s_params;
static pl_ble_adv_t s_adv_applied = (pl_ble_adv_t)0xFF;
static bool s_working;
static uint32_t s_dropped_tx, s_requests;

bool pl_ble_control_connected(void) {
    return s_con != HCI_CON_HANDLE_INVALID;
}

static uint64_t now_us(void) {
    return time_us_64();
}

static bool link_authorised(hci_con_handle_t con) {
    bool enc = gap_security_level(con) >= LEVEL_2;
    return pl_ble_link_authorised(enc, gap_bonded(con), PL_BLE_DEV_OPEN != 0);
}

// --- advertising ---------------------------------------------------------------

// BTstack keeps the pointer it is given, so these stay static. Flags + the 128-bit
// service UUID (so a Web Bluetooth filter on the service finds us).
static uint8_t s_adv_data[3 + 2 + 16];
static void build_adv_data(void) {
    static const uint8_t uuid[16] = PL_BLE_SERVICE_UUID_LE;
    s_adv_data[0] = 2;
    s_adv_data[1] = BLUETOOTH_DATA_TYPE_FLAGS;
    s_adv_data[2] = 0x06;
    s_adv_data[3] = 17;
    s_adv_data[4] = BLUETOOTH_DATA_TYPE_COMPLETE_LIST_OF_128_BIT_SERVICE_CLASS_UUIDS;
    memcpy(&s_adv_data[5], uuid, sizeof(uuid));
}
static const uint8_t s_scan_rsp[] = {
    10, BLUETOOTH_DATA_TYPE_COMPLETE_LOCAL_NAME, 'P', 'i', 'c', 'o', ' ', 'L', 'i', 'n', 'k',
};

static bool window_open(void) {
    // l838.4 owns the real "Allow a phone" window. Until then only the dev flag
    // opens it, so a non-dev build never advertises without a bonded phone.
    return PL_BLE_DEV_OPEN != 0;
}

static void apply_adv(void) {
    if (!s_working) {
        return;
    }
    bool inquiry = pl_bt_inquiry_active() || pl_bt_scan_wanted();
    pl_ble_adv_t want = pl_ble_adv_decide(
        (uint8_t)le_device_db_count(), window_open(), s_con != HCI_CON_HANDLE_INVALID, inquiry
    );
    if (want == s_adv_applied) {
        return;
    }
    s_adv_applied = want;
    gap_advertisements_enable(0);
    if (want == PL_BLE_ADV_OFF) {
        pl_log("ble: adv OFF\r\n");
        return;
    }
    uint16_t iv = want == PL_BLE_ADV_FAST ? PL_BLE_ADV_FAST_UNITS : PL_BLE_ADV_SLOW_UNITS;
    bd_addr_t null_addr;
    memset(null_addr, 0, sizeof(null_addr));
    gap_advertisements_set_params(iv, iv, 0, 0, null_addr, 0x07, 0x00);
    gap_advertisements_set_data(sizeof(s_adv_data), s_adv_data);
    gap_scan_response_set_data(sizeof(s_scan_rsp), (uint8_t *)s_scan_rsp);
    gap_advertisements_enable(1);
    pl_log("ble: adv %s\r\n", want == PL_BLE_ADV_FAST ? "FAST 100ms" : "SLOW 1.28s");
}

// --- responses -----------------------------------------------------------------

static void pump(void) {
    while (s_tx.active && s_con != HCI_CON_HANDLE_INVALID) {
        if (!link_authorised(s_con)) {
            pl_ble_tx_cancel(&s_tx);
            return;
        }
        if (!att_server_can_send_packet_now(s_con)) {
            att_server_request_can_send_now_event(s_con);
            return;
        }
        uint16_t n = pl_ble_tx_build(&s_tx, s_frag, pl_ble_max_frag(s_mtu));
        if (n == 0) {
            pl_ble_tx_cancel(&s_tx);
            return;
        }
        if (att_server_notify(s_con, H_RPC_OUT, s_frag, n) != 0) {
            // Not subscribed, or the stack refused. The host's next request
            // supersedes this response; do not retry forever.
            s_dropped_tx++;
            pl_ble_tx_cancel(&s_tx);
            return;
        }
        (void)pl_ble_tx_ack(&s_tx);
    }
}

static void respond(uint8_t tag, pl_ble_status_t st, const uint8_t *payload, uint16_t len) {
    pl_ble_tx_start(&s_tx, tag, st, payload, len, now_us());
    pump();
}

static pl_ble_status_t map_status(pl_cfg_status_t s) {
    switch (s) {
    case PL_CFG_ST_OK:
        return PL_BLE_ST_OK;
    case PL_CFG_ST_BUSY:
        return PL_BLE_ST_BUSY;
    case PL_CFG_ST_USB_ONLY:
        return PL_BLE_ST_USB_ONLY;
    case PL_CFG_ST_REFUSED:
        return PL_BLE_ST_REFUSED;
    default:
        return PL_BLE_ST_STALL;
    }
}

static void finish_out(uint8_t tag, uint8_t request, uint16_t len) {
    pl_cfg_status_t st = pl_cfg_out_complete(PL_CFG_XPORT_BLE, request, len);
    s_out_buf = NULL;
    pl_ble_rx_reset(&s_rx);
    respond(tag, map_status(st), NULL, 0);
}

// One written fragment of rpc_in. The router is called only for real requests,
// never for link housekeeping (hello reads, CCCD writes): every route() call
// stamps the host lease (cfg_router.c, l838.10).
static void handle_fragment(const uint8_t *f, uint16_t n) {
    pl_ble_rx_step_t s = pl_ble_rx_feed(&s_rx, f, n, now_us());
    if (s.kind == PL_BLE_RX_ERROR) {
        if (s.abort_claim) {
            pl_cfg_out_abort(PL_CFG_XPORT_BLE);
        }
        s_out_buf = NULL;
        respond(s.tag, s.status, NULL, 0);
        return;
    }
    if (s.kind == PL_BLE_RX_MORE) {
        if (s_out_buf == NULL) {
            pl_ble_rx_reset(&s_rx);
            respond(s.tag, PL_BLE_ST_BAD_FRAME, NULL, 0);
            return;
        }
        if (!pl_cfg_out_owned(PL_CFG_XPORT_BLE)) { // claim timed out / taken over
            s_out_buf = NULL;
            pl_ble_rx_reset(&s_rx);
            respond(s.tag, PL_BLE_ST_BUSY, NULL, 0);
            return;
        }
        memcpy(s_out_buf + s.data_off, s.data, s.data_len);
        if (s.last) {
            finish_out(s.tag, s.request, s.length);
        }
        return;
    }

    // START: a new request cancels whatever was unfinished, both directions.
    pl_ble_tx_cancel(&s_tx);
    if (s.abort_claim) {
        pl_cfg_out_abort(PL_CFG_XPORT_BLE);
    }
    s_out_buf = NULL;
    s_requests++;
    pl_cfg_result_t r = pl_cfg_route(
        PL_CFG_XPORT_BLE, s.request, s.dir, s.wValue, s.length, s_reply, (uint16_t)sizeof(s_reply)
    );
    if (r.status != PL_CFG_ST_OK) {
        pl_ble_rx_reset(&s_rx);
        respond(s.tag, map_status(r.status), NULL, 0);
        return;
    }
    if (s.dir == PL_CFG_DIR_IN) {
        respond(s.tag, PL_BLE_ST_OK, s_reply, r.len);
        return;
    }
    if (r.out_buf == NULL) { // OUT with no data stage
        pl_ble_rx_reset(&s_rx);
        respond(s.tag, PL_BLE_ST_OK, NULL, 0);
        return;
    }
    if (s.length != r.len || s.data_len > r.len) { // router and frame disagree
        pl_cfg_out_abort(PL_CFG_XPORT_BLE);
        pl_ble_rx_reset(&s_rx);
        respond(s.tag, PL_BLE_ST_BAD_FRAME, NULL, 0);
        return;
    }
    s_out_buf = r.out_buf;
    memcpy(s_out_buf, s.data, s.data_len);
    if (s.last) {
        finish_out(s.tag, s.request, s.length);
    }
}

// --- ATT callbacks ----------------------------------------------------------------

static uint8_t hello_state(hci_con_handle_t con) {
    uint8_t st = 0;
    if (link_authorised(con) && PL_BLE_DEV_OPEN == 0) {
        st |= PL_BLE_HELLO_BONDED;
    }
    if (window_open()) {
        st |= PL_BLE_HELLO_WINDOW_OPEN;
    }
    if (le_device_db_count() >= PL_BLE_PHONE_MAX) {
        st |= PL_BLE_HELLO_SLOTS_FULL;
    }
    return st;
}

static uint16_t att_read_cb(hci_con_handle_t con, uint16_t handle, uint16_t offset, uint8_t *buf, uint16_t size) {
    if (handle == H_HELLO) {
        uint8_t hello[PL_BLE_HELLO_LEN];
        pl_ble_hello_encode(hello, s_mtu, hello_state(con), s_interval, s_latency);
        return att_read_callback_handle_blob(hello, sizeof(hello), offset, buf, size);
    }
    return 0;
}

static int att_write_cb(
    hci_con_handle_t con, uint16_t handle, uint16_t transaction_mode, uint16_t offset, uint8_t *buf, uint16_t size
) {
    if (handle != H_RPC_IN && handle != H_RPC_OUT_CCC) {
        return 0;
    }
    // Belt and braces next to the ATT permission flags in the .gatt file: an
    // explicit encrypted-and-bonded check, so a wrong permission bit cannot open
    // the service.
    if (!link_authorised(con)) {
        return ATT_ERROR_INSUFFICIENT_AUTHENTICATION;
    }
    if (handle == H_RPC_OUT_CCC) {
        return 0; // att_server stores the subscription itself
    }
    // Never rely on prepared/long writes (design 2.2).
    if (transaction_mode != ATT_TRANSACTION_MODE_NONE || offset != 0) {
        return ATT_ERROR_REQUEST_NOT_SUPPORTED;
    }
    handle_fragment(buf, size);
    return 0;
}

// --- events ----------------------------------------------------------------------

static void on_connected(hci_con_handle_t h, uint16_t interval, uint8_t latency) {
    s_con = h;
    s_mtu = 23;
    s_interval = interval;
    s_latency = latency;
    pl_ble_rx_reset(&s_rx);
    pl_ble_tx_cancel(&s_tx);
    s_out_buf = NULL;
    pl_ble_params_on_connect(&s_params, now_us());
    pl_ble_params_on_interval(&s_params, interval);
    s_adv_applied = (pl_ble_adv_t)0xFF;
    pl_log("ble: connected h=0x%04x itv=%u lat=%u\r\n", h, interval, latency);
}

static void on_disconnected(uint8_t reason) {
    pl_log("ble: disconnected reason=0x%02x (requests=%lu dropped_tx=%lu)\r\n", reason, (unsigned long)s_requests,
           (unsigned long)s_dropped_tx);
    s_con = HCI_CON_HANDLE_INVALID;
    pl_ble_rx_reset(&s_rx);
    pl_ble_tx_cancel(&s_tx);
    s_out_buf = NULL;
    pl_ble_params_on_disconnect(&s_params);
    // Drops this link's unfinished claim and, if no USB page is the present
    // host, reverts previews at once.
    pl_cfg_transport_reset(PL_CFG_XPORT_BLE);
    s_adv_applied = (pl_ble_adv_t)0xFF;
}

static void send_params(pl_ble_params_action_t a) {
    if (s_con == HCI_CON_HANDLE_INVALID) {
        return;
    }
    if (a == PL_BLE_PARAMS_SEND_L2CAP) {
        gap_request_connection_parameter_update(
            s_con, PL_BLE_PARAM_ITV_MIN, PL_BLE_PARAM_ITV_MAX, PL_BLE_PARAM_LATENCY, PL_BLE_PARAM_TIMEOUT
        );
    } else {
        gap_update_connection_parameters(
            s_con, PL_BLE_PARAM_ITV_MIN, PL_BLE_PARAM_ITV_MAX, PL_BLE_PARAM_LATENCY, PL_BLE_PARAM_TIMEOUT
        );
    }
    pl_log("ble: conn params requested via %s\r\n", a == PL_BLE_PARAMS_SEND_L2CAP ? "L2CAP" : "LL");
}

static void hci_handler(uint8_t type, uint16_t ch, uint8_t *packet, uint16_t size) {
    (void)ch;
    (void)size;
    if (type != HCI_EVENT_PACKET) {
        return;
    }
    switch (hci_event_packet_get_type(packet)) {
    case BTSTACK_EVENT_STATE:
        if (btstack_event_state_get_state(packet) == HCI_STATE_WORKING) {
            s_working = true;
            pl_log("ble: stack working\r\n");
        } else {
            s_working = false;
            s_adv_applied = (pl_ble_adv_t)0xFF;
        }
        break;
    case HCI_EVENT_LE_META:
        switch (hci_event_le_meta_get_subevent_code(packet)) {
        case HCI_SUBEVENT_LE_CONNECTION_COMPLETE:
            if (hci_subevent_le_connection_complete_get_status(packet) == 0) {
                on_connected(
                    hci_subevent_le_connection_complete_get_connection_handle(packet),
                    hci_subevent_le_connection_complete_get_conn_interval(packet),
                    (uint8_t)hci_subevent_le_connection_complete_get_conn_latency(packet)
                );
            }
            break;
        case HCI_SUBEVENT_LE_ENHANCED_CONNECTION_COMPLETE_V1:
            if (hci_subevent_le_enhanced_connection_complete_v1_get_status(packet) == 0) {
                on_connected(
                    hci_subevent_le_enhanced_connection_complete_v1_get_connection_handle(packet),
                    hci_subevent_le_enhanced_connection_complete_v1_get_conn_interval(packet),
                    (uint8_t)hci_subevent_le_enhanced_connection_complete_v1_get_conn_latency(packet)
                );
            }
            break;
        case HCI_SUBEVENT_LE_CONNECTION_UPDATE_COMPLETE:
            if (hci_subevent_le_connection_update_complete_get_connection_handle(packet) == s_con) {
                s_interval = hci_subevent_le_connection_update_complete_get_conn_interval(packet);
                s_latency = (uint8_t)hci_subevent_le_connection_update_complete_get_conn_latency(packet);
                pl_ble_params_on_interval(&s_params, s_interval);
                pl_log("ble: conn update status=0x%02x itv=%u lat=%u to=%u\r\n",
                       hci_subevent_le_connection_update_complete_get_status(packet), s_interval, s_latency,
                       hci_subevent_le_connection_update_complete_get_supervision_timeout(packet));
            }
            break;
        default:
            break;
        }
        break;
    case HCI_EVENT_DISCONNECTION_COMPLETE:
        if (hci_event_disconnection_complete_get_connection_handle(packet) == s_con) {
            on_disconnected(hci_event_disconnection_complete_get_reason(packet));
        }
        break;
    case ATT_EVENT_MTU_EXCHANGE_COMPLETE:
        s_mtu = att_event_mtu_exchange_complete_get_MTU(packet);
        pl_log("ble: ATT MTU %u\r\n", s_mtu);
        break;
    case ATT_EVENT_CAN_SEND_NOW:
        pump();
        break;
    default:
        break;
    }
}

static void l2cap_handler(uint8_t type, uint16_t ch, uint8_t *packet, uint16_t size) {
    (void)ch;
    (void)size;
    if (type == HCI_EVENT_PACKET && hci_event_packet_get_type(packet) == L2CAP_EVENT_CONNECTION_PARAMETER_UPDATE_RESPONSE &&
        l2cap_event_connection_parameter_update_response_get_handle(packet) == s_con) {
        bool ok = l2cap_event_connection_parameter_update_response_get_result(packet) == 0;
        pl_log("ble: L2CAP param update %s\r\n", ok ? "accepted" : "refused");
        pl_ble_params_on_l2cap_result(&s_params, ok);
    }
}

static void sm_handler(uint8_t type, uint16_t ch, uint8_t *packet, uint16_t size) {
    (void)ch;
    (void)size;
    if (type != HCI_EVENT_PACKET) {
        return;
    }
    switch (hci_event_packet_get_type(packet)) {
    case SM_EVENT_JUST_WORKS_REQUEST: {
        hci_con_handle_t h = sm_event_just_works_request_get_handle(packet);
        // Bonding policy is l838.4 (60 s window, 4 phones). Until then every new
        // bond is declined, so nothing can become authorised -- except under the
        // dev flag.
        if (PL_BLE_DEV_OPEN) {
            sm_just_works_confirm(h);
        } else {
            sm_bonding_decline(h);
            pl_log("ble: pairing declined (no allow window yet)\r\n");
        }
        break;
    }
    case SM_EVENT_PAIRING_COMPLETE:
        pl_log("ble: pairing complete status=%u reason=%u\r\n", sm_event_pairing_complete_get_status(packet),
               sm_event_pairing_complete_get_reason(packet));
        break;
    default:
        break;
    }
}

static void timer_handler(btstack_timer_source_t *ts) {
    apply_adv();
    if (s_con != HCI_CON_HANDLE_INVALID) {
        pl_ble_params_action_t a = pl_ble_params_tick(&s_params, now_us());
        if (a != PL_BLE_PARAMS_NONE) {
            send_params(a);
        }
        if (pl_ble_tx_expired(&s_tx, now_us())) {
            s_dropped_tx++;
            pl_ble_tx_cancel(&s_tx);
        }
    }
    btstack_run_loop_set_timer(ts, PL_BLE_TICK_MS);
    btstack_run_loop_add_timer(ts);
}

void pl_ble_control_init(void) {
    // Bonds live in the same TLV bank persist.c opened (the caller runs after
    // pl_persist_init).
    const btstack_tlv_t *tlv_impl = NULL;
    void *tlv_ctx = NULL;
    btstack_tlv_get_instance(&tlv_impl, &tlv_ctx);
    le_device_db_tlv_configure(tlv_impl, tlv_ctx);

    sm_init();
    sm_set_io_capabilities(IO_CAPABILITY_NO_INPUT_NO_OUTPUT); // Just Works
    sm_set_authentication_requirements(SM_AUTHREQ_SECURE_CONNECTION | SM_AUTHREQ_BONDING);
    sm_set_secure_connections_only_mode(true);
    att_server_init(profile_data, att_read_cb, att_write_cb);

    build_adv_data();
    s_hci_cb.callback = &hci_handler;
    hci_add_event_handler(&s_hci_cb);
    att_server_register_packet_handler(hci_handler);
    s_sm_cb.callback = &sm_handler;
    sm_add_event_handler(&s_sm_cb);
    s_l2cap_cb.callback = &l2cap_handler;
    l2cap_add_event_handler(&s_l2cap_cb);

    btstack_run_loop_set_timer_handler(&s_timer, timer_handler);
    btstack_run_loop_set_timer(&s_timer, PL_BLE_TICK_MS);
    btstack_run_loop_add_timer(&s_timer);
}
