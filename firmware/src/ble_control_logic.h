// Pico Link firmware -- bead pico-link-l838.3: the pure logic of the BLE control
// transport (design .planning/design/2026-12-15-ble-control.md sections 2, 5, 6).
// No SDK, no BTstack: host-tested by tests/test_ble_control_logic.c.
//
//  1. Frame format (ble_proto 1): request fragments reassembled by pl_ble_rx_feed,
//     response fragments produced by pl_ble_tx_*. One request in flight; a FIRST
//     fragment cancels whatever came before.
//  2. The `hello` characteristic's 8 bytes.
//  3. The security gate: a write is accepted only on an encrypted AND bonded link
//     (or the temporary PL_BLE_DEV_OPEN flag). Bonding policy itself is section 6
//     below (l838.4): the allow window, the pairing decision, the link watchdog.
//  4. The advertising decision.
//  5. The connection-parameter plan: ask for a slow link right after connect, and
//     fall back from the L2CAP update to the LL update if the phone ignores it.
//     Soak round 2 (l838.2): 45 ms interval connected starves LDAC (resync drops),
//     375 ms / latency 4 / timeout 6 s passes.
#ifndef PICO_LINK_BLE_CONTROL_LOGIC_H
#define PICO_LINK_BLE_CONTROL_LOGIC_H

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#include "cfg_router_logic.h" // pl_cfg_dir_t

#define PL_BLE_PROTO 1
#define PL_BLE_PHONE_MAX 4

// One LE Data Length PDU: 251 - 4 (L2CAP) - 3 (ATT).
#define PL_BLE_MAX_FRAG 244
#define PL_BLE_MIN_FRAG 20 // ATT_MTU 23 - 3

#define PL_BLE_REQ_HDR_LEN 8  // first request fragment's header
#define PL_BLE_RESP_HDR_LEN 5 // first response fragment's header
#define PL_BLE_CONT_HDR_LEN 2 // flags + tag on every later fragment, both ways

#define PL_BLE_F_FIRST 0x01u
#define PL_BLE_F_LAST 0x02u

typedef enum {
    PL_BLE_ST_OK = 0,
    PL_BLE_ST_STALL = 1,    // what USB would stall on
    PL_BLE_ST_BUSY = 2,     // mailbox held, retry
    PL_BLE_ST_USB_ONLY = 3, // refused over BLE by policy
    PL_BLE_ST_BAD_FRAME = 4,
    PL_BLE_ST_REFUSED = 5,  // refused for now by device state (op 27 guard); retry later
} pl_ble_status_t;

// An OUT reassembly that has seen no fragment for this long is dropped. Must stay
// below PL_MBX_CLAIM_TIMEOUT_US (5 s): after that the router lets USB take the
// mailbox over, and a late BLE fragment must never write into it.
#define PL_BLE_RX_TIMEOUT_US 4000000ull
// ... and the TOTAL time from the first fragment is bounded too: the claim
// timeout counts from claim_us, so a phone trickling a fragment every 3 s would
// pass the per-fragment check while the router had long since given the mailbox
// away (bead pico-link-l838.11, I2).
#define PL_BLE_RX_TOTAL_US 4500000ull
// A response that could not be fully notified in this long is dropped (the host
// has given up; its next request supersedes it anyway).
#define PL_BLE_TX_TIMEOUT_US 10000000ull

// --- 1. receive ---------------------------------------------------------------

typedef struct {
    bool active; // an OUT request has started and is not complete
    uint8_t tag;
    uint8_t request;
    uint16_t length; // total OUT payload bytes announced
    uint16_t got;    // bytes accepted so far
    uint64_t last_us;
    uint64_t first_us; // when the FIRST fragment arrived (total-time bound)
} pl_ble_rx_t;

typedef enum {
    PL_BLE_RX_ERROR = 0, // answer `status`, drop any claim (abort_claim)
    PL_BLE_RX_START,     // new request: route it, then copy `data` (OUT) at data_off
    PL_BLE_RX_MORE,      // OUT continuation: copy `data` at data_off
} pl_ble_rx_kind_t;

