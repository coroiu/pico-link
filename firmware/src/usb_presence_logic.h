// Pico Link firmware -- bead pico-link-dag6.1: the pure state machine behind
// swapping the USB personality (presented <-> hidden). No hardware, no
// TinyUSB: host-tested by tests/test_usb_presence_logic.c.
//
// Sequence (design 2026-12-16-usb-audio-hide-when-disconnected.md, "Swap
// sequence"): begin() -> the caller detaches (tud_disconnect) and clears stale
// audio state; after SETTLE_US of detach, step() flips the personality while
// the bus is detached (no host ever reads a mix of two descriptor sets) and
// tells the caller to attach (tud_connect). Policy (debounce, inhibits) is
// dag6.3, not here.
#ifndef PICO_LINK_USB_PRESENCE_LOGIC_H
#define PICO_LINK_USB_PRESENCE_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

// Proposed in the design; measured in the dag6.2 host gate.
#define PL_USB_PRESENCE_SETTLE_US 300000ull

typedef enum {
    PL_PRES_STEP_NONE = 0,
    PL_PRES_STEP_ATTACH, // personality was just flipped: call tud_connect()
} pl_pres_step_t;

typedef struct {
    bool hidden;       // the personality the descriptor callbacks serve
    bool detached;     // mid-swap: pull-up is down
    bool target_hidden;
    uint64_t detached_at_us;
    uint32_t swaps;    // completed swaps
} pl_pres_t;

static inline void pl_pres_init(pl_pres_t *p) {
    p->hidden = false; // boot presented (design P3)
    p->detached = false;
    p->target_hidden = false;
    p->detached_at_us = 0;
    p->swaps = 0;
}

// True when a swap to `want_hidden` starts now (caller must then detach).
// False when already there or a swap is in flight.
static inline bool pl_pres_begin(pl_pres_t *p, bool want_hidden, uint64_t now_us) {
    if (p->detached || p->hidden == want_hidden) {
        return false;
    }
    p->detached = true;
    p->target_hidden = want_hidden;
    p->detached_at_us = now_us;
    return true;
}

static inline pl_pres_step_t pl_pres_step(pl_pres_t *p, uint64_t now_us) {
    if (!p->detached || now_us - p->detached_at_us < PL_USB_PRESENCE_SETTLE_US) {
        return PL_PRES_STEP_NONE;
    }
    p->hidden = p->target_hidden; // flipped ONLY while detached
    p->detached = false;
    p->swaps++;
    return PL_PRES_STEP_ATTACH;
}

#endif // PICO_LINK_USB_PRESENCE_LOGIC_H
