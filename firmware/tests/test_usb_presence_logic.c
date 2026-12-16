// Bead pico-link-dag6.1: the USB personality swap state machine.
//
// Build + run:
//   cc -std=c11 -I firmware/src firmware/tests/test_usb_presence_logic.c \
//      -o /tmp/test_usb_presence_logic && /tmp/test_usb_presence_logic
#include <assert.h>
#include <stdio.h>

#include "usb_presence_logic.h"

#define MS 1000ull

int main(void) {
    pl_pres_t p;
    pl_pres_init(&p);
    assert(!p.hidden && !p.detached && p.swaps == 0);

    // Already presented: asking for presented does nothing.
    assert(!pl_pres_begin(&p, false, 0));
    assert(pl_pres_step(&p, 10000 * MS) == PL_PRES_STEP_NONE);

    // Hide: detaches immediately, personality unchanged until settle.
    assert(pl_pres_begin(&p, true, 1000 * MS));
    assert(p.detached && !p.hidden);
    assert(pl_pres_step(&p, 1000 * MS) == PL_PRES_STEP_NONE);
    assert(pl_pres_step(&p, 1000 * MS + PL_USB_PRESENCE_SETTLE_US - 1) == PL_PRES_STEP_NONE);
    assert(!p.hidden); // never flips before the settle (host must not see a mix)

    // A second request mid-swap is refused, in either direction.
    assert(!pl_pres_begin(&p, true, 1100 * MS));
    assert(!pl_pres_begin(&p, false, 1100 * MS));

    // Settle elapsed: flip + attach, exactly once.
    assert(pl_pres_step(&p, 1000 * MS + PL_USB_PRESENCE_SETTLE_US) == PL_PRES_STEP_ATTACH);
    assert(p.hidden && !p.detached && p.swaps == 1);
    assert(pl_pres_step(&p, 99999 * MS) == PL_PRES_STEP_NONE);

    // Hidden: asking for hidden again is a no-op; present swaps back.
    assert(!pl_pres_begin(&p, true, 5000 * MS));
    assert(pl_pres_begin(&p, false, 5000 * MS));
    assert(pl_pres_step(&p, 5000 * MS + PL_USB_PRESENCE_SETTLE_US) == PL_PRES_STEP_ATTACH);
    assert(!p.hidden && p.swaps == 2);

    // Wrap-safe: a 64-bit clock never wraps in practice, but the compare is on
    // the difference, so a large absolute time is fine.
    assert(pl_pres_begin(&p, true, 0xFFFFFFFF00000000ull));
    assert(pl_pres_step(&p, 0xFFFFFFFF00000000ull + PL_USB_PRESENCE_SETTLE_US) == PL_PRES_STEP_ATTACH);
    assert(p.hidden);

    printf("test_usb_presence_logic: OK\n");
    return 0;
}
