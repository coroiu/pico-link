// Pico Link firmware -- bead pico-link-l838.3: BLE control transport shell. See
// ble_control.h and ble_control_logic.h; design
// .planning/design/2026-12-15-ble-control.md.
//
// Everything below runs in BTstack's context (ATT callbacks, HCI/SM/L2CAP event
// handlers and one run-loop timer are all serialised), so the state here needs no
// lock. The router (cfg_router.c) is the only thing shared with other contexts.
#include "ble_control.h"

#include <string.h>

#include "hardware/sync.h"
#include "pico/time.h"

#include "btstack.h"
#include "ble/le_device_db_tlv.h"
#include "btstack_tlv.h"

#include "ble_control_db.h"
#include "ble_control_logic.h"
#include "a2dp.h"
#include "bt.h"
#include "board.h"
#include "cfg_router.h"
#include "fault.h"
#include "persist.h"
#include "usb_pump.h"

// Debug-only dev switch (CMake PL_BLE_DEV_OPEN, needs PL_DEBUG_REMOTE): treat every
// link as authorised and confirm every Just Works pairing, window or not. NEVER in
// a release build. Without it the bond policy below (bead pico-link-l838.4) is the
// only way in.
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

// Bead pico-link-l838.4: the allow window, the pairing in progress, the link
// watchdog clocks and the requests the thread-context superloop leaves for the
// BTstack context (consumed in timer_handler).
static pl_ble_window_t s_window;
static bool s_pairing;
// Bead l838.22.11: BTstack stores the SC Just Works bond at pairing complete without
// waiting for sm_just_works_confirm, so the dongle gates in the application.
// s_link_unapproved: a held confirm began for the live link and has not been
// accepted; link_authorised is false meanwhile. s_pair_approved: this pairing was
// approved (window/dev accept or confirm accept). s_unapproved_slot: the le_device_db
// slot the unapproved pairing created (-1 none), cached because the connection is
// gone from SM by the time a disconnect is seen.
static bool s_link_unapproved;
static bool s_pair_approved;
static int s_unapproved_slot = -1;
static int s_bonded_at_pair_start;
static bool s_revoked; // the connected phone's bond was forgotten: link no longer authorised
static uint64_t s_unauth_since_us, s_last_active_us;
static volatile uint8_t s_req_allow;
// Bead pico-link-l838.22.3: the held Just Works confirm (design 2026-12-17).
// Bead pico-link-l838.22.4: s_enabled is the applied "Phone control" setting
// (BTstack context), loaded from PL:S:14 in pl_ble_control_init; s_setting_on is
// the requested value, readable from any context.
static bool s_enabled = true;
static volatile uint8_t s_setting_on = 1;
static volatile uint8_t s_req_enable; // 0 none, 1 = On, 2 = Off
static bool s_off_drop; // Off was applied with a phone linked: drop it
static uint64_t s_off_drop_deadline_us;
static pl_ble_confirm_t s_confirm;
static hci_con_handle_t s_confirm_con = HCI_CON_HANDLE_INVALID;
static pl_ble_cooldown_t s_cooldown;
static pl_ble_confirm_stats_t s_conf_stats = {.abandoned_min_ms = 0xFFFFFFFFu};
static volatile uint32_t s_req_confirm; // pl_ble_confirm_req_pack(); 0 = none
static volatile uint32_t s_req_forget_mask; // bit i = slot i, bit 31 = every phone
static bool s_phones_dirty = true;
static pl_ble_phones_t s_pub;
static volatile uint32_t s_pub_gen;
_Static_assert(PL_BLE_PHONES_MAX == PL_BLE_PHONE_MAX, "ble_control.h and ble_control_logic.h disagree on the phone cap");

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
// Bead pico-link-l838.6.1: does the controller do LE? A CYW43439 always does, so
// those boards start true and nothing changes for them. An ESP32 board starts
// false and learns at HCI_STATE_WORKING (a 1.1.0 BR/EDR-only controller reports
// no LE; BTstack then skips its own LE init). Written in BTstack's context, read
// from thread context (GET_INFO, the phones snapshot).
static volatile bool s_le_ok = PL_BOARD_HAS_CYW43 != 0;
static uint32_t s_dropped_tx, s_requests;
#ifdef PL_DEBUG_REMOTE
// BLEPRM / BLESTAT (bead pico-link-br0j.1). The debug-remote poll runs in thread
// context; BTstack's context consumes the requests in timer_handler.
static pl_ble_rtt_t s_rtt;
static uint64_t s_req_start_us; // arrival of the request being answered; 0 = none
static pl_ble_conn_params_t s_dbg_ovr;
static volatile uint8_t s_dbg_ovr_req; // 0 none, 1 set s_dbg_ovr, 2 clear
static volatile uint8_t s_dbg_stat_req;
static volatile uint8_t s_dbg_bonds_req;
#endif