typedef struct {
    pl_ble_rx_kind_t kind;
    pl_ble_status_t status; // ERROR only
    bool abort_claim;       // an unfinished request existed: its mailbox claim must go
    uint8_t tag;
    uint8_t request;
    pl_cfg_dir_t dir;
    uint16_t wValue;
    uint16_t length; // OUT: total payload; IN: max reply bytes
    const uint8_t *data;
    uint16_t data_len;
    uint16_t data_off;
    bool last; // this fragment completes the request
} pl_ble_rx_step_t;

static inline void pl_ble_rx_reset(pl_ble_rx_t *rx) {
    memset(rx, 0, sizeof(*rx));
}

static inline pl_ble_rx_step_t pl_ble_rx_error(pl_ble_rx_t *rx, pl_ble_status_t st, uint8_t tag) {
    pl_ble_rx_step_t s;
    memset(&s, 0, sizeof(s));
    s.kind = PL_BLE_RX_ERROR;
    s.status = st;
    s.tag = tag;
    s.abort_claim = rx->active;
    pl_ble_rx_reset(rx);
    return s;
}

static inline uint16_t pl_ble_le16(const uint8_t *p) {
    return (uint16_t)(p[0] | ((uint16_t)p[1] << 8));
}

// Feed one written fragment. The caller routes START and copies data; for an OUT
// whose router claim was lost it calls pl_ble_rx_reset(). rx->active means "an OUT
// payload is still being collected".
static inline pl_ble_rx_step_t pl_ble_rx_feed(pl_ble_rx_t *rx, const uint8_t *f, uint16_t n, uint64_t now_us) {
    if (n < 2) {
        return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, 0);
    }
    uint8_t flags = f[0];
    uint8_t tag = f[1];
    bool first = (flags & PL_BLE_F_FIRST) != 0;
    bool last = (flags & PL_BLE_F_LAST) != 0;
    if ((flags & ~(PL_BLE_F_FIRST | PL_BLE_F_LAST)) != 0) {
        return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, tag);
    }

    if (first) {
        bool had = rx->active;
        if (n < PL_BLE_REQ_HDR_LEN) {
            return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, tag);
        }
        pl_ble_rx_step_t s;
        memset(&s, 0, sizeof(s));
        s.kind = PL_BLE_RX_START;
        s.abort_claim = had;
        s.tag = tag;
        s.request = f[2];
        if (f[3] > 1) {
            return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, tag);
        }
        s.dir = f[3] == 1 ? PL_CFG_DIR_IN : PL_CFG_DIR_OUT;
        s.wValue = pl_ble_le16(&f[4]);
        s.length = pl_ble_le16(&f[6]);
        s.data = f + PL_BLE_REQ_HDR_LEN;
        s.data_len = (uint16_t)(n - PL_BLE_REQ_HDR_LEN);
        s.data_off = 0;
        s.last = last;
        if (s.dir == PL_CFG_DIR_IN) {
            // An IN request is one fragment and carries no payload.
            if (!last || s.data_len != 0) {
                return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, tag);
            }
            pl_ble_rx_reset(rx);
            s.abort_claim = had;
            return s;
        }
        // OUT: the first fragment's payload must not exceed the announced total,
        // and a LAST fragment must complete it exactly.
        if (s.data_len > s.length || (last && s.data_len != s.length) || (!last && s.data_len == s.length)) {
            return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, tag);
        }
        rx->active = !last;
        rx->tag = tag;
        rx->request = s.request;
        rx->length = s.length;
        rx->got = s.data_len;
        rx->last_us = now_us;
        rx->first_us = now_us;
        return s;
    }

    // Continuation.
    if (!rx->active || tag != rx->tag) {
        return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, tag);
    }
    if (now_us >= rx->last_us && now_us - rx->last_us > PL_BLE_RX_TIMEOUT_US) {
        return pl_ble_rx_error(rx, PL_BLE_ST_BUSY, tag);
    }
    if (now_us >= rx->first_us && now_us - rx->first_us > PL_BLE_RX_TOTAL_US) {
        return pl_ble_rx_error(rx, PL_BLE_ST_BUSY, tag);
    }
    uint16_t dl = (uint16_t)(n - PL_BLE_CONT_HDR_LEN);
    if (dl == 0 || (uint32_t)rx->got + dl > rx->length || (last != ((uint32_t)rx->got + dl == rx->length))) {
        return pl_ble_rx_error(rx, PL_BLE_ST_BAD_FRAME, tag);
    }
    pl_ble_rx_step_t s;
    memset(&s, 0, sizeof(s));
    s.kind = PL_BLE_RX_MORE;
    s.tag = tag;
    s.request = rx->request;
    s.dir = PL_CFG_DIR_OUT;
    s.length = rx->length;
    s.data = f + PL_BLE_CONT_HDR_LEN;
    s.data_len = dl;
    s.data_off = rx->got;
    s.last = last;
    rx->got = (uint16_t)(rx->got + dl);
    rx->last_us = now_us;
    if (last) {
        rx->active = false;
    }
    return s;
}

