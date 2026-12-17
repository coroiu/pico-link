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
// Phones that may be APPROVED (l838.22.17). The bond table holds more: see PL_BLE_BOND_TABLE.
// A fifth phone is never refused (l838.22.18): when its owner approves it, the approved phone
// used longest ago is removed first (pl_ble_lru_*), so the owner is never locked out.
#define PL_BLE_PHONE_MAX 4
// le_device_db entries (btstack_config.h NVM_NUM_DEVICE_DB_ENTRIES, pinned by a static
// assert in ble_control.c): PL_BLE_PHONE_MAX approved + at most one unapproved + one
// spare, because BTstack's le_device_db_add EVICTS the least-recently-used entry when
// the table is full, and a stranger's bond must never evict an approved phone.
#define PL_BLE_BOND_TABLE 6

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
    PL_BLE_ST_NOT_APPROVED = 6, // the link is bonded but the dongle has not approved this phone (l838.22.17)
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
#define PL_BLE_HELLO_SLOTS_FULL (1u << 2)  // PL_BLE_PHONE_MAX phones approved (informational since l838.22.18: a new phone replaces the oldest)
#define PL_BLE_HELLO_SLOWED (1u << 3)      // link held at the audio interval (br0j)
// l838.22.3 (phone-initiated pairing, design 2026-12-17 4.5):
#define PL_BLE_HELLO_CONFIRM_OK (1u << 4)      // a new phone can pair now with a confirm on the dongle
#define PL_BLE_HELLO_CONFIRM_PENDING (1u << 5) // this link is waiting for the confirm
#define PL_BLE_HELLO_HEADLESS (1u << 6)        // the confirm is "press the button" (else the screen)
#define PL_BLE_HELLO_PHONE_INITIATED (1u << 7) // firmware with phone-initiated pairing: always set, so a clear confirm_ok means cooldown, not old firmware

// hello byte 7 (l838.22.17, design 2026-12-17-phone-pairing-approval-gate.md 4). Byte 3's
// BONDED still means "this link may use RPC", i.e. bonded AND approved.
#define PL_BLE_HELLO7_APPROVAL_GATE (1u << 0)      // firmware that gates commands on an approval, not on the bond
#define PL_BLE_HELLO7_BONDED_UNAPPROVED (1u << 1)  // this link is encrypted and bonded but not approved

static inline uint16_t pl_ble_max_frag(uint16_t att_mtu) {
    if (att_mtu < 23) {
        return PL_BLE_MIN_FRAG;
    }
    uint16_t m = (uint16_t)(att_mtu - 3);
    return m > PL_BLE_MAX_FRAG ? PL_BLE_MAX_FRAG : m;
}

// byte 0 ble_proto, 1-2 max_frag, 3 state bits, 4-5 current connection interval in
// 1.25 ms units (0 = unknown), 6 peripheral latency, 7 approval flags (PL_BLE_HELLO7_*).
// Bytes 4-6 let the web pace its polling on a slow link (design extension, l838.3).
static inline void pl_ble_hello_encode(
    uint8_t out[PL_BLE_HELLO_LEN], uint16_t att_mtu, uint8_t state, uint16_t interval_units, uint8_t latency,
    uint8_t approval_flags
) {
    uint16_t mf = pl_ble_max_frag(att_mtu);
    out[0] = PL_BLE_PROTO;
    out[1] = (uint8_t)(mf & 0xFFu);
    out[2] = (uint8_t)(mf >> 8);
    out[3] = state;
    out[4] = (uint8_t)(interval_units & 0xFFu);
    out[5] = (uint8_t)(interval_units >> 8);
    out[6] = latency;
    out[7] = approval_flags;
}

// May this link carry ATT writes to rpc_in / the rpc_out CCC? Encrypted (security level
// >= 2) AND bonded, or the temporary dev flag. A link that is merely encrypted (an
// unbonded Just Works session) is NOT enough. l838.22.17: the ATT layer never refuses an
// encrypted bonded link (a refused CCC write hung the web page); refusal is a frame
// status, so this is the whole ATT gate.
static inline bool pl_ble_link_usable(bool encrypted, bool bonded, bool dev_open) {
    return dev_open || (encrypted && bonded);
}

// May this link use the RPC (every frame but APPROVAL)? Usable AND approved: the
// approval is the persisted per-bond authorized byte, set only by a press on the dongle
// (or an op 28 window), cleared by BTstack on any re-pair (l838.22.17).
static inline bool pl_ble_link_authorised(bool encrypted, bool bonded, bool dev_open, bool approved) {
    return dev_open || (encrypted && bonded && approved);
}