bool pl_ble_control_le_ok(void) {
    return s_le_ok;
}

bool pl_ble_control_connected(void) {
    return s_con != HCI_CON_HANDLE_INVALID;
}

static uint64_t now_us(void) {
    return time_us_64();
}

static bool link_authorised(hci_con_handle_t con) {
    if (con != s_con || s_revoked) {
        return false;
    }
    // gap_security_level() reads the classic-link auth flags, which an LE link never
    // sets, so it is LEVEL_0 on every LE connection. gap_encryption_key_size()
    // consults the SM connection on LE and is non-zero exactly when it is encrypted.
    bool enc = gap_encryption_key_size(con) != 0;
    return pl_ble_link_authorised(enc, gap_bonded(con), PL_BLE_DEV_OPEN != 0, s_link_unapproved);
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
    return s_window.open || PL_BLE_DEV_OPEN != 0;
}

// --- phones: bonds, window, published snapshot ------------------------------------

static bool slot_used(int i, uint8_t id_tail[2]) {
    int addr_type = BD_ADDR_TYPE_UNKNOWN;
    bd_addr_t addr;
    le_device_db_info(i, &addr_type, addr, NULL);
    if (addr_type == BD_ADDR_TYPE_UNKNOWN) {
        return false;
    }
    if (id_tail != NULL) {
        id_tail[0] = addr[4];
        id_tail[1] = addr[5];
    }
    return true;
}

// Rebuild the snapshot from the bond DB and publish it if it changed. BTstack
// context only; the thread-context reader copies under save_and_disable_interrupts.
static void publish_phones(void) {
    s_phones_dirty = false;
    pl_ble_phones_t now;
    memset(&now, 0, sizeof(now));
    now.window_open = s_window.open;
    now.confirm_gen = pl_ble_confirm_gen(&s_confirm);
    int con_slot = s_con != HCI_CON_HANDLE_INVALID && !s_revoked ? sm_le_device_index(s_con) : -1;
    int max = le_device_db_max_count();
    for (int i = 0; i < max && now.count < PL_BLE_PHONES_MAX; i++) {
        uint8_t tail[2];
        if (slot_used(i, tail)) {
            pl_ble_phone_t *p = &now.phones[now.count++];
            p->slot = (uint8_t)i;
            p->flags = (i == con_slot) ? 1u : 0u;
            p->id_tail[0] = tail[0];
            p->id_tail[1] = tail[1];
        }
    }
    uint32_t irq = save_and_disable_interrupts();
    if (s_pub_gen == 0 || memcmp(&now, &s_pub, sizeof(now)) != 0) {
        s_pub = now;
        s_pub_gen++;
    }
    restore_interrupts(irq);
}

uint32_t pl_ble_control_phones(pl_ble_phones_t *out) {
    if (!s_le_ok) {
        memset(out, 0, sizeof(*out));
        return 0; // no LE: nothing published, so core never learns of BLE control
    }
    uint32_t irq = save_and_disable_interrupts();
    *out = s_pub;
    uint32_t gen = s_pub_gen;
    restore_interrupts(irq);
    return gen;
}

void pl_ble_control_set_enabled(bool on) {
    __atomic_store_n(&s_setting_on, on ? 1 : 0, __ATOMIC_RELEASE);
    __atomic_store_n(&s_req_enable, on ? 1 : 2, __ATOMIC_RELEASE);
}

bool pl_ble_control_enabled(void) {
    return __atomic_load_n(&s_setting_on, __ATOMIC_ACQUIRE) != 0;
}

bool pl_ble_control_confirm_pending(void) {
    uint32_t irq = save_and_disable_interrupts();
    bool pending = s_pub.confirm_gen != 0;
    restore_interrupts(irq);
    return pending;
}

void pl_ble_control_request_allow(void) {
    __atomic_store_n(&s_req_allow, 1, __ATOMIC_RELEASE);
}

void pl_ble_control_request_confirm(uint8_t gen, bool accept) {
    __atomic_store_n(&s_req_confirm, pl_ble_confirm_req_pack(gen, accept), __ATOMIC_RELEASE);
}

void pl_ble_control_request_forget(uint8_t slot) {
    uint32_t bit = slot == 0xFFu ? (1u << 31) : (slot < 31 ? (1u << slot) : 0u);
    if (bit != 0) {
        __atomic_fetch_or(&s_req_forget_mask, bit, __ATOMIC_ACQ_REL);
    }
}

