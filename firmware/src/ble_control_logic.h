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
// ... and the TOTAL time from the first fragment is a hard cap against a phone
// that trickles forever. It is progress-based since br0j.1: every accepted fragment
// refreshes the router's claim clock (pl_cfg_out_refresh), so the claim cannot be
// taken over mid-fill and the total no longer has to sit under 5 s. A write-with-
// response costs one connection round trip (up to ~1 s at the audio interval), so
// a ~1.4 KB OUT needs several seconds; 30 s covers the largest web request with
// margin and still bounds a stuck phone (the per-fragment bound above is the
// real liveness check).
#define PL_BLE_RX_TOTAL_US 30000000ull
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
#define PL_BLE_HELLO_SLOWED (1u << 3)      // link held at the audio interval (br0j)
// l838.22.3 (phone-initiated pairing, design 2026-12-17 4.5):
#define PL_BLE_HELLO_CONFIRM_OK (1u << 4)      // a new phone can pair now with a confirm on the dongle
#define PL_BLE_HELLO_CONFIRM_PENDING (1u << 5) // this link is waiting for the confirm
#define PL_BLE_HELLO_HEADLESS (1u << 6)        // the confirm is "press the button" (else the screen)
#define PL_BLE_HELLO_PHONE_INITIATED (1u << 7) // firmware with phone-initiated pairing: always set, so a clear confirm_ok means cooldown, not old firmware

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
//
// Bead l838.22.11: BTstack does not hold an SC Just Works pairing for the dongle's
// confirm (the bond is stored at SMP completion), so `unapproved` gates the link
// in the application: true from the moment a held confirm begins until it is
// accepted (or the link ends). An unapproved link is never authorised, however
// encrypted and bonded it looks.
static inline bool pl_ble_link_authorised(bool encrypted, bool bonded, bool dev_open, bool unapproved) {
    return dev_open || (encrypted && bonded && !unapproved);
}

// --- 4. advertising ---------------------------------------------------------------

typedef enum {
    PL_BLE_ADV_OFF = 0,
    PL_BLE_ADV_FAST, // 100 ms: a window is open
    PL_BLE_ADV_SLOW, // 1.28 s: Phone control on, no window
} pl_ble_adv_t;

#define PL_BLE_ADV_FAST_UNITS 0x00A0u // 100 ms in 0.625 ms units
#define PL_BLE_ADV_SLOW_UNITS 0x0800u // 1.28 s

// Phone-initiated pairing (l838.22.3, design 2026-12-17 4.1): advertise whenever
// Phone control is on, even with nobody bonded (a new phone pairs from the phone).
// FAST only while the pre-approval window (host op 28) is open. One phone at a time,
// and never while a GAP inquiry runs or is wanted (the media hold already starves
// the controller then). The bond count no longer matters.
static inline pl_ble_adv_t pl_ble_adv_decide(bool enabled, bool window_open, bool connected, bool inquiry) {
    if (!enabled || connected || inquiry) {
        return PL_BLE_ADV_OFF;
    }
    return window_open ? PL_BLE_ADV_FAST : PL_BLE_ADV_SLOW;
}

// Service UUID 642d021e-28db-47d5-a828-64fbf702ca54 as it goes in advertising data
// (little-endian). The .gatt file carries the same UUID in text form; the host test
// pins the two against each other.
#define PL_BLE_SERVICE_UUID_LE \
    { 0x54, 0xca, 0x02, 0xf7, 0xfb, 0x64, 0x28, 0xa8, 0xd5, 0x47, 0xdb, 0x28, 0x1e, 0x02, 0x2d, 0x64 }

// --- 5. connection parameters (design 2026-12-16-ble-adaptive-conn-params.md) ----------
//
// Two targets chosen by one input, "is A2DP streaming" (priming counts):
//   P0 (NONE)   link not authorised: ask for nothing, the phone's own params
//               (asking mid-SMP made pairing take ~13 s, 2c34440f).
//   P1 (FAST)   authorised, not streaming: 30-50 ms, latency 0, 4 s timeout.
//   P2 (STREAM) authorised and streaming: 300-375 ms, latency 0, 6 s timeout.
//               The interval is what protects the audio (soak arm D: ~15 resync
//               drops/s at 45 ms); latency 4 bought nothing while a page polls
//               and cost up to 4 extra intervals per round trip.
// 1.25 ms units.

