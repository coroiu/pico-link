// Host test for src/quadrature.c (bead pico-link-8fn1).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_quadrature.c \
//      firmware/src/quadrature.c -o /tmp/test_quadrature && /tmp/test_quadrature
#include <stdio.h>
#include <stdlib.h>

#include "quadrature.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

// Gray sequence for the positive direction: 11 -> 01 -> 00 -> 10 -> 11
// (steps +1 each per TABLE). Negative is the reverse.
static const uint8_t FWD[4] = {3, 1, 0, 2};

static int run(pl_quad_t *q, const uint8_t *seq, int n) {
    int total = 0;
    for (int i = 0; i < n; i++) total += pl_quad_feed(q, seq[i]);
    return total;
}

static void test_direction(void) {
    pl_quad_t q;
    pl_quad_init(&q, 3);
    uint8_t seq[8];
    for (int i = 0; i < 8; i++) seq[i] = FWD[(i + 1) % 4];
    CHECK(run(&q, seq, 8) == 4); // 8 steps = 4 detents
    pl_quad_init(&q, 3);
    for (int i = 0; i < 8; i++) seq[i] = FWD[(4 - ((i + 1) % 4)) % 4];
    CHECK(run(&q, seq, 8) == -4);
}

static void test_detent(void) {
    pl_quad_t q;
    pl_quad_init(&q, 3);
    CHECK(pl_quad_feed(&q, 1) == 0); // 1 step: no detent
    CHECK(pl_quad_feed(&q, 0) == 1); // 2nd step: detent
    CHECK(pl_quad_feed(&q, 2) == 0);
    CHECK(pl_quad_feed(&q, 3) == 1);
    // full turn: 72 steps = 36 detents
    pl_quad_init(&q, 3);
    int total = 0;
    for (int i = 0; i < 72; i++) total += pl_quad_feed(&q, FWD[(i + 1) % 4]);
    CHECK(total == 36);
}

static void test_bounce(void) {
    pl_quad_t q;
    pl_quad_init(&q, 3);
    // chatter between 11 and 01 many times: net zero, no detent
    for (int i = 0; i < 20; i++) {
        CHECK(pl_quad_feed(&q, 1) == 0);
        CHECK(pl_quad_feed(&q, 3) == 0);
    }
    CHECK(q.acc == 0);
    // chatter then a real detent still yields exactly one
    int total = 0;
    total += pl_quad_feed(&q, 1);
    total += pl_quad_feed(&q, 3);
    total += pl_quad_feed(&q, 1);
    total += pl_quad_feed(&q, 0);
    CHECK(total == 1);
    // repeated samples of same state are inert
    CHECK(pl_quad_feed(&q, 0) == 0);
    CHECK(pl_quad_feed(&q, 0) == 0);
}

static void test_invalid(void) {
    pl_quad_t q;
    pl_quad_init(&q, 3);
    CHECK(pl_quad_feed(&q, 0) == 0); // 11 -> 00: both changed
    CHECK(q.invalid == 1);
    CHECK(q.acc == 0);
    CHECK(q.ab == 0);
    // decoding continues from the new state
    CHECK(pl_quad_feed(&q, 2) + pl_quad_feed(&q, 3) == 1);
}

int main(void) {
    test_direction();
    test_detent();
    test_bounce();
    test_invalid();
    printf("test_quadrature: %d checks passed\n", g_checks);
    return 0;
}