// End the pending request (BTstack context). Publishes at once so core sees the
// generation clear without waiting for the 250 ms tick. An accept resets the rate
// limit; every other end is one failure (design 2.2, 4.3).
static void confirm_finish(bool accepted, pl_ble_end_t why, const char *what) {
    if (!s_confirm.active) {
        return;
    }
    uint64_t now = now_us();
    uint32_t ms = pl_ble_elapsed_ms(s_confirm.start_us, now);
    if (accepted) {
        // Approved before any ATT request can be served (same BTstack context).
        s_link_unapproved = false;
        s_pair_approved = true;
        s_unapproved_slot = -1;
        pl_ble_confirm_stats_accept(&s_conf_stats, ms);
        pl_ble_cooldown_reset(&s_cooldown);
    } else {
        pl_ble_confirm_stats_end(&s_conf_stats, why, ms);
        pl_ble_cooldown_fail(&s_cooldown, now);
    }
    pl_log("ble: confirm gen=%u %s after %lu ms (fails=%u%s)\r\n", s_confirm.gen, what, (unsigned long)ms,
           s_cooldown.fails, pl_ble_cooldown_active(&s_cooldown, now) ? ", cooldown" : "");
    pl_ble_confirm_end(&s_confirm);
    s_confirm_con = HCI_CON_HANDLE_INVALID;
    publish_phones();
}

// Remove the bond a never-approved pairing created (bead l838.22.11). Take the slot
// BEFORE any disconnect: after it the connection is gone from SM. The removal is
// one TLV delete (a flash page write, no erase until bank compaction); the
// cooldown bounds how often an attacker can cause it, and the freed slot keeps
// declined attempts from exhausting PL_BLE_PHONE_MAX.
static void drop_unapproved_bond(hci_con_handle_t con) {
    int idx = s_unapproved_slot;
    if (idx < 0 && con != HCI_CON_HANDLE_INVALID) {
        idx = sm_le_device_index(con);
    }
    s_unapproved_slot = -1;
    if (idx >= 0 && slot_used(idx, NULL)) {
        le_device_db_remove(idx);
        pl_log("ble: unapproved bond slot %d removed\r\n", idx);
    }
    publish_phones();
}

// Decline the held confirm and drop the link (ignored, timed out, switched off).
static void confirm_decline(pl_ble_end_t why, const char *what) {
    hci_con_handle_t h = s_confirm_con;
    if (!s_confirm.active) {
        return;
    }
    confirm_finish(false, why, what);
    s_link_unapproved = true; // stays gated until the link is gone
    drop_unapproved_bond(h);
    if (h != HCI_CON_HANDLE_INVALID) {
        sm_bonding_decline(h);
        gap_disconnect(h);
    }
}

static void do_forget(uint32_t mask) {
    if ((mask & (1u << 31)) != 0) {
        confirm_decline(PL_BLE_END_OFF, "ended by forget-all");
    }
    int max = le_device_db_max_count();
    for (int i = 0; i < max; i++) {
        if (!(mask & (1u << 31)) && !(mask & (1u << i))) {
            continue;
        }
        if (!slot_used(i, NULL)) {
            continue;
        }
        if (s_con != HCI_CON_HANDLE_INVALID && sm_le_device_index(s_con) == i) {
            // The connected phone: stop trusting the link first, then drop it.
            s_revoked = true;
            pl_ble_tx_cancel(&s_tx);
            gap_disconnect(s_con);
        }
        le_device_db_remove(i);
        pl_log("ble: phone slot %d forgotten\r\n", i);
    }
    s_phones_dirty = true;
}

static void apply_adv(void) {
    if (!s_working) {
        return;
    }
    bool inquiry = pl_bt_inquiry_active() || pl_bt_scan_wanted();
    pl_ble_adv_t want = pl_ble_adv_decide(s_enabled, window_open(), s_con != HCI_CON_HANDLE_INVALID, inquiry);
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
        bool done = pl_ble_tx_ack(&s_tx);
#ifdef PL_DEBUG_REMOTE
        if (done && s_req_start_us != 0) {
            uint64_t d = now_us() - s_req_start_us;
            pl_ble_rtt_add(&s_rtt, d > 0xFFFFFFFFull ? 0xFFFFFFFFu : (uint32_t)d);
            s_req_start_us = 0;
        }
#else
        (void)done;
#endif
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
    s_last_active_us = now_us();
    pl_ble_rx_step_t s = pl_ble_rx_feed(&s_rx, f, n, s_last_active_us);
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
        (void)pl_cfg_out_refresh(PL_CFG_XPORT_BLE); // progress: keep the router claim alive (br0j.1)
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
#ifdef PL_DEBUG_REMOTE
    s_req_start_us = s_last_active_us;
#endif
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
    uint8_t st = PL_BLE_HELLO_PHONE_INITIATED;
    if (link_authorised(con) && PL_BLE_DEV_OPEN == 0) {
        st |= PL_BLE_HELLO_BONDED;
    }
    if (window_open()) {
        st |= PL_BLE_HELLO_WINDOW_OPEN;
    }
    if (le_device_db_count() >= PL_BLE_PHONE_MAX) {
        st |= PL_BLE_HELLO_SLOTS_FULL;
    }
    if (pl_ble_confirm_ok(s_enabled, (uint8_t)le_device_db_count(), pl_ble_cooldown_active(&s_cooldown, now_us()))) {
        st |= PL_BLE_HELLO_CONFIRM_OK;
    }
    if (con == s_con && s_confirm.active) {
        st |= PL_BLE_HELLO_CONFIRM_PENDING;
    }
#if !PL_BOARD_HAS_DISPLAY
    st |= PL_BLE_HELLO_HEADLESS;
#endif
    if (con == s_con && pl_ble_params_slowed(&s_params)) {
        st |= PL_BLE_HELLO_SLOWED;
    }
    return st;
}