typedef enum {
    PL_BLE_TGT_NONE = 0,
    PL_BLE_TGT_FAST = 1,
    PL_BLE_TGT_STREAM = 2,
} pl_ble_target_t;

typedef struct {
    uint16_t itv_min, itv_max, latency, timeout;
} pl_ble_conn_params_t;

#define PL_BLE_FAST_ITV_MIN 24u
#define PL_BLE_FAST_ITV_MAX 40u
#define PL_BLE_FAST_LATENCY 0u
#define PL_BLE_FAST_TIMEOUT 400u
#define PL_BLE_STREAM_ITV_MIN 240u
#define PL_BLE_STREAM_ITV_MAX 300u
#define PL_BLE_STREAM_LATENCY 0u
#define PL_BLE_STREAM_TIMEOUT 600u
// An interval at or above this counts as "slow enough" (soak: 36 failed, 300 passed).
#define PL_BLE_SLOW_ITV_UNITS 160u

// Stay in P2 until not-streaming has held this long (pause, track gaps and codec
// reconfig flap the stream; every flip is a parameter update).
#define PL_BLE_FAST_HOLD_US 3000000ull
// At most one request per this long.
#define PL_BLE_REQ_MIN_GAP_US 2000000ull
// The phone sped the link up while we want P2: re-ask this many times per window,
// then stop asking for the hold-off and arm the refused-P2 guard.
#define PL_BLE_REASK_MAX 2u
#define PL_BLE_REASK_WINDOW_US 30000000ull
#define PL_BLE_HOLDOFF_US 30000000ull
// Phone still at a fast interval this long after the re-ask cap / ladder give-up
// while streaming: drop the LE link to protect the audio (design D2, option a).
#define PL_BLE_REFUSE_DROP_US 5000000ull

// Fall back from the L2CAP request to the LL update after this long without the
// wanted link; stop trying after the second.
#define PL_BLE_PARAM_LL_AFTER_US 3000000ull
#define PL_BLE_PARAM_GIVEUP_US 10000000ull

static inline pl_ble_conn_params_t pl_ble_target_params(pl_ble_target_t t) {
    pl_ble_conn_params_t r;
    if (t == PL_BLE_TGT_STREAM) {
        r.itv_min = PL_BLE_STREAM_ITV_MIN;
        r.itv_max = PL_BLE_STREAM_ITV_MAX;
        r.latency = PL_BLE_STREAM_LATENCY;
        r.timeout = PL_BLE_STREAM_TIMEOUT;
    } else {
        r.itv_min = PL_BLE_FAST_ITV_MIN;
        r.itv_max = PL_BLE_FAST_ITV_MAX;
        r.latency = PL_BLE_FAST_LATENCY;
        r.timeout = PL_BLE_FAST_TIMEOUT;
    }
    return r;
}

typedef enum {
    PL_BLE_PARAMS_IDLE = 0, // no link
    PL_BLE_PARAMS_NEED_L2CAP,
    PL_BLE_PARAMS_WAIT_L2CAP,
    PL_BLE_PARAMS_WAIT_LL,
    PL_BLE_PARAMS_SETTLED, // the link satisfies the target (or the phone decided)
    PL_BLE_PARAMS_GAVE_UP,
    PL_BLE_PARAMS_HOLDOFF, // phone keeps speeding the link up: not asking for a while
} pl_ble_params_state_t;

typedef enum {
    PL_BLE_PARAMS_NONE = 0,
    PL_BLE_PARAMS_SEND_L2CAP,
    PL_BLE_PARAMS_SEND_LL,
    PL_BLE_PARAMS_DROP_LINK, // refused-P2 guard: disconnect the LE link (logged by the caller)
} pl_ble_params_action_t;

