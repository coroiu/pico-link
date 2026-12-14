// Host test for src/acl_retry_logic.h (bead pico-link-g40i.5).
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_acl_retry_logic.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "acl_retry_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

// Runs the schedule with each attempt taking `attempt_ms` to fail again.
// Returns the number of retries; *last_ms is when the last one fired.
static int run(uint16_t slots, uint32_t attempt_ms, uint32_t *last_ms) {
    uint32_t elapsed = 0;
    int n = 0;
    *last_ms = 0;
    for (;;) {
        uint32_t delay = pl_acl_retry_delay_ms(elapsed, slots);
        if (delay == 0) return n;
        CHECK(delay >= PL_ACL_RETRY_MIN_GAP_MS);
        elapsed += delay;
        *last_ms = elapsed;
        elapsed += attempt_ms;
        CHECK(++n < 20);
    }
}

int main(void) {
    uint32_t last;
    // Default 20 s supervision: the whole schedule, last retry past it.
    CHECK(pl_acl_retry_delay_ms(0, 0x7D00) == 1500);
    CHECK(run(0x7D00, 50, &last) == 7 && last == 23000);
    CHECK(run(0, 50, &last) == 7 && last == 23000); // unknown = default
    // Slow failures skip slots but still end past supervision.
    CHECK(run(0x7D00, 3000, &last) >= 3 && last >= 20000 && last <= 25000);
    // 5 s supervision (8000 slots): capped at 10 s.
    CHECK(run(8000, 50, &last) == 4 && last == 8000);
    // Longer supervision than the schedule: ends at its end.
    CHECK(run(0xFFFF, 50, &last) == 7 && last == 23000);
    CHECK(pl_acl_retry_delay_ms(23000, 0x7D00) == 0);
    CHECK(pl_acl_retry_delay_ms(1000000, 0x7D00) == 0);
    printf("test_acl_retry_logic: %d checks OK\n", g_checks);
    return 0;
}