static uint16_t att_read_cb(hci_con_handle_t con, uint16_t handle, uint16_t offset, uint8_t *buf, uint16_t size) {
    if (handle == H_HELLO && con == s_con) {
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
    // btstack's att_server forwards HCI LE Connection Complete to the handler
    // registered with att_server_register_packet_handler (backward-compat) in
    // addition to hci_add_event_handler, so the same event arrives twice. The
    // repeat is the live link, not a second phone: never refuse or disconnect it.
    if (h == s_con) {
        return;
    }
    if (!pl_ble_accept_connection(s_con != HCI_CON_HANDLE_INVALID)) {
        // One phone at a time (design section 6). Never overwrite the live
        // link's state; the intruder's own disconnect event is ignored (handle
        // != s_con).
        pl_log("ble: second connection h=0x%04x refused\r\n", h);
        gap_disconnect(h);
        return;
    }
    s_con = h;
    s_revoked = false;
    s_pairing = false;
    s_link_unapproved = false;
    s_pair_approved = false;
    s_unapproved_slot = -1;
    s_unauth_since_us = s_last_active_us = now_us();
    s_phones_dirty = true;
    s_mtu = 23;
    s_interval = interval;
    s_latency = latency;
    pl_ble_rx_reset(&s_rx);
    pl_ble_tx_cancel(&s_tx);
    s_out_buf = NULL;
    pl_ble_params_on_connect(&s_params, now_us(), interval);
    s_adv_applied = (pl_ble_adv_t)0xFF;
    pl_log("ble: connected h=0x%04x itv=%u lat=%u\r\n", h, interval, latency);
    // Ask the phone to pair: Chrome on Android may never make the protected ATT
    // access that would otherwise start it. Only when a pairing could succeed.
    if (pl_ble_should_request_pairing(
            s_enabled, window_open(), (uint8_t)le_device_db_count(), pl_ble_cooldown_active(&s_cooldown, now_us())
        )) {
        sm_request_pairing(h);
        pl_log("ble: security request sent\r\n");
    }
}

static void on_disconnected(uint8_t reason) {
    pl_log("ble: disconnected reason=0x%02x (requests=%lu dropped_tx=%lu)\r\n", reason, (unsigned long)s_requests,
           (unsigned long)s_dropped_tx);
    if (s_confirm.active) {
        // The risk of the held confirm (proof item 2): the phone went away before any
        // answer. The reason code says whether Android gave up (0x08 timeout, 0x13
        // remote user terminated, 0x16 local host) and the log carries the elapsed time.
        pl_log("ble: confirm abandoned by disconnect reason=0x%02x\r\n", reason);
        confirm_finish(false, PL_BLE_END_ABANDONED, "abandoned (link lost)");
    }
    if (s_link_unapproved) {
        drop_unapproved_bond(HCI_CON_HANDLE_INVALID); // cached slot: SM no longer knows the handle
    }
    s_link_unapproved = false;
    s_pair_approved = false;
    s_unapproved_slot = -1;
    s_con = HCI_CON_HANDLE_INVALID;
    pl_ble_rx_reset(&s_rx);
    pl_ble_tx_cancel(&s_tx);
    s_out_buf = NULL;
    pl_ble_params_on_disconnect(&s_params);
    // Drops this link's unfinished claim and, if no USB page is the present
    // host, reverts previews at once.
    pl_cfg_transport_reset(PL_CFG_XPORT_BLE);
    s_adv_applied = (pl_ble_adv_t)0xFF;
    s_revoked = false;
    s_pairing = false;
    s_phones_dirty = true;
}

static void send_params(pl_ble_params_action_t a) {
    if (s_con == HCI_CON_HANDLE_INVALID) {
        return;
    }
    pl_ble_conn_params_t c = pl_ble_params_current(&s_params);
    if (a == PL_BLE_PARAMS_SEND_L2CAP) {
        gap_request_connection_parameter_update(s_con, c.itv_min, c.itv_max, c.latency, c.timeout);
    } else {
        gap_update_connection_parameters(s_con, c.itv_min, c.itv_max, c.latency, c.timeout);
    }
    pl_log("ble: conn params requested via %s target=%u itv=%u-%u lat=%u to=%u\r\n",
           a == PL_BLE_PARAMS_SEND_L2CAP ? "L2CAP" : "LL", (unsigned)s_params.target, c.itv_min, c.itv_max, c.latency,
           c.timeout);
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
            // LE Supported (Controller), feature bit 38. Not set by the BR/EDR-only
            // pl-ctrl 1.1.0 image: no advertising, no GATT, no phone control.
            s_le_ok = hci_le_supported();
            if (s_le_ok) {
                s_working = true;
                s_phones_dirty = true; // first publish: tells core there is BLE control
                pl_log("ble: stack working\r\n");
            } else {
                s_working = false;
                pl_log("ble: controller has no LE (old ESP32 image?), phone control off\r\n");
            }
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
                bool ours = pl_ble_params_waiting(&s_params);
                pl_ble_params_on_interval(&s_params, s_interval, now_us());
                pl_log("ble: conn update status=0x%02x itv=%u lat=%u to=%u by=%s\r\n",
                       hci_subevent_le_connection_update_complete_get_status(packet), s_interval, s_latency,
                       hci_subevent_le_connection_update_complete_get_supervision_timeout(packet),
                       ours ? "us" : "phone");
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
    case HCI_EVENT_ENCRYPTION_CHANGE:
    case HCI_EVENT_ENCRYPTION_CHANGE_V2:
        s_phones_dirty = true; // the connected flag follows the bond lookup
        break;
    case ATT_EVENT_MTU_EXCHANGE_COMPLETE:
        if (!pl_ble_mtu_applies(att_event_mtu_exchange_complete_get_handle(packet) == s_con)) {
            break; // a refused second link must not overwrite the live link's MTU
        }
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
    case SM_EVENT_PAIRING_STARTED:
        if (sm_event_pairing_started_get_handle(packet) == s_con) {
            s_pairing = true;
            s_pair_approved = false;
            s_unauth_since_us = now_us(); // a human taps "Pair": longer allowance
        }
        break;
    case SM_EVENT_JUST_WORKS_REQUEST: {
        hci_con_handle_t h = sm_event_just_works_request_get_handle(packet);
        int bonded = le_device_db_count();
        // A phone that lost its key re-pairs against a bond we still hold (BTstack resolved
        // its IRK to a slot): it is held like a new phone, not counted twice, and its old
        // bond goes if it is not accepted.
        int known_slot = sm_le_device_index(h);
        pl_ble_pair_decision_t d = pl_ble_pair_decide(
            h == s_con, s_enabled, window_open(), (uint8_t)bonded, pl_ble_cooldown_active(&s_cooldown, now_us()),
            known_slot >= 0
        );
        if (PL_BLE_DEV_OPEN || d == PL_BLE_PAIR_ACCEPT) {
            s_bonded_at_pair_start = bonded;
            s_pair_approved = true;
            s_link_unapproved = false;
            sm_just_works_confirm(h);
            pl_log("ble: pairing accepted (window)\r\n");
        } else if (d == PL_BLE_PAIR_PENDING) {
            // Hold the confirm for a human on the dongle (design 2.1). BTstack does NOT
            // wait for it on an SC responder: the bond is stored at pairing complete,
            // so the link is gated (s_link_unapproved) and the bond removed unless accepted.
            if (s_confirm.active) {
                confirm_finish(false, PL_BLE_END_ABANDONED, "superseded by a new request");
                drop_unapproved_bond(h);
            }
            s_bonded_at_pair_start = bonded;
            s_pair_approved = false;
            s_unapproved_slot = known_slot >= 0 ? known_slot : -1;
            s_link_unapproved = true; // no RPC until the accept (link_authorised)
            s_confirm_con = h;
            uint8_t gen = pl_ble_confirm_begin(&s_confirm, now_us());
            s_cooldown.last_us = s_confirm.start_us;
            s_conf_stats.started++;
            pl_log("ble: confirm pending gen=%u (15 s)\r\n", gen);
            publish_phones();
        } else {
            sm_bonding_decline(h);
            gap_disconnect(h); // a declined pairing ends the link at once
            if (d == PL_BLE_PAIR_DECLINE_COOLDOWN) {
                s_conf_stats.cooldown_declines++;
            }
            pl_log("ble: pairing declined (%s)\r\n", d == PL_BLE_PAIR_DECLINE_FULL         ? "all phone slots taken"
                       : d == PL_BLE_PAIR_DECLINE_OTHER_LINK ? "not the live link"
                       : d == PL_BLE_PAIR_DECLINE_OFF        ? "phone control off"
                                                             : "cooldown");
        }
        break;
    }
    case SM_EVENT_PAIRING_COMPLETE: {
        uint8_t status = sm_event_pairing_complete_get_status(packet);
        hci_con_handle_t h = sm_event_pairing_complete_get_handle(packet);
        pl_log("ble: pairing complete status=%u reason=%u\r\n", status, sm_event_pairing_complete_get_reason(packet));
        if (h == s_con) {
            s_pairing = false;
            s_unauth_since_us = now_us();
        }
        pl_ble_bond_verdict_t bv = pl_ble_pairing_complete_verdict(
            status == ERROR_CODE_SUCCESS, s_pair_approved || PL_BLE_DEV_OPEN != 0, s_window.open, s_confirm.active
        );
        if (h != s_con) {
            // A refused second link: not ours to approve or clean up.
        } else if (bv == PL_BLE_BOND_NONE) {
            if (s_confirm.active) {
                pl_log("ble: confirm abandoned by SMP failure status=%u reason=%u\r\n", status,
                       sm_event_pairing_complete_get_reason(packet));
                confirm_finish(false, PL_BLE_END_ABANDONED, "abandoned (pairing failed)");
            }
            gap_disconnect(h);
        } else if (bv == PL_BLE_BOND_WAIT) {
            s_unapproved_slot = sm_le_device_index(h); // the bond exists; remove it unless accepted
        } else if (bv == PL_BLE_BOND_REMOVE) {
            pl_log("ble: pairing complete without approval: removing bond\r\n");
            s_link_unapproved = true;
            drop_unapproved_bond(h);
            gap_disconnect(h);
        } else {
            // KEEP. The window admits one pairing: close it on any completed pairing, also a
            // re-pair of an already-bonded identity (the db count does not grow then).
            if (s_confirm.active) {
                confirm_finish(true, PL_BLE_END_IGNORED, "approved (window opened during the hold)");
            }
            if (s_window.open) {
                pl_ble_window_close(&s_window);
                pl_log("ble: allow window closed (pairing complete)\r\n");
            }
        }
        s_phones_dirty = true;
        break;
    }
    default:
        break;
    }
}

