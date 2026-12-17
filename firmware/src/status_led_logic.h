// The headless board's LED patterns (design
// .planning/design/2026-12-14-bootsel-button.md sec 5), pure so the host can
// test them (tests/test_status_led_logic.c).
#ifndef PL_STATUS_LED_LOGIC_H
#define PL_STATUS_LED_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#include "pico_link_ui.h"

typedef struct {
    uint8_t cue;      // PL_LED_CUE_*
    uint64_t start_us;
} pl_led_cue_state_t;

static inline bool pl_led_base_on(uint8_t base, bool streaming, bool connected, uint64_t now_us) {
    if (base == PL_LED_BASE_PHONE_ASKING) {
        // Bead l838.22.3 (UX 2026-12-17 3.1): a phone is asking to pair. Dark, a
        // double flash per second (100 on, 100 off, 100 on, 700 off): 20% duty,
        // unlike any status pattern, outranks every base.
        const uint64_t t = now_us % 1000000u;
        return t < 100000u || (t >= 200000u && t < 300000u);
    }
    if (base == PL_LED_BASE_PAIRING) {
        return now_us % 250000u < 125000u;
    }
    if (base == PL_LED_BASE_VOICE) {
        const uint64_t t = now_us % 2000000u;
        return !(t < 100000u || (t >= 200000u && t < 300000u));
    }
    if (streaming) {
        return true;
    }
    if (connected) {
        return now_us % 2000000u >= 100000u;
    }
    return now_us % 1000000u < 500000u;
}

// Whether the cue currently inverts the base pattern.
static inline bool pl_led_cue_inverts(const pl_led_cue_state_t *c, uint64_t now_us) {
    uint32_t n, on_us, off_us;
    if (c->cue == PL_LED_CUE_ACK_SINGLE) {
        n = 1, on_us = 100000u, off_us = 100000u;
    } else if (c->cue == PL_LED_CUE_ACK_DOUBLE) {
        n = 2, on_us = 100000u, off_us = 100000u;
    } else if (c->cue == PL_LED_CUE_ACK_HOLD) {
        n = 1, on_us = 300000u, off_us = 100000u;
    } else if (c->cue == PL_LED_CUE_REJECT) {
        n = 3, on_us = 80000u, off_us = 80000u;
    } else if (c->cue >= PL_LED_CUE_VALUE_BASE) {
        n = c->cue - PL_LED_CUE_VALUE_BASE, on_us = 150000u, off_us = 150000u;
    } else {
        return false;
    }
    const uint64_t t = now_us - c->start_us;
    return t < (uint64_t)n * (on_us + off_us) && t % (on_us + off_us) < on_us;
}

// A new cue replaces the running one.
static inline bool pl_led_level(pl_led_cue_state_t *c, uint8_t new_cue, uint8_t base, bool streaming, bool connected,
                                uint64_t now_us) {
    if (new_cue != PL_LED_CUE_NONE) {
        c->cue = new_cue;
        c->start_us = now_us;
    }
    return pl_led_base_on(base, streaming, connected, now_us) != pl_led_cue_inverts(c, now_us);
}

#endif // PL_STATUS_LED_LOGIC_H