// --- 2. transmit ----------------------------------------------------------------

typedef struct {
    bool active;
    bool started; // first fragment built
    uint8_t tag;
    uint8_t status;
    const uint8_t *payload;
    uint16_t total;
    uint16_t sent;
    uint16_t pending; // payload bytes of the fragment built but not yet acked
    uint64_t since_us;
} pl_ble_tx_t;

static inline void pl_ble_tx_cancel(pl_ble_tx_t *tx) {
    memset(tx, 0, sizeof(*tx));
}

// `payload` must stay valid until the response is done or cancelled.
static inline void pl_ble_tx_start(
    pl_ble_tx_t *tx, uint8_t tag, pl_ble_status_t status, const uint8_t *payload, uint16_t len, uint64_t now_us
) {
    tx->active = true;
    tx->started = false;
    tx->tag = tag;
    tx->status = (uint8_t)status;
    tx->payload = payload;
    tx->total = len;
    tx->sent = 0;
    tx->pending = 0;
    tx->since_us = now_us;
}

// Build the next fragment into `out` (capacity >= max_frag) without consuming it;
// returns its length, 0 if nothing is left. Call pl_ble_tx_ack() once it was sent
// (a failed send simply builds the same fragment again).
static inline uint16_t pl_ble_tx_build(pl_ble_tx_t *tx, uint8_t *out, uint16_t max_frag) {
    if (!tx->active) {
        return 0;
    }
    uint16_t hdr = tx->started ? PL_BLE_CONT_HDR_LEN : PL_BLE_RESP_HDR_LEN;
    if (max_frag < (uint16_t)(PL_BLE_RESP_HDR_LEN + 1)) {
        return 0;
    }
    uint16_t room = (uint16_t)(max_frag - hdr);
    uint16_t left = (uint16_t)(tx->total - tx->sent);
    uint16_t n = left < room ? left : room;
    bool last = (n == left);
    out[0] = (uint8_t)((tx->started ? 0 : PL_BLE_F_FIRST) | (last ? PL_BLE_F_LAST : 0));
    out[1] = tx->tag;
    if (!tx->started) {
        out[2] = tx->status;
        out[3] = (uint8_t)(tx->total & 0xFFu);
        out[4] = (uint8_t)(tx->total >> 8);
    }
    if (n > 0) {
        memcpy(out + hdr, tx->payload + tx->sent, n);
    }
    tx->pending = n;
    return (uint16_t)(hdr + n);
}

// Returns true when the whole response has now been sent.
static inline bool pl_ble_tx_ack(pl_ble_tx_t *tx) {
    tx->started = true;
    tx->sent = (uint16_t)(tx->sent + tx->pending);
    tx->pending = 0;
    if (tx->sent >= tx->total) {
        tx->active = false;
        return true;
    }
    return false;
}

static inline bool pl_ble_tx_expired(const pl_ble_tx_t *tx, uint64_t now_us) {
    return tx->active && now_us >= tx->since_us && now_us - tx->since_us > PL_BLE_TX_TIMEOUT_US;
}

// --- 3. hello and the security gate ---------------------------------------------

#define PL_BLE_HELLO_LEN 8
#define PL_BLE_HELLO_BONDED (1u << 0)      // this link is encrypted and bonded
#define PL_BLE_HELLO_WINDOW_OPEN (1u << 1) // a phone may be added now (l838.4)
#define PL_BLE_HELLO_SLOTS_FULL (1u << 2)  // PL_BLE_PHONE_MAX phones are bonded

static inline uint16_t pl_ble_max_frag(uint16_t att_mtu) {
    if (att_mtu < 23) {
        return PL_BLE_MIN_FRAG;
    }
    uint16_t m = (uint16_t)(att_mtu - 3);
    return m > PL_BLE_MAX_FRAG ? PL_BLE_MAX_FRAG : m;
}