typedef struct {
    pl_ble_params_state_t state;
    pl_ble_target_t target; // being negotiated / settled; NONE until first authorised tick
    uint64_t t0_us;         // ladder clock; 0 in WAIT_LL = "send the LL update now"
    uint64_t last_req_us;
    bool have_req;
    uint64_t idle_since_us; // not-streaming since (hysteresis)
    bool idle_valid;
    uint16_t itv; // last known interval, 1.25 ms units
    uint8_t reasks;
    uint64_t reask_win_us;
    uint64_t holdoff_until_us;
    bool guard; // phone refuses P2 while we want it
    uint64_t guard_since_us;
    bool ovr; // BLEPRM debug override pins the request
    pl_ble_conn_params_t ovr_p;
    // BLESTAT counters
    uint32_t n_l2cap, n_ll, n_upd_us, n_upd_phone, n_reask, n_guard_drop;
} pl_ble_params_t;

static inline void pl_ble_params_on_connect(pl_ble_params_t *p, uint64_t now_us, uint16_t interval_units) {
    (void)now_us;
    memset(p, 0, sizeof(*p));
    p->state = PL_BLE_PARAMS_NEED_L2CAP;
    p->itv = interval_units;
}

static inline void pl_ble_params_on_disconnect(pl_ble_params_t *p) {
    p->state = PL_BLE_PARAMS_IDLE;
    p->ovr = false;
}

// Debug override (BLEPRM): pin the request to these values until disconnect or clear.
static inline void pl_ble_params_set_override(pl_ble_params_t *p, pl_ble_conn_params_t v) {
    p->ovr = true;
    p->ovr_p = v;
    if (p->state != PL_BLE_PARAMS_IDLE) {
        p->target = PL_BLE_TGT_FAST; // placeholder: the ladder needs a non-NONE target
        p->state = PL_BLE_PARAMS_NEED_L2CAP;
        p->have_req = false; // debug: ask at once
        p->guard = false;
    }
}

static inline void pl_ble_params_clear_override(pl_ble_params_t *p) {
    p->ovr = false;
    if (p->state != PL_BLE_PARAMS_IDLE) {
        p->target = PL_BLE_TGT_NONE; // re-adopt the policy target on the next tick
        p->state = PL_BLE_PARAMS_NEED_L2CAP;
    }
}

// What send_params should put on the wire.
static inline pl_ble_conn_params_t pl_ble_params_current(const pl_ble_params_t *p) {
    return p->ovr ? p->ovr_p : pl_ble_target_params(p->target);
}

// hello bit3: this link is being held at the audio (P2) interval.
static inline bool pl_ble_params_slowed(const pl_ble_params_t *p) {
    return p->state != PL_BLE_PARAMS_IDLE && p->target == PL_BLE_TGT_STREAM;
}

static inline bool pl_ble_params_waiting(const pl_ble_params_t *p) {
    return p->state == PL_BLE_PARAMS_WAIT_L2CAP || p->state == PL_BLE_PARAMS_WAIT_LL;
}

// The controller's connection interval changed (update complete).
static inline void pl_ble_params_on_interval(pl_ble_params_t *p, uint16_t interval_units, uint64_t now_us) {
    if (p->state == PL_BLE_PARAMS_IDLE) {
        return;
    }
    if (pl_ble_params_waiting(p)) {
        p->n_upd_us++;
    } else {
        p->n_upd_phone++;
    }
    p->itv = interval_units;
    if (p->target == PL_BLE_TGT_NONE) {
        return;
    }
    if (p->ovr) { // debug pin: any answer ends the wait; never re-ask
        if (pl_ble_params_waiting(p)) {
            p->state = PL_BLE_PARAMS_SETTLED;
        }
        return;
    }
    bool slow = interval_units >= PL_BLE_SLOW_ITV_UNITS;
    if (p->target == PL_BLE_TGT_STREAM) {
        if (slow) {
            p->state = PL_BLE_PARAMS_SETTLED;
            p->guard = false;
        } else if (p->state == PL_BLE_PARAMS_SETTLED) {
            // The phone sped the link up again while we want the audio interval.
            if (now_us < p->reask_win_us || now_us - p->reask_win_us > PL_BLE_REASK_WINDOW_US) {
                p->reasks = 0;
                p->reask_win_us = now_us;
            }
            if (p->reasks < PL_BLE_REASK_MAX) {
                p->reasks++;
                p->n_reask++;
                p->state = PL_BLE_PARAMS_NEED_L2CAP;
            } else {
                p->state = PL_BLE_PARAMS_HOLDOFF;
                p->holdoff_until_us = now_us + PL_BLE_HOLDOFF_US;
                p->guard = true;
                p->guard_since_us = now_us;
            }
        }
    } else if (!slow && pl_ble_params_waiting(p)) { // FAST: the phone decides, never fight
        p->state = PL_BLE_PARAMS_SETTLED;
    }
}

