// Pico Link firmware -- bead pico-link-l838.8: the pure logic of the
// transport-neutral iface-6 request router (design .planning/design/
// 2026-12-15-ble-control.md section 3). No SDK, no TinyUSB: host-tested by
// tests/test_cfg_router_logic.c.
//
// Two things live here:
//
//  1. pl_cfg_decide(): the request switch, as a pure function. Given
//     (bRequest, direction, wValue, wLength) it says WHAT the router must do,
//     with exactly the stall rules the old configd_control_xfer_cb had. Both
//     transports call the one router built on it, so a new request or a
//     changed rule is made once.
//
//  2. pl_mbx_t: the shared OUT mailbox's claim state machine. The old code set
//     `pending` at the ACK stage and tested it at SETUP, which was safe only
//     because one transport (USB EP0, serialised) ever called it. With two
//     (USB user IRQ 0xC0, BTstack's async_context) the test-and-set must be
//     atomic, and the claim must be taken at SETUP/first-fragment, not at
//     ACK, or both transports could write the buffer at once.
//
//         FREE --try_claim--> CLAIMED --commit--> PENDING --release--> FREE
//                               |                                      ^
//                               +----------abort/abort_owner-----------+
//
//     CLAIMED: a transport owns the buffer and is filling it (thread side
//     must not read). PENDING: filled, the superloop may consume it.
//
// The critical section is supplied by the includer as pl_cfg_irq_save() /
// pl_cfg_irq_restore() (firmware: save_and_disable_interrupts; host test: a
// mutex), so the same code is what runs on the device and in the test.
#ifndef PICO_LINK_CFG_ROUTER_LOGIC_H
#define PICO_LINK_CFG_ROUTER_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#include "cfg_proto.h"

uint32_t pl_cfg_irq_save(void);
void pl_cfg_irq_restore(uint32_t state);

typedef enum {
    PL_CFG_XPORT_USB = 0,
    PL_CFG_XPORT_BLE = 1,
} pl_cfg_transport_t;

typedef enum {
    PL_CFG_DIR_OUT = 0, // host -> device
    PL_CFG_DIR_IN = 1,  // device -> host
} pl_cfg_dir_t;

typedef enum {
    PL_CFG_ACT_STALL = 0,    // not a request this router serves (or bad args)
    PL_CFG_ACT_GET_STATUS,   // IN, published snapshot
    PL_CFG_ACT_GET_TELEMETRY,
    PL_CFG_ACT_GET_INFO,
    PL_CFG_ACT_GET_LIBRARY,
    PL_CFG_ACT_GET_RADIO,
    PL_CFG_ACT_GET_BACKUP,
    PL_CFG_ACT_GET_OP_STATUS,
    PL_CFG_ACT_OUT_IMPORT, // OUT into the mailbox (claim at SETUP)
    PL_CFG_ACT_OUT_HOST_OP,
    PL_CFG_ACT_ENTER_ESP_UPDATER, // OUT, no data stage
} pl_cfg_action_t;

