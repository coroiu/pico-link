// When a requested GAP inquiry may start (bead pico-link-g40i.13). An inquiry
// under a live A2DP stream kills the CYW43439 controller, so it waits for the
// outbound page to resolve and for media to be suspended. Pure, so it is
// host-tested (tests/test_bt_scan_gate.c).
#pragma once

#include <stdbool.h>
#include <stdint.h>

// Give up if media has not stopped by now (the sink refuses SUSPEND).
#define PL_SCAN_QUIET_TIMEOUT_US 3000000ull
// Lets packets already handed to the controller leave before the inquiry.
#define PL_SCAN_SETTLE_US 300000ull
// How often one request is re-run after a stream start cut its inquiry short.
#define PL_SCAN_MAX_INTERRUPTS 2u

typedef struct {
    bool wanted; // a scan was asked for and its inquiry has not started
    bool had_to_wait;
    uint8_t interrupts;
    uint64_t wait_since_us;  // 0 = not waiting for media yet
    uint64_t quiet_since_us; // 0 = media not quiet
} pl_scan_gate_t;

typedef enum {
    PL_SCAN_GATE_IDLE,
    PL_SCAN_GATE_WAIT,
    PL_SCAN_GATE_START,
    PL_SCAN_GATE_GIVE_UP,
} pl_scan_gate_action_t;

static inline void pl_scan_gate_want(pl_scan_gate_t *g) {
    *g = (pl_scan_gate_t){.wanted = true};
}

static inline void pl_scan_gate_drop(pl_scan_gate_t *g) {
    g->wanted = false;
}

// A stream start cut the inquiry short. True if the request runs again.
static inline bool pl_scan_gate_interrupted(pl_scan_gate_t *g) {
    if (g->interrupts >= PL_SCAN_MAX_INTERRUPTS) {
        return false;
    }
    g->interrupts++;
    g->wanted = true;
    g->had_to_wait = true;
    g->wait_since_us = 0;
    g->quiet_since_us = 0;
    return true;
}

// Call every heartbeat. `busy`: an outbound page or an earlier inquiry is still
// running. `quiet`: no media is streaming or starting. START and GIVE_UP each
// end the request. `now_us` must be nonzero.
static inline pl_scan_gate_action_t pl_scan_gate_step(pl_scan_gate_t *g, uint64_t now_us, bool busy, bool quiet) {
    if (!g->wanted) {
        return PL_SCAN_GATE_IDLE;
    }
    if (busy) {
        g->wait_since_us = 0;
        g->quiet_since_us = 0;
        return PL_SCAN_GATE_WAIT;
    }
    if (g->wait_since_us == 0) {
        g->wait_since_us = now_us;
    }
    if (!quiet) {
        g->had_to_wait = true;
        g->quiet_since_us = 0;
        if (now_us - g->wait_since_us >= PL_SCAN_QUIET_TIMEOUT_US) {
            g->wanted = false;
            return PL_SCAN_GATE_GIVE_UP;
        }
        return PL_SCAN_GATE_WAIT;
    }
    if (g->quiet_since_us == 0) {
        g->quiet_since_us = now_us;
    }
    if (g->had_to_wait && now_us - g->quiet_since_us < PL_SCAN_SETTLE_US) {
        return PL_SCAN_GATE_WAIT;
    }
    g->wanted = false;
    return PL_SCAN_GATE_START;
}