// The central answered the L2CAP request: refused skips straight to the LL update.
static inline void pl_ble_params_on_l2cap_result(pl_ble_params_t *p, bool accepted) {
    if (p->state == PL_BLE_PARAMS_WAIT_L2CAP && !accepted) {
        p->state = PL_BLE_PARAMS_WAIT_LL;
        p->t0_us = 0; // sentinel: send the LL update on the next tick
    }
}

// Policy: which target do we want right now? Streaming wins at once; leaving P2
// waits PL_BLE_FAST_HOLD_US of not-streaming. A link that never streamed goes fast
// immediately.
static inline pl_ble_target_t pl_ble_params_want(pl_ble_params_t *p, bool streaming, uint64_t now_us) {
    if (streaming) {
        p->idle_valid = false;
        return PL_BLE_TGT_STREAM;
    }
    if (!p->idle_valid) {
        p->idle_valid = true;
        p->idle_since_us = now_us;
    }
    if (p->target == PL_BLE_TGT_STREAM && now_us >= p->idle_since_us &&
        now_us - p->idle_since_us < PL_BLE_FAST_HOLD_US) {
        return PL_BLE_TGT_STREAM;
    }
    return PL_BLE_TGT_FAST;
}

static inline bool pl_ble_params_req_gap_ok(const pl_ble_params_t *p, uint64_t now_us) {
    return !p->have_req || now_us < p->last_req_us || now_us - p->last_req_us >= PL_BLE_REQ_MIN_GAP_US;
}

static inline pl_ble_params_action_t pl_ble_params_send(pl_ble_params_t *p, pl_ble_params_state_t next, uint64_t now_us) {
    p->state = next;
    p->t0_us = now_us;
    p->last_req_us = now_us;
    p->have_req = true;
    if (next == PL_BLE_PARAMS_WAIT_L2CAP) {
        p->n_l2cap++;
        return PL_BLE_PARAMS_SEND_L2CAP;
    }
    p->n_ll++;
    return PL_BLE_PARAMS_SEND_LL;
}