#ifdef PL_DEBUG_REMOTE
static void debug_stat_confirm(void);
static void debug_stat(void) {
    const pl_ble_params_t *p = &s_params;
    pl_log("ble: stat con=%d itv=%u lat=%u target=%u state=%u slowed=%d streaming=%d air_damage=%d ovr=%d\r\n",
           s_con != HCI_CON_HANDLE_INVALID, s_interval, s_latency, (unsigned)p->target, (unsigned)p->state,
           pl_ble_params_slowed(p), pl_a2dp_streaming(), pl_fault_air_damage(), p->ovr);
    pl_log("ble: stat req l2cap=%lu ll=%lu upd_us=%lu upd_phone=%lu reask=%lu guard_drop=%lu\r\n",
           (unsigned long)p->n_l2cap, (unsigned long)p->n_ll, (unsigned long)p->n_upd_us,
           (unsigned long)p->n_upd_phone, (unsigned long)p->n_reask, (unsigned long)p->n_guard_drop);
    pl_log("ble: stat rtt n=%u p50=%lu us p95=%lu us (requests=%lu dropped_tx=%lu)\r\n", (unsigned)s_rtt.count,
           (unsigned long)pl_ble_rtt_pct(&s_rtt, 50), (unsigned long)pl_ble_rtt_pct(&s_rtt, 95),
           (unsigned long)s_requests, (unsigned long)s_dropped_tx);
    debug_stat_confirm();
}