// What the frame layer does with a request on a usable link, BEFORE the router: only
// the BLE-local APPROVAL frame is served unapproved; everything else, GET_INFO included
// (version, headphone names, library), is answered NOT_APPROVED and never reaches the
// router, a mailbox claim or the host lease.
#define PL_BLE_REQ_APPROVAL PL_CFG_REQ_BLE_APPROVAL // BLE-local, never routed, never USB
typedef enum {
    PL_BLE_FRAME_ROUTE = 0,   // to pl_cfg_route
    PL_BLE_FRAME_APPROVAL,    // handled in ble_control.c
    PL_BLE_FRAME_NOT_APPROVED // status 6
} pl_ble_frame_class_t;

static inline pl_ble_frame_class_t pl_ble_frame_classify(bool approved, uint8_t request) {
    if (request == PL_BLE_REQ_APPROVAL) {
        return PL_BLE_FRAME_APPROVAL;
    }
    return approved ? PL_BLE_FRAME_ROUTE : PL_BLE_FRAME_NOT_APPROVED;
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

// --- 6. pre-approval window and link watchdog (beads l838.4, l838.22.17) ------------------
//
// Design 2026-12-17-phone-pairing-approval-gate.md. Pairing is Just Works and BTstack
// completes it on its own; whether a bonded phone may COMMAND the dongle is the
// separate persisted approved flag. The 60 s window (host op 28) is a PRE-approval: a
// bond completed, or an approval requested, inside it is approved with no press. No
// link may sit in the radio unauthorised for long: an unbonded link goes after a few
// seconds, a bonded-but-unapproved link 60 s after its last approval request ended.

#define PL_BLE_WINDOW_US 60000000ull
// An unauthorised link is dropped after this long ...
#define PL_BLE_UNAUTH_LIMIT_US 10000000ull
// ... unless a pairing is in progress: the phone's own "Pair" prompt is a human
// in the loop, so that gets longer.
#define PL_BLE_PAIRING_LIMIT_US 30000000ull
// A bonded, authorised phone that sends no request for this long is dropped (the
// web polls at 5 Hz; a page that is open but not polling is gone).
#define PL_BLE_IDLE_LIMIT_US 90000000ull
// A bonded but UNAPPROVED link is kept while an approval request is pending and
// dropped this long after the last request ended (or after the bond completed, with
// no request), so a stranger cannot hold the single LE connection. A reconnect needs no
// OS dialog: the bond is kept.
#define PL_BLE_UNAPPROVED_LIMIT_US 60000000ull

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

// --- 6b. least-recently-used approved phone (bead l838.22.18) -------------------------
//
// With PL_BLE_PHONE_MAX approved phones, approving another removes the approved bond used
// longest ago. "Used" = an approved link came up (encrypted, authorised) or a phone was just
// approved. `order[0]` is the most recently used slot; `n` entries. The list is advisory:
// pl_ble_lru_victim() only ever returns a slot that is approved right now, and
// pl_ble_lru_sanitize() reconciles the list with the bond table (boot, and after a load).
// Persisted as the raw byte list (PL:S:17), written only when the order CHANGED, so at most
// once per connection and never when the same phone reconnects.
typedef struct {
    uint8_t n;
    uint8_t order[PL_BLE_BOND_TABLE];
} pl_ble_lru_t;

static inline void pl_ble_lru_init(pl_ble_lru_t *l) {
    l->n = 0;
}

static inline int pl_ble_lru_find(const pl_ble_lru_t *l, uint8_t slot) {
    for (uint8_t i = 0; i < l->n; i++) {
        if (l->order[i] == slot) {
            return i;
        }
    }
    return -1;
}

// Remove `slot` from the list (a forgotten or evicted bond). Returns true if it was listed.
static inline bool pl_ble_lru_forget(pl_ble_lru_t *l, uint8_t slot) {
    int at = pl_ble_lru_find(l, slot);
    if (at < 0) {
        return false;
    }
    for (uint8_t i = (uint8_t)at; i + 1u < l->n; i++) {
        l->order[i] = l->order[i + 1u];
    }
    l->n--;
    return true;
}

// Make `slot` the most recently used. Returns true if the ORDER changed (the persist trigger).
static inline bool pl_ble_lru_touch(pl_ble_lru_t *l, uint8_t slot) {
    if (slot >= PL_BLE_BOND_TABLE) {
        return false;
    }
    if (l->n > 0 && l->order[0] == slot) {
        return false;
    }
    (void)pl_ble_lru_forget(l, slot);
    if (l->n >= PL_BLE_BOND_TABLE) {
        l->n = PL_BLE_BOND_TABLE - 1u; // never expected (<= 4 approved); drop the oldest rather than overflow
    }
    for (uint8_t i = l->n; i > 0; i--) {
        l->order[i] = l->order[i - 1u];
    }
    l->order[0] = slot;
    l->n++;
    return true;
}

// Reconcile with the bonds that are approved now (`approved_mask`, bit = slot): drop entries
// that are out of range, duplicated or not approved; append approved slots the list does not
// know at the end in slot order (an unknown slot is treated as least recently used). Returns true if the list changed.
static inline bool pl_ble_lru_sanitize(pl_ble_lru_t *l, uint8_t approved_mask) {
    pl_ble_lru_t out;
    out.n = 0;
    uint8_t seen = 0;
    for (uint8_t i = 0; i < l->n; i++) {
        uint8_t s = l->order[i];
        if (s < PL_BLE_BOND_TABLE && (approved_mask & (1u << s)) != 0 && (seen & (1u << s)) == 0) {
            out.order[out.n++] = s;
            seen |= (uint8_t)(1u << s);
        }
    }
    for (uint8_t s = 0; s < PL_BLE_BOND_TABLE; s++) {
        if ((approved_mask & (1u << s)) != 0 && (seen & (1u << s)) == 0) {
            out.order[out.n++] = s;
        }
    }
    bool changed = out.n != l->n || memcmp(out.order, l->order, out.n) != 0;
    *l = out;
    return changed;
}

// The slot to remove so `except` (the phone being approved) fits: the approved slot used
// longest ago, never `except`. -1 if there is none. An approved slot the list does not know
// counts as older than every listed one. Pure: removes nothing.
static inline int pl_ble_lru_victim(const pl_ble_lru_t *l, uint8_t approved_mask, int except) {
    int best = -1;
    int best_age = -1; // larger = older; unlisted = n (older than any listed)
    for (uint8_t s = 0; s < PL_BLE_BOND_TABLE; s++) {
        if ((approved_mask & (1u << s)) == 0 || s == except) {
            continue;
        }
        int at = pl_ble_lru_find(l, s);
        int age = at < 0 ? (int)PL_BLE_BOND_TABLE : at;
        if (age >= best_age) { // ties (several unlisted): the highest slot, as sanitize() orders them
            best_age = age;
            best = s;
        }
    }
    return best;
}

// Approval of a phone whose slot is not approved yet: must something be evicted first?
static inline bool pl_ble_approve_needs_eviction(uint8_t approved_count, bool slot_already_approved) {
    return !slot_already_approved && approved_count >= PL_BLE_PHONE_MAX;
}

// SM_EVENT_PAIRING_STARTED, design 3 "Slot rule". Pairing itself is never held; this only
// decides whether SMP may proceed and which bond the table must give up first.
typedef enum {
    PL_BLE_START_ACCEPT = 0,           // let SMP run (and complete) on its own
    PL_BLE_START_REPLACE_UNAPPROVED,   // as ACCEPT, after deleting the one other unapproved bond
    PL_BLE_START_DECLINE_OFF,          // Phone control off: disconnect
    PL_BLE_START_DECLINE_COOLDOWN,     // an unknown identity during the cooldown: disconnect
    PL_BLE_START_DECLINE_OTHER_LINK,   // not the live link
} pl_ble_pair_start_t;

// `known_identity`: the phone resolves to an existing bond slot (it re-pairs: the slot is
// reused and BTstack clears its authorized byte, so it needs a fresh press). It is never
// FULL or in cooldown, and it never adds an entry. `other_unapproved`: an unapproved bond
// exists in a slot that is not this phone's, so at most one unapproved bond survives.
// `window_open`: a pre-approval window admits a stranger through a cooldown.
// There is no FULL refusal (l838.22.18): with every approved slot taken a new phone still pairs
// (4 approved + 1 unapproved fits the 6-entry table); only the owner's approval evicts, never this.
static inline pl_ble_pair_start_t pl_ble_pair_start_decide(
    bool is_live_link, bool enabled, bool window_open, bool other_unapproved, bool cooldown_active, bool known_identity
) {
    if (!is_live_link) {
        return PL_BLE_START_DECLINE_OTHER_LINK;
    }
    if (!enabled) {
        return PL_BLE_START_DECLINE_OFF;
    }
    if (!known_identity && cooldown_active && !window_open) {
        return PL_BLE_START_DECLINE_COOLDOWN;
    }
    return other_unapproved ? PL_BLE_START_REPLACE_UNAPPROVED : PL_BLE_START_ACCEPT;
}

// The free-entry invariant that keeps BTstack from evicting an approved phone: with
// `approved` approved bonds and `unapproved` unapproved ones, after the replace rule has
// run, the table still has an empty entry for the add. Pinned by a host test over every
// state the rules above can reach.
static inline bool pl_ble_table_has_free_entry(uint8_t approved, uint8_t unapproved, bool replacing) {
    unsigned used = (unsigned)approved + (replacing ? 0u : unapproved);
    return used < (unsigned)PL_BLE_BOND_TABLE; // the add finds an empty entry: nothing is evicted
}

// hello CONFIRM_OK: a new phone can pair now (and then ask for approval).
static inline bool pl_ble_confirm_ok(bool enabled, bool cooldown_active) {
    return enabled && !cooldown_active;
}

// Whether to send an SMP Security Request when a link comes up. Android's Chrome
// does not start pairing itself until a protected ATT access, which its Web
// Bluetooth flow may never make, so the dongle asks whenever a pairing could
// succeed: the window is open, or a pairing is possible. Phone control off and a
// cooldown never ask, so an unknown phone is not prompted. A full set of approved
// phones does not stop it (l838.22.18): approving the new phone replaces the oldest.
static inline bool pl_ble_should_request_pairing(bool enabled, bool window_open, bool cooldown_active) {
    return enabled && (window_open || !cooldown_active);
}

// An MTU exchange result applies only to the live link.
static inline bool pl_ble_mtu_applies(bool is_live_link) {
    return is_live_link;
}

typedef enum {
    PL_BLE_LINK_KEEP = 0,
    PL_BLE_LINK_DROP_UNAUTH, // not bonded in time
    PL_BLE_LINK_DROP_UNAPPROVED, // bonded, never (or no longer) asking for approval
    PL_BLE_LINK_DROP_IDLE,
} pl_ble_link_verdict_t;

typedef enum {
    PL_BLE_CLASS_UNBONDED = 0, // not encrypted+bonded yet
    PL_BLE_CLASS_UNAPPROVED,   // encrypted+bonded, not approved
    PL_BLE_CLASS_APPROVED,
} pl_ble_link_class_t;

static inline pl_ble_link_class_t pl_ble_link_class(bool usable, bool approved) {
    return !usable ? PL_BLE_CLASS_UNBONDED : (approved ? PL_BLE_CLASS_APPROVED : PL_BLE_CLASS_UNAPPROVED);
}

// `since_us`: for an unbonded link the connect time, or the pairing start / pairing
// complete if later; for an unapproved link the bond completion or the end of the last
// approval request. `last_active_us`: connect time, or the last request. A pending
// approval request keeps an unapproved link. One clock is consulted, by class.
static inline pl_ble_link_verdict_t pl_ble_link_verdict(
    pl_ble_link_class_t cls, bool pairing, bool request_pending, uint64_t since_us, uint64_t last_active_us,
    uint64_t now_us
) {
    switch (cls) {
    case PL_BLE_CLASS_UNBONDED: {
        uint64_t limit = pairing ? PL_BLE_PAIRING_LIMIT_US : PL_BLE_UNAUTH_LIMIT_US;
        return (now_us >= since_us && now_us - since_us > limit) ? PL_BLE_LINK_DROP_UNAUTH : PL_BLE_LINK_KEEP;
    }
    case PL_BLE_CLASS_UNAPPROVED:
        if (request_pending) {
            return PL_BLE_LINK_KEEP;
        }
        return (now_us >= since_us && now_us - since_us > PL_BLE_UNAPPROVED_LIMIT_US) ? PL_BLE_LINK_DROP_UNAPPROVED
                                                                                   : PL_BLE_LINK_KEEP;
    case PL_BLE_CLASS_APPROVED:
    default:
        return (now_us >= last_active_us && now_us - last_active_us > PL_BLE_IDLE_LIMIT_US) ? PL_BLE_LINK_DROP_IDLE
                                                                                          : PL_BLE_LINK_KEEP;
    }
}

// A second LE connection while one is up is refused, never allowed to overwrite
// the first one's state.
static inline bool pl_ble_accept_connection(bool have_connection) {
    return !have_connection;
}

// --- 7. held confirm, rate limit (bead pico-link-l838.22.3) -----------------------
//
// Design 2026-12-17-phone-pairing-approval-gate.md. A phone asks for approval with an
// APPROVAL request; the hold lasts up to PL_BLE_CONFIRM_US while a human answers on the
// dongle (the button on a headless board, a modal on a screen board). SMP is never
// held. Each request has a generation (1..255, 0 = none); an answer is honoured only
// for the generation it was shown for, so a late press for request N never approves
// request N+1.

#define PL_BLE_CONFIRM_US 30000000ull
// Rate limit (design 3): the first three consecutive failures are free, from the
// fourth a cooldown of 60 s that doubles per further failure up to 10 min. An
// accept, an op 28 window, or 10 min with no request resets the count.
#define PL_BLE_COOLDOWN_FREE 3u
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

// A request ended without an accept. From the fourth consecutive failure the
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

// --- 7b. approval request, status, link end (bead l838.22.17) ---------------------------

// APPROVAL frame (request 0x40), IN, wValue below. Reply: 8 bytes.
#define PL_BLE_APPROVAL_STATUS 0u
#define PL_BLE_APPROVAL_REQUEST 1u
#define PL_BLE_APPROVAL_CANCEL 2u
#define PL_BLE_APPROVAL_REPLY_LEN 8
#define PL_BLE_APPROVAL_FLAG_HEADLESS (1u << 0)

typedef enum {
    PL_BLE_APR_APPROVED = 0,
    PL_BLE_APR_IDLE = 1,
    PL_BLE_APR_PENDING = 2,
    PL_BLE_APR_DECLINED = 3,
    PL_BLE_APR_TIMED_OUT = 4,
    PL_BLE_APR_COOLDOWN = 5,
    PL_BLE_APR_OFF = 6,
    PL_BLE_APR_FULL = 7, // RESERVED (l838.22.18): never sent now; a client decodes it as idle
} pl_ble_apr_state_t;

// How this link's last request ended (reported until the next one starts).
typedef enum {
    PL_BLE_OUT_NONE = 0, // none yet, or cancelled by the phone
    PL_BLE_OUT_DECLINED, // ignored on the dongle
    PL_BLE_OUT_TIMED_OUT,
} pl_ble_outcome_t;

typedef enum {
    PL_BLE_REQ_ST_OFF = 0,      // Phone control off
    PL_BLE_REQ_ST_APPROVED,     // already approved: nothing to do
    PL_BLE_REQ_ST_PENDING,      // a request is already pending: a no-op, never extended
    PL_BLE_REQ_ST_PRE_APPROVE,  // the window is open: approve now with no press
    PL_BLE_REQ_ST_COOLDOWN,     // too many recent failed requests
    PL_BLE_REQ_ST_START,        // start the hold
} pl_ble_req_decision_t;

// An APPROVAL request, first match wins. The window pre-approves a request but never
// through OFF. There is no FULL row (l838.22.18): approving with four approved phones
// replaces the one used longest ago (approve_link in ble_control.c).
static inline pl_ble_req_decision_t pl_ble_approval_request_decide(
    bool enabled, bool approved, bool pending, bool window_open, bool cooldown_active
) {
    if (!enabled) {
        return PL_BLE_REQ_ST_OFF;
    }
    if (approved) {
        return PL_BLE_REQ_ST_APPROVED;
    }
    if (pending) {
        return PL_BLE_REQ_ST_PENDING;
    }
    if (window_open) {
        return PL_BLE_REQ_ST_PRE_APPROVE;
    }
    return cooldown_active ? PL_BLE_REQ_ST_COOLDOWN : PL_BLE_REQ_ST_START;
}

// The state an APPROVAL status reply reports.
static inline pl_ble_apr_state_t pl_ble_approval_state(
    bool enabled, bool approved, bool pending, bool cooldown_active, pl_ble_outcome_t outcome
) {
    if (!enabled) {
        return PL_BLE_APR_OFF;
    }
    if (approved) {
        return PL_BLE_APR_APPROVED;
    }
    if (pending) {
        return PL_BLE_APR_PENDING;
    }
    if (cooldown_active) {
        return PL_BLE_APR_COOLDOWN;
    }
    if (outcome == PL_BLE_OUT_DECLINED) {
        return PL_BLE_APR_DECLINED;
    }
    if (outcome == PL_BLE_OUT_TIMED_OUT) {
        return PL_BLE_APR_TIMED_OUT;
    }
    return PL_BLE_APR_IDLE;
}

// 8 bytes: state, flags, remaining ms u16 (pending: the hold left; else 0), gen u8 (the
// latest generation handed out on this dongle), cooldown seconds left u16, reserved.
static inline void pl_ble_approval_reply_encode(
    uint8_t out[PL_BLE_APPROVAL_REPLY_LEN], pl_ble_apr_state_t state, bool headless, uint32_t remaining_ms, uint8_t gen,
    uint32_t cooldown_s
) {
    uint16_t rem = remaining_ms > 0xFFFFu ? 0xFFFFu : (uint16_t)remaining_ms;
    uint16_t cd = cooldown_s > 0xFFFFu ? 0xFFFFu : (uint16_t)cooldown_s;
    out[0] = (uint8_t)state;
    out[1] = headless ? PL_BLE_APPROVAL_FLAG_HEADLESS : 0u;
    out[2] = (uint8_t)(rem & 0xFFu);
    out[3] = (uint8_t)(rem >> 8);
    out[4] = gen;
    out[5] = (uint8_t)(cd & 0xFFu);
    out[6] = (uint8_t)(cd >> 8);
    out[7] = 0;
}

// Cooldown seconds left, rounded up (0 when none runs).
static inline uint32_t pl_ble_cooldown_left_s(const pl_ble_cooldown_t *c, uint64_t now_us) {
    if (!pl_ble_cooldown_active(c, now_us)) {
        return 0;
    }
    return (uint32_t)((c->until_us - now_us + 999999ull) / 1000000ull);
}

// A link ended. It counts as ONE failure for the rate limit when it carried an unknown
// bond (created by pairing on this link, never approved) and no approval request was
// ever made on it: a stranger that pairs and goes away. A request that ends without an
// accept is counted by the request itself.
static inline bool pl_ble_link_end_is_failure(bool new_unapproved_bond, bool ever_requested, bool approved_now) {
    return new_unapproved_bond && !ever_requested && !approved_now;
}

// SM_EVENT_PAIRING_COMPLETE for the live link. `declined_at_start`: PAIRING_STARTED
// decided to refuse this pairing (BTstack still stores an SC Just Works bond at
// completion, so the backstop removes it). Never removes anything else: an unapproved
// bond is kept, that is the model.
typedef enum {
    PL_BLE_BOND_NONE = 0, // no bond was created (pairing failed): nothing to do
    PL_BLE_BOND_KEEP,     // the bond stays (approved or unapproved)
    PL_BLE_BOND_REMOVE,   // the pairing was refused at its start: remove the slot, disconnect
} pl_ble_bond_verdict_t;

static inline pl_ble_bond_verdict_t pl_ble_pairing_complete_verdict(bool success, bool declined_at_start, bool slot_was_approved) {
    if (!success) {
        return PL_BLE_BOND_NONE;
    }
    // A declined re-pair of an APPROVED phone (Phone control Off) must never delete that
    // phone's slot: the old bond stays, the declined pairing just ends with the disconnect.
    return (declined_at_start && !slot_was_approved) ? PL_BLE_BOND_REMOVE : PL_BLE_BOND_KEEP;
}

// Why a request ended without an accept (debug counters and logs).
typedef enum {
    PL_BLE_END_IGNORED = 0, // declined on the dongle
    PL_BLE_END_TIMEOUT,     // the 30 s ran out
    PL_BLE_END_ABANDONED,   // the phone dropped the link or SMP failed before any answer
    PL_BLE_END_OFF,         // Phone control off or forget (S2)
    PL_BLE_END_CANCELLED,   // the phone sent cancel
} pl_ble_end_t;

// Per request counters, with the elapsed time of each abandonment, for the
// debug-remote BLESTAT line.
typedef struct {
    uint32_t started, accepted, ignored, timeouts, abandoned, off, stale_answers, cooldown_declines, cancelled;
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
    case PL_BLE_END_CANCELLED:
        s->cancelled++;
        break;
    }
}

#endif // PICO_LINK_BLE_CONTROL_LOGIC_H