// `esp_entry_allowed` is PL_ESP_UPDATER_ENTRY_ALLOWED and `esp_wvalue` the
// required wValue, passed in so this header needs neither esp_updater.h.
static inline pl_cfg_action_t pl_cfg_decide(
    uint8_t request, pl_cfg_dir_t dir, uint16_t wValue, uint16_t wLength, bool esp_entry_allowed, uint16_t esp_wvalue
) {
    switch (request) {
    case PL_CFG_REQ_IMPORT_PRESET:
    case PL_CFG_REQ_HOST_OP:
        if (dir != PL_CFG_DIR_OUT || wLength == 0 || wLength > PL_CONFIG_MAILBOX_LEN) {
            return PL_CFG_ACT_STALL;
        }
        return request == PL_CFG_REQ_IMPORT_PRESET ? PL_CFG_ACT_OUT_IMPORT : PL_CFG_ACT_OUT_HOST_OP;
    case PL_CFG_REQ_GET_STATUS:
        return dir == PL_CFG_DIR_IN ? PL_CFG_ACT_GET_STATUS : PL_CFG_ACT_STALL;
    case PL_CFG_REQ_GET_TELEMETRY:
        // Only page 0 exists; stall rather than answer with the wrong page.
        if (dir != PL_CFG_DIR_IN || (uint8_t)(wValue & 0xFFu) != PL_TELEMETRY_PAGE_HOME) {
            return PL_CFG_ACT_STALL;
        }
        return PL_CFG_ACT_GET_TELEMETRY;
    case PL_CFG_REQ_GET_INFO:
        return dir == PL_CFG_DIR_IN ? PL_CFG_ACT_GET_INFO : PL_CFG_ACT_STALL;
    case PL_CFG_REQ_GET_LIBRARY:
        return dir == PL_CFG_DIR_IN ? PL_CFG_ACT_GET_LIBRARY : PL_CFG_ACT_STALL;
    case PL_CFG_REQ_GET_RADIO:
        return dir == PL_CFG_DIR_IN ? PL_CFG_ACT_GET_RADIO : PL_CFG_ACT_STALL;
    case PL_CFG_REQ_GET_BACKUP:
        return dir == PL_CFG_DIR_IN ? PL_CFG_ACT_GET_BACKUP : PL_CFG_ACT_STALL;
    case PL_CFG_REQ_GET_OP_STATUS:
        return dir == PL_CFG_DIR_IN ? PL_CFG_ACT_GET_OP_STATUS : PL_CFG_ACT_STALL;
    case PL_CFG_REQ_ENTER_ESP_UPDATER:
        if (dir != PL_CFG_DIR_OUT || !esp_entry_allowed || wLength != 0 || wValue != esp_wvalue) {
            return PL_CFG_ACT_STALL;
        }
        return PL_CFG_ACT_ENTER_ESP_UPDATER;
    default:
        return PL_CFG_ACT_STALL;
    }
}

// Per-transport allow list (design section 4). USB serves everything; BLE refuses
// the backup read, the ESP updater entry and the USB-only HOST_OPs. `host_op` is
// the op byte of a HOST_OP request (request[1]) or 0 when not yet known.
static inline bool pl_cfg_xport_allows(pl_cfg_transport_t t, uint8_t request, uint8_t host_op) {
    if (t == PL_CFG_XPORT_USB) {
        return true;
    }
    switch (request) {
    case PL_CFG_REQ_GET_BACKUP:
    case PL_CFG_REQ_ENTER_ESP_UPDATER:
        return false;
    case PL_CFG_REQ_HOST_OP:
        return host_op >= 32 || (PL_CFG_BLE_DENIED_OP_MASK & (1u << host_op)) == 0;
    default:
        return true;
    }
}

// Bead pico-link-l838.22.4: a phone may only turn Phone control Off. Over BLE, op 31
// (request[1]) with any body other than 0 (request[4]) is refused whatever the
// current state, so nothing can re-enable it inside the Off drop window. `len` is
// the request length. USB and the screen are never refused.
static inline bool pl_cfg_ble_phone_control_refused(pl_cfg_transport_t t, const uint8_t *req, uint16_t len) {
    if (t != PL_CFG_XPORT_BLE || len < 2 || req[1] != PL_CFG_HOST_OP_SET_PHONE_CONTROL) {
        return false;
    }
    return len < 5 || req[4] != 0;
}

// GET_INFO's op_mask as seen over `t`: BLE loses the USB-only ops.
static inline uint32_t pl_cfg_xport_op_mask(pl_cfg_transport_t t, uint32_t mask) {
    return t == PL_CFG_XPORT_BLE ? (mask & ~PL_CFG_BLE_DENIED_OP_MASK) : mask;
}

// Clamp a reply to the host's wLength (and the caller's buffer): the
// "min(wLength, size)" rule every IN request shares.
static inline uint16_t pl_cfg_clamp_reply(uint16_t have, uint16_t wLength, uint16_t cap) {
    uint16_t n = have;
    if (n > wLength) {
        n = wLength;
    }
    if (n > cap) {
        n = cap;
    }
    return n;
}

enum {
    PL_MBX_FREE = 0,
    PL_MBX_CLAIMED = 1,
    PL_MBX_PENDING = 2,
};

typedef struct {
    volatile uint8_t state;
    volatile uint8_t owner; // pl_cfg_transport_t, valid unless FREE
    volatile uint8_t kind;  // PL_CFG_REQ_IMPORT_PRESET / HOST_OP, valid unless FREE
    volatile uint16_t len;  // valid while PENDING
    volatile uint32_t gen;  // bumped at every commit; names one PENDING request
    volatile uint64_t claim_us; // when the current CLAIMED was taken
} pl_mbx_t;

