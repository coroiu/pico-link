// Pico Link firmware -- bead pico-link-dag6.4: WHEN to hide or show the USB
// sound card. Pure (no hardware, no TinyUSB); host-tested by
// tests/test_usb_hide_policy_logic.c. The swap itself is usb_presence_logic.h.
//
// Rules (Andreas, 2026-12-16): setting default Off; present at boot and hide
// HIDE_AFTER after the headphones were last connected (boot counts as "last
// connected" so a boot with no headphones hides after HIDE_AFTER); present
// the moment the headphones connect; hide even if the host is playing;
// applies in every USB audio class; never more than one swap per MIN_DWELL;
// never hide with an uncommitted class trial; voice mode counts as connected.
#ifndef PICO_LINK_USB_HIDE_POLICY_LOGIC_H
#define PICO_LINK_USB_HIDE_POLICY_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#define PL_USB_HIDE_AFTER_US 30000000ull
#define PL_USB_HIDE_MIN_DWELL_US 5000000ull

typedef enum {
    PL_HIDEPOL_NONE = 0,
    PL_HIDEPOL_HIDE,
    PL_HIDEPOL_SHOW,
} pl_hidepol_action_t;

typedef struct {
    bool enabled;        // the "hide when no headphones" setting
    bool link_connected; // headphones connected (A2DP link CONNECTED; not ACL-up, not CONNECTING)
    bool voice_active;   // HFP voice mode: counts as connected
    bool trial_pending;  // 53wk class trial uncommitted: never hide
    bool blocked;        // reboot pending / ESP updater: start no swap
    bool hidden;         // the personality now served
    bool swapping;       // a swap is in flight
} pl_hidepol_in_t;

typedef struct {
    uint64_t away_since_us; // start of the current continuous not-connected stretch
    uint64_t last_swap_us;
    bool have_swap;
    bool prev_enabled;
    bool prev_away;
} pl_hidepol_t;

// `now_us` is boot time: the not-connected stretch starts here.
static inline void pl_hidepol_init(pl_hidepol_t *p, uint64_t now_us) {
    p->away_since_us = now_us;
    p->last_swap_us = 0;
    p->have_swap = false;
    p->prev_enabled = true; // already-on at boot is not a "just switched on" edge
    p->prev_away = true;
}

// Call when a requested swap was accepted (starts the dwell).
static inline void pl_hidepol_swap_started(pl_hidepol_t *p, uint64_t now_us) {
    p->last_swap_us = now_us;
    p->have_swap = true;
}

// Call every superloop pass. A non-NONE result is retried next pass until the
// caller's request is accepted and swap_started() is called.
static inline pl_hidepol_action_t pl_hidepol_decide(pl_hidepol_t *p, const pl_hidepol_in_t *in,
                                                    uint64_t now_us) {
    const bool away = !in->link_connected && !in->voice_active;
    if (!away) {
        p->prev_away = false;
    } else if (!p->prev_away) {
        p->away_since_us = now_us; // headphones just left: a blip shorter than HIDE_AFTER never hides
        p->prev_away = true;
    }
    if (in->enabled && !p->prev_enabled) {
        p->away_since_us = now_us; // just switched on: a full grace period, not an instant hide
    }
    p->prev_enabled = in->enabled;

    if (in->swapping || in->blocked) {
        return PL_HIDEPOL_NONE;
    }
    bool want_hidden;
    if (!in->enabled || !away) {
        want_hidden = false;
    } else if (now_us - p->away_since_us >= PL_USB_HIDE_AFTER_US) {
        want_hidden = in->trial_pending ? in->hidden : true; // a trial is never hidden
    } else {
        want_hidden = in->hidden; // inside the delay: hold
    }
    if (want_hidden == in->hidden) {
        return PL_HIDEPOL_NONE;
    }
    if (p->have_swap && now_us - p->last_swap_us < PL_USB_HIDE_MIN_DWELL_US) {
        return PL_HIDEPOL_NONE;
    }
    return want_hidden ? PL_HIDEPOL_HIDE : PL_HIDEPOL_SHOW;
}

#endif // PICO_LINK_USB_HIDE_POLICY_LOGIC_H
