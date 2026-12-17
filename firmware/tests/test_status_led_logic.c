// Bead pico-link-g40i.4: the LED base patterns and button cues.
//
// Build + run (firmware/include/pico_link_ui.h is cbindgen-generated):
//   cc -std=c11 -I firmware/include -I firmware/src \
//      firmware/tests/test_status_led_logic.c -o /tmp/test_status_led_logic \
//      && /tmp/test_status_led_logic
#include <assert.h>
#include <stdio.h>

#include "status_led_logic.h"

#define MS 1000u

// Number of separate inversions and the length of the last one, sampled each ms.
static int inversions(uint8_t cue, uint32_t *len_ms) {
    pl_led_cue_state_t c = {0};
    const uint64_t t0 = 10000000u;
    (void)pl_led_level(&c, cue, PL_LED_BASE_STATUS, true, true, t0);
    int n = 0;
    bool was = false;
    uint32_t len = 0;
    for (uint64_t t = t0; t < t0 + 3000u * MS; t += MS) {
        // Streaming base is solid on, so "off" means inverted.
        const bool inv = !pl_led_level(&c, PL_LED_CUE_NONE, PL_LED_BASE_STATUS, true, true, t);
        if (inv && !was) {
            n++;
            len = 0;
        }
        len += inv;
        was = inv;
    }
    if (len_ms) {
        *len_ms = len;
    }
    return n;
}

int main(void) {
    uint32_t len;
    assert(inversions(PL_LED_CUE_NONE, NULL) == 0);
    assert(inversions(PL_LED_CUE_ACK_SINGLE, &len) == 1 && len == 100);
    assert(inversions(PL_LED_CUE_ACK_DOUBLE, NULL) == 2);
    assert(inversions(PL_LED_CUE_ACK_HOLD, &len) == 1 && len == 300);
    assert(inversions(PL_LED_CUE_REJECT, &len) == 3 && len == 80);
    for (int v = 1; v <= 4; v++) {
        assert(inversions((uint8_t)(PL_LED_CUE_VALUE_BASE | v), NULL) == v);
    }

    // Status base: searching 1 Hz, connected mostly on, streaming solid.
    assert(pl_led_base_on(PL_LED_BASE_STATUS, false, false, 0));
    assert(!pl_led_base_on(PL_LED_BASE_STATUS, false, false, 500 * MS));
    assert(!pl_led_base_on(PL_LED_BASE_STATUS, false, true, 50 * MS));
    assert(pl_led_base_on(PL_LED_BASE_STATUS, false, true, 150 * MS));
    assert(pl_led_base_on(PL_LED_BASE_STATUS, true, true, 50 * MS));
    // Pairing 4 Hz and voice double off-blink override the status.
    assert(pl_led_base_on(PL_LED_BASE_PAIRING, true, true, 0));
    assert(!pl_led_base_on(PL_LED_BASE_PAIRING, true, true, 125 * MS));
    // Phone asking: continuous 8 Hz even blink (on 0-62.5, off 62.5-125 ms), whatever the
    // link is doing, for as long as it is held (checked 25 s in).
    for (int streaming = 0; streaming < 2; streaming++) {
        for (int connected = 0; connected < 2; connected++) {
            const bool s = streaming, c = connected;
            for (uint64_t base_us = 0; base_us <= 25u * 1000000u; base_us += 5u * 1000000u) {
                assert(pl_led_base_on(PL_LED_BASE_PHONE_ASKING, s, c, base_us));
                assert(pl_led_base_on(PL_LED_BASE_PHONE_ASKING, s, c, base_us + 62499));
                assert(!pl_led_base_on(PL_LED_BASE_PHONE_ASKING, s, c, base_us + 62500));
                assert(!pl_led_base_on(PL_LED_BASE_PHONE_ASKING, s, c, base_us + 124999));
                assert(pl_led_base_on(PL_LED_BASE_PHONE_ASKING, s, c, base_us + 125000));
            }
        }
    }
    // Not the 4 Hz Pairing strobe: 8 Hz flips at 62.5 ms where Pairing is still on.
    assert(pl_led_base_on(PL_LED_BASE_PAIRING, false, false, 100 * MS));
    assert(!pl_led_base_on(PL_LED_BASE_PHONE_ASKING, false, false, 100 * MS));
    assert(!pl_led_base_on(PL_LED_BASE_VOICE, true, true, 50 * MS));
    assert(pl_led_base_on(PL_LED_BASE_VOICE, true, true, 150 * MS));
    assert(!pl_led_base_on(PL_LED_BASE_VOICE, true, true, 250 * MS));
    assert(pl_led_base_on(PL_LED_BASE_VOICE, true, true, 1000 * MS));

    // A cue inverts an off base to on as well.
    pl_led_cue_state_t c = {0};
    assert(pl_led_level(&c, PL_LED_CUE_ACK_SINGLE, PL_LED_BASE_STATUS, false, false, 500 * MS));
    puts("test_status_led_logic: OK");
    return 0;
}
