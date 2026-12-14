// Orphan ACL: the controller holds a link the host has no hci_connection_t for,
// after which every Create_Connection fails with 0x0b until the radio is reset
// (bead pico-link-g40i.5, design section 7). bt.c detects it and sends a raw
// HCI Disconnect. Pure decisions, host-tested (tests/test_bt_orphan_logic.c).
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define PL_ORPHAN_RETRY_MS 10u
#define PL_ORPHAN_MAX_TRIES 50u
#define PL_ORPHAN_LINK_TYPE_ACL 1u // HCI Connection_Complete Link_Type

typedef enum {
    PL_CONN_FAILED, // status != 0
    PL_CONN_UP,     // the host has a struct for it (or it is not an ACL)
    PL_CONN_ORPHAN, // ACL came up in the controller only
} pl_conn_kind_t;

// `handle_known`: hci_connection_for_handle(handle) != NULL, read after hci.c
// has processed the event.
static inline pl_conn_kind_t pl_conn_classify(uint8_t status, uint8_t link_type, bool handle_known) {
    if (status != 0) {
        return PL_CONN_FAILED;
    }
    if (link_type == PL_ORPHAN_LINK_TYPE_ACL && !handle_known) {
        return PL_CONN_ORPHAN;
    }
    return PL_CONN_UP;
}

// The one orphan being cleared (the latest, if a second ever appears).
typedef struct {
    bool pending; // not yet seen to disconnect
    uint16_t handle;
    uint32_t found_ms;
    uint32_t tries; // failed attempts to send since the last (re)start
} pl_orphan_t;

static inline void pl_orphan_found(pl_orphan_t *o, uint16_t handle, uint32_t now_ms) {
    o->pending = true;
    o->handle = handle;
    o->found_ms = now_ms;
    o->tries = 0;
}

typedef enum {
    PL_ORPHAN_IDLE,    // nothing to do
    PL_ORPHAN_SEND,    // send HCI Disconnect now
    PL_ORPHAN_WAIT,    // command buffer busy: try again in PL_ORPHAN_RETRY_MS
    PL_ORPHAN_GIVE_UP, // out of tries; stays pending so a later 0x0b resends
} pl_orphan_step_t;

static inline pl_orphan_step_t pl_orphan_step(pl_orphan_t *o, bool can_send) {
    if (!o->pending) {
        return PL_ORPHAN_IDLE;
    }
    if (can_send) {
        return PL_ORPHAN_SEND;
    }
    if (++o->tries >= PL_ORPHAN_MAX_TRIES) {
        return PL_ORPHAN_GIVE_UP;
    }
    return PL_ORPHAN_WAIT;
}

// True if this Disconnection_Complete cleared the orphan; *ms is how long it
// took. A failed disconnect (status != 0) clears nothing.
static inline bool pl_orphan_disconnected(pl_orphan_t *o, uint8_t status, uint16_t handle, uint32_t now_ms,
                                          uint32_t *ms) {
    if (!o->pending || status != 0 || handle != o->handle) {
        return false;
    }
    o->pending = false;
    *ms = now_ms - o->found_ms;
    return true;
}

// A link with a host struct came up on `handle`: the controller reused it, so
// the remembered orphan is gone and must not be disconnected.
static inline void pl_orphan_handle_reused(pl_orphan_t *o, uint16_t handle) {
    if (handle == o->handle) {
        o->pending = false;
    }
}