// byte 0 ble_proto, 1-2 max_frag, 3 state bits, 4-5 current connection interval in
// 1.25 ms units (0 = unknown), 6 peripheral latency, 7 reserved. Bytes 4-6 let the
// web pace its polling on a slow link (design extension, l838.3).
static inline void pl_ble_hello_encode(
    uint8_t out[PL_BLE_HELLO_LEN], uint16_t att_mtu, uint8_t state, uint16_t interval_units, uint8_t latency
) {
    uint16_t mf = pl_ble_max_frag(att_mtu);
    out[0] = PL_BLE_PROTO;
    out[1] = (uint8_t)(mf & 0xFFu);
    out[2] = (uint8_t)(mf >> 8);
    out[3] = state;
    out[4] = (uint8_t)(interval_units & 0xFFu);
    out[5] = (uint8_t)(interval_units >> 8);
    out[6] = latency;
    out[7] = 0;
}

// May this link use rpc_in / rpc_out? Encrypted (security level >= 2) AND bonded,
// or the temporary dev flag. A link that is merely encrypted (an unbonded Just
// Works session) is NOT enough: bonding is what the l838.4 window controls.
static inline bool pl_ble_link_authorised(bool encrypted, bool bonded, bool dev_open) {
    return dev_open || (encrypted && bonded);
}

// --- 4. advertising ---------------------------------------------------------------

typedef enum {
    PL_BLE_ADV_OFF = 0,
    PL_BLE_ADV_FAST, // 100 ms: a window is open
    PL_BLE_ADV_SLOW, // 1.28 s: bonded phones only
} pl_ble_adv_t;

#define PL_BLE_ADV_FAST_UNITS 0x00A0u // 100 ms in 0.625 ms units
#define PL_BLE_ADV_SLOW_UNITS 0x0800u // 1.28 s

// Design section 6: advertise only when someone could use it, one phone at a time,
// and never while a GAP inquiry runs or is wanted (the media hold already starves
// the controller then).
static inline pl_ble_adv_t pl_ble_adv_decide(uint8_t bonded_count, bool window_open, bool connected, bool inquiry) {
    if (connected || inquiry) {
        return PL_BLE_ADV_OFF;
    }
    if (window_open) {
        return PL_BLE_ADV_FAST;
    }
    if (bonded_count > 0) {
        return PL_BLE_ADV_SLOW;
    }
    return PL_BLE_ADV_OFF;
}

// Service UUID 642d021e-28db-47d5-a828-64fbf702ca54 as it goes in advertising data
// (little-endian). The .gatt file carries the same UUID in text form; the host test
// pins the two against each other.
#define PL_BLE_SERVICE_UUID_LE \
    { 0x54, 0xca, 0x02, 0xf7, 0xfb, 0x64, 0x28, 0xa8, 0xd5, 0x47, 0xdb, 0x28, 0x1e, 0x02, 0x2d, 0x64 }

// --- 5. connection parameters -----------------------------------------------------

// 1.25 ms units. Soak round 2: the link that passed was 300 units (375 ms), latency
// 4, timeout 600 (6 s). Ask for a 240..300 range so a central that rounds down still
// lands in the slow regime; the phone decides.
#define PL_BLE_PARAM_ITV_MIN 240u
#define PL_BLE_PARAM_ITV_MAX 300u
#define PL_BLE_PARAM_LATENCY 4u
#define PL_BLE_PARAM_TIMEOUT 600u
// An interval at or above this counts as "slow enough" (soak: 36 failed, 300 passed).
#define PL_BLE_SLOW_ITV_UNITS 160u

// Fall back from the L2CAP request to the LL update after this long without a slow
// link; stop trying after the second.
#define PL_BLE_PARAM_LL_AFTER_US 3000000ull
#define PL_BLE_PARAM_GIVEUP_US 10000000ull

typedef enum {
    PL_BLE_PARAMS_IDLE = 0, // no link
    PL_BLE_PARAMS_NEED_L2CAP,
    PL_BLE_PARAMS_WAIT_L2CAP,
    PL_BLE_PARAMS_WAIT_LL,
    PL_BLE_PARAMS_SLOW, // negotiated a slow link (or the phone chose one)
    PL_BLE_PARAMS_GAVE_UP,
} pl_ble_params_state_t;