// A CLAIMED mailbox older than this is presumed abandoned (the host started an
// OUT, never finished it, and moved on -- the router only sees SETUPs for its
// own interface, so it cannot observe "next request went elsewhere"). A new
// try_claim then takes it over. Must exceed the slowest legitimate fill: a
// 1 KB USB control OUT is ms; a BLE reassembly is hundreds of ms.
#define PL_MBX_CLAIM_TIMEOUT_US 5000000ull

static inline void pl_mbx_init(pl_mbx_t *m) {
    uint32_t irq = pl_cfg_irq_save();
    m->state = PL_MBX_FREE;
    m->len = 0;
    m->gen = 0;
    m->claim_us = 0;
    pl_cfg_irq_restore(irq);
}

// Atomic test-and-set. False when another request holds the mailbox
// (CLAIMED or PENDING): STALL on USB, BUSY on BLE. `now_us` lets a CLAIMED
// mailbox older than PL_MBX_CLAIM_TIMEOUT_US be taken over (abandoned OUT).
// A PENDING mailbox is never stolen: the superloop owns it.
static inline bool pl_mbx_try_claim(pl_mbx_t *m, pl_cfg_transport_t owner, uint8_t kind, uint64_t now_us) {
    uint32_t irq = pl_cfg_irq_save();
    bool won = (m->state == PL_MBX_FREE) ||
               (m->state == PL_MBX_CLAIMED && now_us >= m->claim_us &&
                now_us - m->claim_us > PL_MBX_CLAIM_TIMEOUT_US);
    if (won) {
        m->owner = (uint8_t)owner;
        m->kind = kind;
        m->claim_us = now_us;
        m->state = PL_MBX_CLAIMED;
    }
    pl_cfg_irq_restore(irq);
    return won;
}

// The owner finished filling the buffer: CLAIMED -> PENDING. False if the
// claim is not (or no longer) this owner's, e.g. it was aborted by a reset.
static inline bool pl_mbx_commit(pl_mbx_t *m, pl_cfg_transport_t owner, uint16_t len) {
    uint32_t irq = pl_cfg_irq_save();
    bool ok = (m->state == PL_MBX_CLAIMED && m->owner == (uint8_t)owner);
    if (ok) {
        m->len = len;
        m->gen++;
        m->state = PL_MBX_PENDING;
    }
    pl_cfg_irq_restore(irq);
    return ok;
}

// True while `owner` still holds the CLAIMED mailbox (it may have been taken over
// after PL_MBX_CLAIM_TIMEOUT_US): check before every write into the buffer.
static inline bool pl_mbx_claimed_by(const pl_mbx_t *m, pl_cfg_transport_t owner) {
    return m->state == PL_MBX_CLAIMED && m->owner == (uint8_t)owner;
}

// Progress refresh (bead pico-link-br0j.1): the owner just accepted another OUT
// fragment, so the claim is alive -- restart its timeout clock. Lets a slow link
// (BLE write-with-response, up to ~1 s per fragment) fill a large OUT without the
// router giving the mailbox away at PL_MBX_CLAIM_TIMEOUT_US from the FIRST
// fragment. The transport bounds the gap per fragment and the total itself.
// True if the claim is still this owner's (and was refreshed).
static inline bool pl_mbx_refresh(pl_mbx_t *m, pl_cfg_transport_t owner, uint64_t now_us) {
    uint32_t irq = pl_cfg_irq_save();
    bool ok = (m->state == PL_MBX_CLAIMED && m->owner == (uint8_t)owner);
    if (ok && now_us > m->claim_us) {
        m->claim_us = now_us;
    }
    pl_cfg_irq_restore(irq);
    return ok;
}

// Drop an unfinished claim by `owner` (transfer aborted, bus reset, link
// dropped). Never touches a PENDING mailbox (the superloop owns it then) or
// another transport's claim. Returns true if a claim was dropped.
static inline bool pl_mbx_abort_owner(pl_mbx_t *m, pl_cfg_transport_t owner) {
    if (m->state != PL_MBX_CLAIMED) { // cheap unlocked pre-check; re-checked below
        return false;
    }
    uint32_t irq = pl_cfg_irq_save();
    bool drop = (m->state == PL_MBX_CLAIMED && m->owner == (uint8_t)owner);
    if (drop) {
        m->state = PL_MBX_FREE;
    }
    pl_cfg_irq_restore(irq);
    return drop;
}