static void debug_stat_confirm(void) {
    const pl_ble_confirm_stats_t *c = &s_conf_stats;
    pl_log("ble: stat confirm started=%lu accepted=%lu ignored=%lu timeout=%lu abandoned=%lu off=%lu stale=%lu cooldown_declines=%lu\r\n",
           (unsigned long)c->started, (unsigned long)c->accepted, (unsigned long)c->ignored, (unsigned long)c->timeouts,
           (unsigned long)c->abandoned, (unsigned long)c->off, (unsigned long)c->stale_answers,
           (unsigned long)c->cooldown_declines);
    pl_log("ble: stat confirm abandoned_last=%lu ms abandoned_min=%ld ms accepted_last=%lu ms accepted_max=%lu ms fails=%u pending_gen=%u\r\n",
           (unsigned long)c->abandoned_last_ms, c->abandoned_min_ms == 0xFFFFFFFFu ? -1L : (long)c->abandoned_min_ms,
           (unsigned long)c->accepted_last_ms, (unsigned long)c->accepted_max_ms, s_cooldown.fails,
           pl_ble_confirm_gen(&s_confirm));
}

void pl_ble_control_debug_params(uint16_t itv_min, uint16_t itv_max, uint16_t latency, uint16_t timeout) {
    if (itv_min == 0 && itv_max == 0) {
        __atomic_store_n(&s_dbg_ovr_req, 2, __ATOMIC_RELEASE);
        return;
    }
    s_dbg_ovr.itv_min = itv_min;
    s_dbg_ovr.itv_max = itv_max;
    s_dbg_ovr.latency = latency;
    s_dbg_ovr.timeout = timeout;
    __atomic_store_n(&s_dbg_ovr_req, 1, __ATOMIC_RELEASE);
}