typedef enum {
    PL_BLE_PARAMS_NONE = 0,
    PL_BLE_PARAMS_SEND_L2CAP,
    PL_BLE_PARAMS_SEND_LL,
} pl_ble_params_action_t;

typedef struct {
    pl_ble_params_state_t state;
    uint64_t t0_us; // connect time
} pl_ble_params_t;

static inline void pl_ble_params_on_connect(pl_ble_params_t *p, uint64_t now_us) {
    p->state = PL_BLE_PARAMS_NEED_L2CAP;
    p->t0_us = now_us;
}

static inline void pl_ble_params_on_disconnect(pl_ble_params_t *p) {
    p->state = PL_BLE_PARAMS_IDLE;
}

// The controller's connection interval changed (connect or update complete).
static inline void pl_ble_params_on_interval(pl_ble_params_t *p, uint16_t interval_units) {
    if (p->state == PL_BLE_PARAMS_IDLE) {
        return;
    }
    if (interval_units >= PL_BLE_SLOW_ITV_UNITS) {
        p->state = PL_BLE_PARAMS_SLOW;
    } else if (p->state == PL_BLE_PARAMS_SLOW) {
        p->state = PL_BLE_PARAMS_NEED_L2CAP; // the phone sped the link up again
        p->t0_us = 0;                        // re-ask at once, then the same ladder
    }
}

// The central answered the L2CAP request: refused skips straight to the LL update.
static inline void pl_ble_params_on_l2cap_result(pl_ble_params_t *p, bool accepted) {
    if (p->state == PL_BLE_PARAMS_WAIT_L2CAP && !accepted) {
        p->state = PL_BLE_PARAMS_WAIT_LL;
        p->t0_us = 0; // sentinel: send the LL update on the next tick
    }
}

static inline pl_ble_params_action_t pl_ble_params_tick(pl_ble_params_t *p, uint64_t now_us) {
    switch (p->state) {
    case PL_BLE_PARAMS_NEED_L2CAP:
        p->state = PL_BLE_PARAMS_WAIT_L2CAP;
        p->t0_us = now_us;
        return PL_BLE_PARAMS_SEND_L2CAP;
    case PL_BLE_PARAMS_WAIT_L2CAP:
        if (now_us >= p->t0_us && now_us - p->t0_us > PL_BLE_PARAM_LL_AFTER_US) {
            p->state = PL_BLE_PARAMS_WAIT_LL;
            p->t0_us = now_us;
            return PL_BLE_PARAMS_SEND_LL;
        }
        return PL_BLE_PARAMS_NONE;
    case PL_BLE_PARAMS_WAIT_LL:
        if (p->t0_us == 0) { // entered via an explicit refusal
            p->t0_us = now_us;
            return PL_BLE_PARAMS_SEND_LL;
        }
        if (now_us >= p->t0_us && now_us - p->t0_us > PL_BLE_PARAM_GIVEUP_US - PL_BLE_PARAM_LL_AFTER_US) {
            p->state = PL_BLE_PARAMS_GAVE_UP;
        }
        return PL_BLE_PARAMS_NONE;
    default:
        return PL_BLE_PARAMS_NONE;
    }
}

// --- 6. authorisation window and link watchdog (bead pico-link-l838.4) --------------
//
// Design section 5: new bonds are accepted only while a 60 s "Allow a phone" window
// is open, at most PL_BLE_PHONE_MAX phones, and the window closes after the first
// bond. l838.3 review (I1): no link may sit in the radio unauthorised, so a link
// that is not encrypted AND bonded within a few seconds is dropped, a declined
// pairing drops it at once, and a bonded phone that goes silent is dropped too.

#define PL_BLE_WINDOW_US 60000000ull
// An unauthorised link is dropped after this long ...
#define PL_BLE_UNAUTH_LIMIT_US 10000000ull
// ... unless a pairing is in progress: the phone's own "Pair" prompt is a human
// in the loop, so that gets longer.
#define PL_BLE_PAIRING_LIMIT_US 30000000ull
// A bonded, authorised phone that sends no request for this long is dropped (the
// web polls at 5 Hz; a page that is open but not polling is gone).
#define PL_BLE_IDLE_LIMIT_US 90000000ull