// Called every BLE tick (250 ms). `authorised` false = P0: do nothing, touch nothing.
// `streaming` is pl_a2dp_streaming() (priming counts).
static inline pl_ble_params_action_t pl_ble_params_tick(
    pl_ble_params_t *p, uint64_t now_us, bool authorised, bool streaming
) {
    if (p->state == PL_BLE_PARAMS_IDLE || !authorised) {
        return PL_BLE_PARAMS_NONE;
    }
    pl_ble_target_t want = p->ovr ? p->target : pl_ble_params_want(p, streaming, now_us);
    if (want != p->target) {
        // A change during an outstanding request waits for it -- except going to P2,
        // which protects the audio and pre-empts. At most one request per 2 s.
        bool blocked = pl_ble_params_waiting(p) && want != PL_BLE_TGT_STREAM;
        if (!blocked && pl_ble_params_req_gap_ok(p, now_us)) {
            p->target = want;
            p->reasks = 0;
            p->guard = false;
            // Already satisfied (fresh connect at a fast interval, or the phone put the
            // link slow for P2): nothing to ask.
            bool slow = p->itv >= PL_BLE_SLOW_ITV_UNITS;
            bool ok = want == PL_BLE_TGT_STREAM ? slow : !slow;
            p->state = ok ? PL_BLE_PARAMS_SETTLED : PL_BLE_PARAMS_NEED_L2CAP;
        }
    }
    if (p->target == PL_BLE_TGT_NONE) {
        return PL_BLE_PARAMS_NONE;
    }
    bool refused_while_streaming = p->guard && p->target == PL_BLE_TGT_STREAM && streaming &&
                                   p->itv < PL_BLE_SLOW_ITV_UNITS;
    switch (p->state) {
    case PL_BLE_PARAMS_NEED_L2CAP:
        if (!pl_ble_params_req_gap_ok(p, now_us)) {
            return PL_BLE_PARAMS_NONE;
        }
        return pl_ble_params_send(p, PL_BLE_PARAMS_WAIT_L2CAP, now_us);
    case PL_BLE_PARAMS_WAIT_L2CAP:
        if (now_us >= p->t0_us && now_us - p->t0_us > PL_BLE_PARAM_LL_AFTER_US) {
            return pl_ble_params_send(p, PL_BLE_PARAMS_WAIT_LL, now_us);
        }
        return PL_BLE_PARAMS_NONE;
    case PL_BLE_PARAMS_WAIT_LL:
        if (p->t0_us == 0) { // entered via an explicit refusal
            if (!pl_ble_params_req_gap_ok(p, now_us)) {
                return PL_BLE_PARAMS_NONE;
            }
            return pl_ble_params_send(p, PL_BLE_PARAMS_WAIT_LL, now_us);
        }
        if (now_us >= p->t0_us && now_us - p->t0_us > PL_BLE_PARAM_GIVEUP_US - PL_BLE_PARAM_LL_AFTER_US) {
            p->state = PL_BLE_PARAMS_GAVE_UP;
            if (p->target == PL_BLE_TGT_STREAM && p->itv < PL_BLE_SLOW_ITV_UNITS) {
                p->guard = true;
                p->guard_since_us = now_us;
            }
        }
        return PL_BLE_PARAMS_NONE;
    case PL_BLE_PARAMS_HOLDOFF:
    case PL_BLE_PARAMS_GAVE_UP:
        if (refused_while_streaming && now_us >= p->guard_since_us &&
            now_us - p->guard_since_us > PL_BLE_REFUSE_DROP_US) {
            p->guard = false; // one drop; the disconnect event ends the link
            p->n_guard_drop++;
            return PL_BLE_PARAMS_DROP_LINK;
        }
        if (p->state == PL_BLE_PARAMS_HOLDOFF && now_us >= p->holdoff_until_us) {
            p->reasks = 0;
            p->reask_win_us = now_us;
            p->state = PL_BLE_PARAMS_NEED_L2CAP;
            if (pl_ble_params_req_gap_ok(p, now_us)) {
                return pl_ble_params_send(p, PL_BLE_PARAMS_WAIT_L2CAP, now_us);
            }
        }
        return PL_BLE_PARAMS_NONE;
    default:
        return PL_BLE_PARAMS_NONE;
    }
}

// Round-trip samples (request arrival to last notify), debug BLESTAT only.
#define PL_BLE_RTT_N 32u
typedef struct {
    uint32_t us[PL_BLE_RTT_N];
    uint8_t head;
    uint8_t count;
} pl_ble_rtt_t;

static inline void pl_ble_rtt_add(pl_ble_rtt_t *r, uint32_t us) {
    r->us[r->head] = us;
    r->head = (uint8_t)((r->head + 1u) % PL_BLE_RTT_N);
    if (r->count < PL_BLE_RTT_N) {
        r->count++;
    }
}

// pct in 0..100; 0 when there are no samples. Nearest-rank on a sorted copy.
static inline uint32_t pl_ble_rtt_pct(const pl_ble_rtt_t *r, uint32_t pct) {
    if (r->count == 0) {
        return 0;
    }
    uint32_t t[PL_BLE_RTT_N];
    for (uint32_t i = 0; i < r->count; i++) {
        uint32_t v = r->us[i];
        uint32_t j = i;
        while (j > 0 && t[j - 1] > v) {
            t[j] = t[j - 1];
            j--;
        }
        t[j] = v;
    }
    uint32_t k = (pct * r->count + 99u) / 100u; // ceil
    if (k == 0) {
        k = 1;
    }
    return t[k - 1];
}

// --- 6. authorisation window and link watchdog (bead pico-link-l838.4) --------------
//
// Design section 5: new bonds are accepted only while a 60 s pre-approval window (host op 28)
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