void pl_ble_control_debug_stat(void) {
    __atomic_store_n(&s_dbg_stat_req, 1, __ATOMIC_RELEASE);
}

void pl_ble_control_debug_bonds(void) {
    __atomic_store_n(&s_dbg_bonds_req, 1, __ATOMIC_RELEASE);
}

// BLEBONDS: slot index and the first two IRK bytes only; never a full key or address.
static void debug_bonds(void) {
    int max = le_device_db_max_count();
    int n = 0;
    for (int i = 0; i < max; i++) {
        int addr_type = BD_ADDR_TYPE_UNKNOWN;
        bd_addr_t addr;
        sm_key_t irk;
        le_device_db_info(i, &addr_type, addr, irk);
        if (addr_type == BD_ADDR_TYPE_UNKNOWN) {
            continue;
        }
        pl_log("ble: bond slot=%d irk=%02x%02x.. live=%d\r\n", i, irk[0], irk[1],
               s_con != HCI_CON_HANDLE_INVALID && sm_le_device_index(s_con) == i);
        n++;
    }
    pl_log("ble: bonds %d of %d\r\n", n, PL_BLE_PHONE_MAX);
}
#endif

static void timer_handler(btstack_timer_source_t *ts) {
    uint64_t now = now_us();
#ifdef PL_DEBUG_REMOTE
    uint8_t ovr_req = __atomic_exchange_n(&s_dbg_ovr_req, 0, __ATOMIC_ACQ_REL);
    if (ovr_req == 1) {
        pl_ble_params_set_override(&s_params, s_dbg_ovr);
        pl_log("ble: BLEPRM override itv=%u-%u lat=%u to=%u\r\n", s_dbg_ovr.itv_min, s_dbg_ovr.itv_max,
               s_dbg_ovr.latency, s_dbg_ovr.timeout);
    } else if (ovr_req == 2) {
        pl_ble_params_clear_override(&s_params);
        pl_log("ble: BLEPRM override cleared\r\n");
    }
    if (__atomic_exchange_n(&s_dbg_stat_req, 0, __ATOMIC_ACQ_REL) != 0) {
        debug_stat();
    }
    if (__atomic_exchange_n(&s_dbg_bonds_req, 0, __ATOMIC_ACQ_REL) != 0) {
        debug_bonds();
    }
#endif
    if (__atomic_exchange_n(&s_req_allow, 0, __ATOMIC_ACQ_REL) != 0) {
        if (s_working && s_enabled && pl_ble_can_open_window((uint8_t)le_device_db_count())) {
            pl_ble_window_open(&s_window, now);
            pl_ble_cooldown_reset(&s_cooldown); // an op 28 window starts the rate limit over
            s_adv_applied = (pl_ble_adv_t)0xFF;
            s_phones_dirty = true;
            pl_log("ble: allow window open 60 s\r\n");
            if (s_con != HCI_CON_HANDLE_INVALID && !s_pairing && !link_authorised(s_con)) {
                sm_request_pairing(s_con); // a phone already connected before the window opened
                pl_log("ble: security request sent\r\n");
            }
        } else {
            pl_log("ble: allow request refused (%s)\r\n", !s_working ? "stack down" : !s_enabled ? "phone control off" : "slots full");
        }
    }
    uint8_t enable = __atomic_exchange_n(&s_req_enable, 0, __ATOMIC_ACQ_REL);
    // An On request only ever comes from USB or the screen (op 31 On over BLE is refused
    // in cfg_router.c); it cancels a pending Off drop below because s_enabled turns true.
    if (enable == 1 && !s_enabled) {
        s_enabled = true;
        pl_ble_cooldown_reset(&s_cooldown);
        s_adv_applied = (pl_ble_adv_t)0xFF;
        s_phones_dirty = true;
        pl_log("ble: phone control ON\r\n");
    } else if (enable == 2 && s_enabled) {
        // Design 4.6: decline any pending request, close the window, stop advertising
        // (apply_adv sees s_enabled false) and drop the live link. Bonds stay.
        s_enabled = false;
        confirm_decline(PL_BLE_END_OFF, "ended by phone control off");
        pl_ble_window_close(&s_window);
        pl_ble_cooldown_reset(&s_cooldown); // the Off was not a stranger failing
        s_phones_dirty = true;
        if (s_con != HCI_CON_HANDLE_INVALID) {
            s_off_drop = true;
            s_off_drop_deadline_us = now + 1000000ull; // the BLE reply gets 1 s to go out
        }
        pl_log("ble: phone control OFF\r\n");
    }
    if (s_off_drop) {
        if (s_con == HCI_CON_HANDLE_INVALID || s_enabled) {
            s_off_drop = false;
        } else if (!s_tx.active || now >= s_off_drop_deadline_us) {
            s_off_drop = false;
            pl_log("ble: dropping link (phone control off)\r\n");
            gap_disconnect(s_con);
        }
    }
    uint32_t answer = __atomic_exchange_n(&s_req_confirm, 0, __ATOMIC_ACQ_REL);
    if ((answer & PL_BLE_CONFIRM_REQ_VALID) != 0) {
        bool accept = (answer & 0x100u) != 0;
        switch (pl_ble_confirm_answer(&s_confirm, (uint8_t)(answer & 0xFFu), accept)) {
        case PL_BLE_ANSWER_ACCEPT:
            sm_just_works_confirm(s_confirm_con);
            confirm_finish(true, PL_BLE_END_IGNORED, "accepted");
            break;
        case PL_BLE_ANSWER_DECLINE:
            confirm_decline(PL_BLE_END_IGNORED, "ignored");
            break;
        case PL_BLE_ANSWER_STALE:
            s_conf_stats.stale_answers++;
            pl_log("ble: confirm answer gen=%u ignored (pending gen=%u)\r\n", (unsigned)(answer & 0xFFu),
                   pl_ble_confirm_gen(&s_confirm));
            break;
        }
    }
    if (pl_ble_confirm_expired(&s_confirm, now)) {
        confirm_decline(PL_BLE_END_TIMEOUT, "timed out");
    }
    pl_ble_cooldown_tick(&s_cooldown, now);
    uint32_t forget = __atomic_exchange_n(&s_req_forget_mask, 0, __ATOMIC_ACQ_REL);
    if (forget != 0) {
        do_forget(forget);
    }
    if (pl_ble_window_tick(&s_window, now)) {
        pl_log("ble: allow window closed (timeout)\r\n");
        s_phones_dirty = true;
    }
    if (s_con != HCI_CON_HANDLE_INVALID) {
        // I1: nothing may sit in the radio unauthorised or silent.
        pl_ble_link_verdict_t v = pl_ble_link_verdict(
            link_authorised(s_con), s_pairing, s_unauth_since_us, s_last_active_us, now
        );
        if (v != PL_BLE_LINK_KEEP) {
            pl_log("ble: dropping link (%s)\r\n", v == PL_BLE_LINK_DROP_UNAUTH ? "not bonded in time" : "idle");
            gap_disconnect(s_con);
            s_unauth_since_us = s_last_active_us = now; // do not re-issue every tick
        }
    }
    apply_adv();
    if (s_phones_dirty) {
        publish_phones();
    }
    if (s_con != HCI_CON_HANDLE_INVALID) {
        // Hold the slow-interval request until the link is authorised: asking for a
        // 360 ms interval with latency 4 before pairing makes every SMP round trip
        // take seconds (measured: ~13 s from connect to pairing complete).
        if (link_authorised(s_con)) {
            pl_ble_params_action_t a = pl_ble_params_tick(&s_params, now_us(), true, pl_a2dp_streaming());
            if (a == PL_BLE_PARAMS_DROP_LINK) {
                // Design D2: the phone will not hold the slow link while audio streams;
                // protect the audio (the page shows the drop and may reconnect).
                pl_log("ble: dropping link (protecting audio: phone holds itv=%u while streaming)\r\n", s_interval);
                gap_disconnect(s_con);
            } else if (a != PL_BLE_PARAMS_NONE) {
                send_params(a);
            }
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

    // Bead pico-link-l838.22.4: the persisted setting, applied before the first tick
    // (pl_persist_init has run). No record = On.
    {
        uint8_t on = 1;
        (void)pl_persist_boot_phone_control(&on);
        s_enabled = on != 0;
        s_setting_on = s_enabled ? 1 : 0;
    }

    sm_init();
    publish_phones(); // the first snapshot also tells core there is BLE control (held back while !s_le_ok)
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