typedef struct {
    bool open;
    uint64_t deadline_us;
} pl_ble_window_t;

static inline void pl_ble_window_open(pl_ble_window_t *w, uint64_t now_us) {
    w->open = true;
    w->deadline_us = now_us + PL_BLE_WINDOW_US;
}

static inline void pl_ble_window_close(pl_ble_window_t *w) {
    w->open = false;
    w->deadline_us = 0;
}

// Returns true when this call closed the window because it ran out.
static inline bool pl_ble_window_tick(pl_ble_window_t *w, uint64_t now_us) {
    if (w->open && now_us >= w->deadline_us) {
        pl_ble_window_close(w);
        return true;
    }
    return false;
}

// "Allow a phone" is refused with every slot taken: no silent eviction.
static inline bool pl_ble_can_open_window(uint8_t bonded_count) {
    return bonded_count < PL_BLE_PHONE_MAX;
}

typedef enum {
    PL_BLE_PAIR_ACCEPT = 0,
    PL_BLE_PAIR_DECLINE_CLOSED, // no window open
    PL_BLE_PAIR_DECLINE_FULL,   // window open but every slot taken
    PL_BLE_PAIR_DECLINE_OTHER_LINK, // request is for a refused second link, not the live one
} pl_ble_pair_decision_t;

// The Just Works request: bond only inside the window and only into a free slot.
static inline pl_ble_pair_decision_t pl_ble_pair_decide(bool window_open, uint8_t bonded_count) {
    if (!window_open) {
        return PL_BLE_PAIR_DECLINE_CLOSED;
    }
    return bonded_count < PL_BLE_PHONE_MAX ? PL_BLE_PAIR_ACCEPT : PL_BLE_PAIR_DECLINE_FULL;
}

// Same, but only the live link (s_con) may ever pair: a refused second link that is
// still up for a moment must not be confirmed while the window is open.
static inline pl_ble_pair_decision_t pl_ble_pair_decide_link(bool is_live_link, bool window_open, uint8_t bonded_count) {
    return is_live_link ? pl_ble_pair_decide(window_open, bonded_count) : PL_BLE_PAIR_DECLINE_OTHER_LINK;
}

// Whether to send an SMP Security Request when a link comes up. Android's Chrome
// does not start pairing itself until a protected ATT access, which its Web
// Bluetooth flow may never make, so while the allow window is open and a phone
// slot is free the dongle asks. A closed window or full slots never asks, so an
// unknown phone is not prompted.
static inline bool pl_ble_should_request_pairing(bool window_open, uint8_t bonded_count) {
    return window_open && bonded_count < PL_BLE_PHONE_MAX;
}

// An MTU exchange result applies only to the live link.
static inline bool pl_ble_mtu_applies(bool is_live_link) {
    return is_live_link;
}

typedef enum {
    PL_BLE_LINK_KEEP = 0,
    PL_BLE_LINK_DROP_UNAUTH,
    PL_BLE_LINK_DROP_IDLE,
} pl_ble_link_verdict_t;

// `unauth_since_us`: connect time, or the pairing start if later. `last_active_us`:
// connect time, or the last request. Only one clock is consulted, by authorisation.
static inline pl_ble_link_verdict_t pl_ble_link_verdict(
    bool authorised, bool pairing, uint64_t unauth_since_us, uint64_t last_active_us, uint64_t now_us
) {
    if (!authorised) {
        uint64_t limit = pairing ? PL_BLE_PAIRING_LIMIT_US : PL_BLE_UNAUTH_LIMIT_US;
        return (now_us >= unauth_since_us && now_us - unauth_since_us > limit) ? PL_BLE_LINK_DROP_UNAUTH : PL_BLE_LINK_KEEP;
    }
    return (now_us >= last_active_us && now_us - last_active_us > PL_BLE_IDLE_LIMIT_US) ? PL_BLE_LINK_DROP_IDLE
                                                                                      : PL_BLE_LINK_KEEP;
}

// A second LE connection while one is up is refused, never allowed to overwrite
// the first one's state.
static inline bool pl_ble_accept_connection(bool have_connection) {
    return !have_connection;
}

#endif // PICO_LINK_BLE_CONTROL_LOGIC_H