// A pre-approval window is refused with every slot taken: no silent eviction.
static inline bool pl_ble_can_open_window(uint8_t bonded_count) {
    return bonded_count < PL_BLE_PHONE_MAX;
}

typedef enum {
    PL_BLE_PAIR_ACCEPT = 0,         // window open: confirm at once
    PL_BLE_PAIR_PENDING,            // hold the confirm for a human on the dongle (l838.22.3)
    PL_BLE_PAIR_DECLINE_OFF,        // Phone control off
    PL_BLE_PAIR_DECLINE_COOLDOWN,   // too many recent failed requests: no prompt
    PL_BLE_PAIR_DECLINE_FULL,       // every slot taken
    PL_BLE_PAIR_DECLINE_OTHER_LINK, // request is for a refused second link, not the live one
} pl_ble_pair_decision_t;

// The Just Works request, design 2026-12-17 4.2, first match wins. Only the live
// link (s_con) may ever pair: a refused second link that is still up for a moment
// must not be confirmed. `known_identity`: the phone resolves to an already-bonded
// slot (it lost its key and re-pairs): it is held and gated like a new phone, but
// it already owns a slot, so it is never counted twice against PL_BLE_PHONE_MAX.
static inline pl_ble_pair_decision_t pl_ble_pair_decide(
    bool is_live_link, bool enabled, bool window_open, uint8_t bonded_count, bool cooldown_active,
    bool known_identity
) {
    if (!is_live_link) {
        return PL_BLE_PAIR_DECLINE_OTHER_LINK;
    }
    if (!enabled) {
        return PL_BLE_PAIR_DECLINE_OFF;
    }
    if (!known_identity && bonded_count >= PL_BLE_PHONE_MAX) {
        return PL_BLE_PAIR_DECLINE_FULL;
    }
    if (window_open) {
        return PL_BLE_PAIR_ACCEPT;
    }
    return cooldown_active ? PL_BLE_PAIR_DECLINE_COOLDOWN : PL_BLE_PAIR_PENDING;
}

// hello CONFIRM_OK: a new phone can pair now with a confirm on the dongle.
static inline bool pl_ble_confirm_ok(bool enabled, uint8_t bonded_count, bool cooldown_active) {
    return enabled && bonded_count < PL_BLE_PHONE_MAX && !cooldown_active;
}

