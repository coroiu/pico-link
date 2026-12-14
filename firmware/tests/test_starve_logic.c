// Host test for src/starve_logic.h (bead pico-link-c533).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_starve_logic.c \
//      -o /tmp/test_starve_logic && /tmp/test_starve_logic
#include <stdio.h>
#include <stdlib.h>

#include "starve_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

#define TARGET 5760u
#define END 2880u

// The caller's half of the step, as pl_a2dp_fill() does it.
typedef struct {
    pl_starve_state_t st;
    uint32_t silent_ticks, events, starved_us;
    uint64_t now_us;
} sim_t;

static void call(sim_t *s, bool starved, uint32_t fill) {
    s->now_us += 100;
    pl_starve_result_t r = pl_starve_step(&s->st, starved, s->silent_ticks, fill, END, s->now_us);
    s->events += r.new_episode;
    s->starved_us += r.streak_us;
    s->silent_ticks = starved ? s->silent_ticks + 1 : 0;
}

int main(void) {
    CHECK(pl_starve_end_fill_bytes(TARGET) == END);

    // A healthy ring counts nothing.
    sim_t s = {0};
    for (int i = 0; i < 100; i++) {
        call(&s, false, TARGET);
    }
    CHECK(s.events == 0);
    CHECK(s.starved_us == 0);

    // One collapse with a slow refill: empty polls alternating with small
    // arrivals is one episode, however long it lasts.
    s = (sim_t){0};
    for (uint32_t fill = 0; fill < END; fill++) {
        call(&s, true, 0);
        call(&s, true, 0);
        call(&s, false, fill);
    }
    CHECK(s.events == 1);
    // starved_us covers only the starved streaks (2 calls, 200us each).
    CHECK(s.starved_us == 200u * END);
    CHECK(s.st.episode_open);

    // One byte short does not end it, the threshold does.
    call(&s, false, END - 1);
    CHECK(s.st.episode_open);
    call(&s, false, END);
    CHECK(!s.st.episode_open);
    CHECK(s.events == 1);

    // Running dry again after recovery is a second episode.
    call(&s, true, 0);
    CHECK(s.events == 2);
    CHECK(s.silent_ticks == 1);

    // Stream restart: the caller clears silent_ticks, the primed ring closes
    // the old episode, and the dead streak is not added to starved_us.
    uint32_t before = s.starved_us;
    s.silent_ticks = 0;
    s.now_us += 5000000;
    call(&s, false, TARGET);
    CHECK(!s.st.episode_open);
    CHECK(s.starved_us == before);
    call(&s, true, 0);
    CHECK(s.events == 3);

    printf("OK (%d checks)\n", g_checks);
    return 0;
}
