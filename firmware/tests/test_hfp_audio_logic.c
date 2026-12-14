// Host test for src/hfp_audio_logic.h (bead pico-link-1q4u.6).
// cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_hfp_audio_logic.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "hfp_audio_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)
#define STEP(ev, flight) pl_hfp_audio_step(&m, PL_HFP_AUDIO_EV_##ev, flight)
#define IS(act, st) CHECK(a == PL_HFP_AUDIO_ACT_##act && m.state == PL_HFP_AUDIO_##st)

static pl_hfp_audio_machine_t m;
static pl_hfp_audio_act_t a;

static void reset(void) { m = (pl_hfp_audio_machine_t){0}; }
static void up(void) {
    reset();
    a = STEP(OPEN, false);
    a = STEP(UP, false);
}

int main(void) {
    // Normal open and close.
    reset();
    a = STEP(OPEN, false);   IS(ESTABLISH, OPENING);
    a = STEP(OPEN, false);   IS(NONE, OPENING);
    a = STEP(UP, false);     IS(NONE, ON);
    a = STEP(CLOSE, false);  IS(RELEASE, CLOSING);
    a = STEP(RELEASED, false); IS(NONE, OFF);
    CHECK(m.reason == PL_HFP_AUDIO_REASON_CLOSED && !m.want);

    // Headset-initiated audio while off is released, silently.
    reset();
    a = STEP(UP, false);     IS(RELEASE, CLOSING);
    CHECK(m.quiet && !m.want);
    a = STEP(RELEASED, false); IS(NONE, OFF);
    CHECK(m.quiet);
    // ... and open() during that release reopens afterwards.
    reset();
    a = STEP(UP, false);
    a = STEP(OPEN, false);   IS(NONE, CLOSING);
    CHECK(!m.quiet);
    a = STEP(RELEASED, false); IS(NONE, OFF);
    CHECK(m.want);

    // Close during codec negotiation aborts at once.
    reset();
    a = STEP(OPEN, false);
    a = STEP(CLOSE, false);  IS(ABORT, OFF);
    // Close with SCO setup in flight waits for the link, then releases it.
    reset();
    a = STEP(OPEN, false);
    a = STEP(CLOSE, true);   IS(NONE, CLOSING);
    a = STEP(UP, true);      IS(RELEASE, CLOSING);
    a = STEP(RELEASED, false); IS(NONE, OFF);
    // ... or ends if the setup fails.
    reset();
    a = STEP(OPEN, false);
    a = STEP(CLOSE, true);
    a = STEP(FAILED, false); IS(NONE, OFF);

    // Failure, timeout, remote release, link loss: all end OFF, no retry.
    reset();
    a = STEP(OPEN, false);
    a = STEP(FAILED, false); IS(ABORT, OFF);
    CHECK(m.reason == PL_HFP_AUDIO_REASON_FAILED && !m.want);
    reset();
    a = STEP(OPEN, false);
    a = STEP(TIMEOUT, false); IS(ABORT, OFF);
    a = STEP(UP, false);     IS(RELEASE, CLOSING); // late link is refused
    up();
    a = STEP(RELEASED, false); IS(NONE, OFF);
    CHECK(m.reason == PL_HFP_AUDIO_REASON_REMOTE && !m.want);
    up();
    a = STEP(SLC_DOWN, false); IS(DROP_SCO, OFF);
    CHECK(m.reason == PL_HFP_AUDIO_REASON_LINK_LOST);
    up();
    a = STEP(CLOSE, false);
    a = STEP(TIMEOUT, false); IS(DROP_SCO, OFF);
    up();
    a = STEP(CLOSE, false);
    a = STEP(OPEN, false);
    a = STEP(SLC_DOWN, false); IS(DROP_SCO, OFF);
    CHECK(!m.want);

    // Events while off do nothing.
    reset();
    a = STEP(CLOSE, false);    IS(NONE, OFF);
    a = STEP(RELEASED, false); IS(NONE, OFF);
    a = STEP(FAILED, false);   IS(NONE, OFF);
    a = STEP(SLC_DOWN, false); IS(NONE, OFF);

    // Inbound requests with two connection slots.
    CHECK(!pl_hfp_audio_inbound_allowed(false, true, false, false));
    CHECK(!pl_hfp_audio_inbound_allowed(false, false, false, true));
    CHECK(pl_hfp_audio_inbound_allowed(true, true, false, false));
    CHECK(!pl_hfp_audio_inbound_allowed(true, true, true, false));  // second device
    CHECK(pl_hfp_audio_inbound_allowed(true, false, true, true));   // headset SCO
    CHECK(!pl_hfp_audio_inbound_allowed(true, false, true, false)); // SCO, no HFP

    printf("OK test_hfp_audio_logic: %d checks\n", g_checks);
    return 0;
}