// Whether to send an SMP Security Request when a link comes up. Android's Chrome
// does not start pairing itself until a protected ATT access, which its Web
// Bluetooth flow may never make, so the dongle asks whenever a pairing could
// succeed: the window is open, or a confirm is possible. Phone control off, full
// slots and a cooldown never ask, so an unknown phone is not prompted.
static inline bool pl_ble_should_request_pairing(bool enabled, bool window_open, uint8_t bonded_count, bool cooldown_active) {
    return enabled && bonded_count < PL_BLE_PHONE_MAX && (window_open || !cooldown_active);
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

// --- 7. held confirm, rate limit (bead pico-link-l838.22.3) -----------------------
//
// Design 2026-12-17 2 to 4. A new phone pairs from the phone: SMP's Just Works
// confirm is HELD for up to PL_BLE_CONFIRM_US while a human answers on the dongle
// (the button on a headless board, a modal on a screen board). Each request has a
// generation (1..255, 0 = none); an answer is honoured only for the generation it
// was shown for, so a late press for request N never accepts request N+1.

#define PL_BLE_CONFIRM_US 15000000ull
// Rate limit (design 4.3): the first two consecutive failures are free, from the
// third a cooldown of 60 s that doubles per further failure up to 10 min. An
// accept, an op 28 window, or 10 min with no request resets the count.
#define PL_BLE_COOLDOWN_FREE 2u
#define PL_BLE_COOLDOWN_FIRST_US 60000000ull
#define PL_BLE_COOLDOWN_MAX_US 600000000ull
#define PL_BLE_COOLDOWN_QUIET_US 600000000ull

typedef struct {
    uint8_t fails;           // consecutive failed requests
    uint64_t until_us;       // 0 = no cooldown running
    uint64_t last_us;        // last request start / failure, for the quiet reset
} pl_ble_cooldown_t;

static inline bool pl_ble_cooldown_active(const pl_ble_cooldown_t *c, uint64_t now_us) {
    return c->until_us != 0 && now_us < c->until_us;
}

static inline void pl_ble_cooldown_reset(pl_ble_cooldown_t *c) {
    c->fails = 0;
    c->until_us = 0;
    c->last_us = 0;
}

// A request ended without an accept. From the third consecutive failure the
// cooldown is 60 s, 120 s, 240 s, 480 s, then 600 s.
static inline void pl_ble_cooldown_fail(pl_ble_cooldown_t *c, uint64_t now_us) {
    if (c->fails < 255u) {
        c->fails++;
    }
    c->last_us = now_us;
    if (c->fails > PL_BLE_COOLDOWN_FREE) {
        uint64_t d = PL_BLE_COOLDOWN_FIRST_US;
        for (uint8_t i = PL_BLE_COOLDOWN_FREE + 1u; i < c->fails && d < PL_BLE_COOLDOWN_MAX_US; i++) {
            d *= 2u;
        }
        c->until_us = now_us + (d > PL_BLE_COOLDOWN_MAX_US ? PL_BLE_COOLDOWN_MAX_US : d);
    }
}

// Quiet reset: 10 min since the last request or failure and no cooldown running.
static inline void pl_ble_cooldown_tick(pl_ble_cooldown_t *c, uint64_t now_us) {
    if (c->fails != 0 && !pl_ble_cooldown_active(c, now_us) && now_us - c->last_us >= PL_BLE_COOLDOWN_QUIET_US) {
        pl_ble_cooldown_reset(c);
    }
}

typedef struct {
    uint8_t gen;           // last generation handed out
    bool active;
    uint64_t start_us;
    uint64_t deadline_us;
} pl_ble_confirm_t;

static inline uint8_t pl_ble_confirm_gen(const pl_ble_confirm_t *c) {
    return c->active ? c->gen : 0u;
}

// A new request: gen 1..255, wrapping past 255 to 1 (0 means none pending).
static inline uint8_t pl_ble_confirm_begin(pl_ble_confirm_t *c, uint64_t now_us) {
    c->gen = c->gen >= 255u ? 1u : (uint8_t)(c->gen + 1u);
    c->active = true;
    c->start_us = now_us;
    c->deadline_us = now_us + PL_BLE_CONFIRM_US;
    return c->gen;
}

static inline void pl_ble_confirm_end(pl_ble_confirm_t *c) {
    c->active = false;
}

static inline bool pl_ble_confirm_expired(const pl_ble_confirm_t *c, uint64_t now_us) {
    return c->active && now_us >= c->deadline_us;
}

typedef enum {
    PL_BLE_ANSWER_STALE = 0, // nothing pending, or another generation: ignored
    PL_BLE_ANSWER_ACCEPT,
    PL_BLE_ANSWER_DECLINE,
} pl_ble_answer_t;

// An answer from core. It counts only for the pending generation.
static inline pl_ble_answer_t pl_ble_confirm_answer(const pl_ble_confirm_t *c, uint8_t gen, bool accept) {
    if (!c->active || gen == 0u || gen != c->gen) {
        return PL_BLE_ANSWER_STALE;
    }
    return accept ? PL_BLE_ANSWER_ACCEPT : PL_BLE_ANSWER_DECLINE;
}

// The one atomic word the thread-context superloop leaves for BTstack's context:
// bit 16 valid, bit 8 accept, bits 0-7 generation. Latest wins; staleness is
// decided against the pending generation when it is consumed.
#define PL_BLE_CONFIRM_REQ_VALID (1u << 16)
static inline uint32_t pl_ble_confirm_req_pack(uint8_t gen, bool accept) {
    return PL_BLE_CONFIRM_REQ_VALID | (accept ? 0x100u : 0u) | gen;
}

// --- 7b. bond cleanup for a pairing that was never approved (bead l838.22.11) ----------
//
// The SMP bond exists (le_device_db slot, keys in the TLV bank) as soon as pairing
// completes, before anyone pressed the dongle's button. Whatever ends that without
// an accept must remove it, or a stranger keeps a slot and is authorised later
// without approval. The hold itself is application gating plus this removal.

typedef enum {
    PL_BLE_BOND_NONE = 0, // no bond was created (pairing failed): nothing to do
    PL_BLE_BOND_KEEP,     // approved (accept, open window, dev flag): the bond stays
    PL_BLE_BOND_REMOVE,   // never approved: remove the slot, then disconnect
    PL_BLE_BOND_WAIT,     // pairing done, the confirm is still held: decide at its end
} pl_ble_bond_verdict_t;

// SM_EVENT_PAIRING_COMPLETE for the live link. `approved` = a window/dev accept
// or a confirm accept already happened for this pairing; `window_open` = the 60 s
// window is open now; `confirm_active` = the held confirm is still waiting.
static inline pl_ble_bond_verdict_t pl_ble_pairing_complete_verdict(
    bool success, bool approved, bool window_open, bool confirm_active
) {
    if (!success) {
        return PL_BLE_BOND_NONE;
    }
    if (approved || window_open) {
        return PL_BLE_BOND_KEEP;
    }
    return confirm_active ? PL_BLE_BOND_WAIT : PL_BLE_BOND_REMOVE;
}

// How a held confirm ended. Only an accept keeps the bond; timeout, ignore,
// supersede/abandon, disconnect during the hold and phone control Off all remove it.
static inline bool pl_ble_end_keeps_bond(bool accepted) {
    return accepted;
}

// Why a request ended without an accept (debug counters and logs).
typedef enum {
    PL_BLE_END_IGNORED = 0, // declined on the dongle
    PL_BLE_END_TIMEOUT,     // the 15 s ran out
    PL_BLE_END_ABANDONED,   // the phone dropped the link or SMP failed before any answer
    PL_BLE_END_OFF,         // Phone control off or forget-all (S2)
} pl_ble_end_t;

// Key risk of the design (proof item 2): does Android abandon a held Just Works
// confirm before 15 s? Counted per request, with the elapsed time of each
// abandonment, for the debug-remote BLESTAT line.
typedef struct {
    uint32_t started, accepted, ignored, timeouts, abandoned, off, stale_answers, cooldown_declines;
    uint32_t abandoned_last_ms; // elapsed of the latest abandonment
    uint32_t abandoned_min_ms;  // shortest abandonment seen (0xFFFFFFFF = none)
    uint32_t accepted_last_ms;  // elapsed of the latest accept
    uint32_t accepted_max_ms;   // longest hold that still ended in an accept
} pl_ble_confirm_stats_t;

static inline void pl_ble_confirm_stats_init(pl_ble_confirm_stats_t *s) {
    memset(s, 0, sizeof(*s));
    s->abandoned_min_ms = 0xFFFFFFFFu;
}

static inline uint32_t pl_ble_elapsed_ms(uint64_t start_us, uint64_t now_us) {
    uint64_t ms = now_us >= start_us ? (now_us - start_us) / 1000u : 0u;
    return ms > 0xFFFFFFFEull ? 0xFFFFFFFEu : (uint32_t)ms;
}

static inline void pl_ble_confirm_stats_accept(pl_ble_confirm_stats_t *s, uint32_t ms) {
    s->accepted++;
    s->accepted_last_ms = ms;
    if (ms > s->accepted_max_ms) {
        s->accepted_max_ms = ms;
    }
}

static inline void pl_ble_confirm_stats_end(pl_ble_confirm_stats_t *s, pl_ble_end_t why, uint32_t ms) {
    switch (why) {
    case PL_BLE_END_IGNORED:
        s->ignored++;
        break;
    case PL_BLE_END_TIMEOUT:
        s->timeouts++;
        break;
    case PL_BLE_END_ABANDONED:
        s->abandoned++;
        s->abandoned_last_ms = ms;
        if (ms < s->abandoned_min_ms) {
            s->abandoned_min_ms = ms;
        }
        break;
    case PL_BLE_END_OFF:
        s->off++;
        break;
    }
}

#endif // PICO_LINK_BLE_CONTROL_LOGIC_H