// Transport reset (USB bus reset, LE disconnect): drop whatever `owner` has
// in the mailbox, filling or already PENDING -- the old configd_reset cleared
// `pending` unconditionally. Never touches the other transport's request.
static inline bool pl_mbx_drop_owner(pl_mbx_t *m, pl_cfg_transport_t owner) {
    uint32_t irq = pl_cfg_irq_save();
    bool drop = (m->state != PL_MBX_FREE && m->owner == (uint8_t)owner);
    if (drop) {
        m->state = PL_MBX_FREE;
    }
    pl_cfg_irq_restore(irq);
    return drop;
}

// Superloop side: is a request of `kind` waiting to be consumed?
static inline bool pl_mbx_pending_is(const pl_mbx_t *m, uint8_t kind) {
    return m->state == PL_MBX_PENDING && m->kind == kind;
}

// Superloop side, atomic: if a `kind` request is PENDING, return its length and
// generation. Pass the generation to pl_mbx_release().
static inline bool pl_mbx_pending_begin(const pl_mbx_t *m, uint8_t kind, uint16_t *len, uint32_t *gen) {
    uint32_t irq = pl_cfg_irq_save();
    bool ok = (m->state == PL_MBX_PENDING && m->kind == kind);
    if (ok) {
        *len = m->len;
        *gen = m->gen;
    }
    pl_cfg_irq_restore(irq);
    return ok;
}

// Superloop side: done with the buffer, PENDING -> FREE -- but only if it is
// still the SAME request (`gen` from pl_mbx_pending_begin). If a bus reset
// dropped it meanwhile and another claimant has since taken (or even committed)
// the mailbox, this is a no-op and must not free the other claimant's request.
// Returns true if it freed.
static inline bool pl_mbx_release(pl_mbx_t *m, uint32_t gen) {
    uint32_t irq = pl_cfg_irq_save();
    bool ok = (m->state == PL_MBX_PENDING && m->gen == gen);
    if (ok) {
        m->state = PL_MBX_FREE;
    }
    pl_cfg_irq_restore(irq);
    return ok;
}

// --- GET_INFO esp fields (bead pico-link-l9py.3) ---
//
// Maps the firmware's ESP32 version state to the info_ver 8 wire fields. The
// `ver_state` numbers mirror pl_esp_ver_state_t in bt_transport_esp32.h
// (cfg_router.c static-asserts that on boards that have it).
#define PL_CFG_ESP_VER_UNKNOWN   0
#define PL_CFG_ESP_VER_OK        1
#define PL_CFG_ESP_VER_NO_BANNER 2
// Wire values of GET_INFO esp_state (4/5 reserved for pico-link-zj1c.23).
#define PL_CFG_ESP_STATE_NONE      0
#define PL_CFG_ESP_STATE_READING   1
#define PL_CFG_ESP_STATE_OK        2
#define PL_CFG_ESP_STATE_NO_REPORT 3

// `ver` is the NUL-terminated 32-byte source buffer (ignored unless OK); `out`
// is zero-filled and gets the version only for state OK. Length is
// strnlen(ver, 31), so bytes after the NUL are never copied.
static inline void pl_cfg_info_esp_fields(bool has_esp, int ver_state, const char ver[32], uint8_t *state, uint8_t *len, uint8_t out[32]) {
    for (int i = 0; i < 32; i++) {
        out[i] = 0;
    }
    *len = 0;
    if (!has_esp) {
        *state = PL_CFG_ESP_STATE_NONE;
        return;
    }
    switch (ver_state) {
    case PL_CFG_ESP_VER_UNKNOWN:
        *state = PL_CFG_ESP_STATE_READING;
        return;
    case PL_CFG_ESP_VER_OK: {
        uint8_t n = 0;
        while (n < 31 && ver[n] != '\0') {
            out[n] = (uint8_t)ver[n];
            n++;
        }
        *len = n;
        *state = PL_CFG_ESP_STATE_OK;
        return;
    }
    default:
        *state = PL_CFG_ESP_STATE_NO_REPORT;
        return;
    }
}

#endif // PICO_LINK_CFG_ROUTER_LOGIC_H
