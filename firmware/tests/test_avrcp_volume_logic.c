// Host test for src/avrcp_volume_logic.h (bead pico-link-oql6).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_avrcp_volume_logic.c \
//      -o /tmp/test_avrcp_volume_logic && /tmp/test_avrcp_volume_logic
#include <stdio.h>
#include <stdlib.h>

#include "avrcp_volume_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

#define T PL_AVRCP_VOLUME_SET_TIMEOUT_US

static void send(pl_avrcp_vol_t *s, uint8_t level, bool accepted, uint64_t now) {
    CHECK(pl_avrcp_vol_next(s, true, level, now) == PL_AVRCP_VOL_SEND);
    CHECK(s->level == level);
    pl_avrcp_vol_sent(s, accepted, now);
}

// Runs a silent sink for a long time; returns how many re-sends happened.
static int drain(pl_avrcp_vol_t *s, uint64_t now, bool accepted, int *give_ups) {
    int sends = 0;
    *give_ups = 0;
    for (int tick = 0; tick < 1000; tick++, now += 100000) {
        if (pl_avrcp_vol_busy(s, now)) continue;
        pl_avrcp_vol_action_t a = pl_avrcp_vol_next(s, false, 0, now);
        if (a == PL_AVRCP_VOL_SEND) {
            sends++;
            pl_avrcp_vol_sent(s, accepted, now);
        } else if (a == PL_AVRCP_VOL_GIVE_UP) {
            (*give_ups)++;
        }
    }
    return sends;
}

int main(void) {
    pl_avrcp_vol_t s;
    int give_ups;

    // Answered: nothing is re-sent.
    pl_avrcp_vol_reset(&s);
    send(&s, 40, true, 0);
    CHECK(pl_avrcp_vol_busy(&s, T - 1));
    CHECK(pl_avrcp_vol_response(&s, PL_AVRCP_CTYPE_ACCEPTED) == PL_AVRCP_VOL_RSP_ACCEPTED);
    CHECK(!pl_avrcp_vol_busy(&s, 1));
    CHECK(drain(&s, 1, true, &give_ups) == 0 && give_ups == 0);

    // Silent sink: bounded, same value, one give-up. Same if BTstack refuses.
    for (int accepted = 0; accepted <= 1; accepted++) {
        pl_avrcp_vol_reset(&s);
        send(&s, 40, accepted, 0);
        CHECK(drain(&s, 0, accepted, &give_ups) == PL_AVRCP_VOLUME_MAX_RETRIES);
        CHECK(give_ups == 1 && s.level == 40);
    }

    // A newer value replaces the timed-out one and gets a full budget.
    pl_avrcp_vol_reset(&s);
    send(&s, 40, true, 0);
    CHECK(pl_avrcp_vol_next(&s, false, 0, T) == PL_AVRCP_VOL_SEND);
    pl_avrcp_vol_sent(&s, true, T);
    send(&s, 50, true, 2 * T);
    CHECK(drain(&s, 2 * T, true, &give_ups) == PL_AVRCP_VOLUME_MAX_RETRIES);
    CHECK(s.level == 50);

    // Headphone change while in flight: gate holds, then no re-send.
    pl_avrcp_vol_reset(&s);
    send(&s, 40, true, 0);
    pl_avrcp_vol_sink_changed(&s);
    CHECK(pl_avrcp_vol_busy(&s, 1));
    CHECK(drain(&s, 0, true, &give_ups) == 0 && give_ups == 1);
    // ...and a later value is retried as usual.
    send(&s, 60, true, 0);
    CHECK(drain(&s, 0, true, &give_ups) == PL_AVRCP_VOLUME_MAX_RETRIES);

    // A late response does not discard a newer, never-sent value.
    pl_avrcp_vol_reset(&s);
    send(&s, 70, false, 0);
    CHECK(pl_avrcp_vol_response(&s, PL_AVRCP_CTYPE_ACCEPTED) == PL_AVRCP_VOL_RSP_OTHER);
    CHECK(pl_avrcp_vol_next(&s, false, 0, T) == PL_AVRCP_VOL_SEND);

    // REJECTED and NOT_IMPLEMENTED are answers: refused, nothing re-sent.
    const uint8_t refusals[] = {PL_AVRCP_CTYPE_REJECTED, PL_AVRCP_CTYPE_NOT_IMPLEMENTED};
    for (int i = 0; i < 2; i++) {
        pl_avrcp_vol_reset(&s);
        send(&s, 40, true, 0);
        CHECK(pl_avrcp_vol_response(&s, refusals[i]) == PL_AVRCP_VOL_RSP_REFUSED);
        CHECK(drain(&s, 1, true, &give_ups) == 0 && give_ups == 0);
    }

    // Anything else (INTERIM) leaves the SET unanswered.
    pl_avrcp_vol_reset(&s);
    send(&s, 40, true, 0);
    CHECK(pl_avrcp_vol_response(&s, 0x0F) == PL_AVRCP_VOL_RSP_OTHER);
    CHECK(pl_avrcp_vol_busy(&s, 1));
    CHECK(drain(&s, 0, true, &give_ups) == PL_AVRCP_VOLUME_MAX_RETRIES && give_ups == 1);

    // Nothing in flight (never sent, or already answered): no verdict.
    pl_avrcp_vol_reset(&s);
    CHECK(pl_avrcp_vol_response(&s, PL_AVRCP_CTYPE_ACCEPTED) == PL_AVRCP_VOL_RSP_OTHER);
    send(&s, 40, true, 0);
    CHECK(pl_avrcp_vol_response(&s, PL_AVRCP_CTYPE_REJECTED) == PL_AVRCP_VOL_RSP_REFUSED);
    CHECK(pl_avrcp_vol_response(&s, PL_AVRCP_CTYPE_ACCEPTED) == PL_AVRCP_VOL_RSP_OTHER);

    printf("PASS: %d checks\n", g_checks);
    return 0;
}
