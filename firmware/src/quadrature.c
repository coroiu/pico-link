#include "quadrature.h"

// Index: prev<<2 | next. Same table as the pico-link-hw reference decoder.
static const int8_t TABLE[16] = {0, -1, 1, 0, 1, 0, 0, -1, -1, 0, 0, 1, 0, 1, -1, 0};

void pl_quad_init(pl_quad_t *q, uint8_t ab) {
    q->ab = (uint8_t)(ab & 3);
    q->acc = 0;
    q->invalid = 0;
}

int pl_quad_feed(pl_quad_t *q, uint8_t ab) {
    ab &= 3;
    if (ab == q->ab) {
        return 0;
    }
    if ((ab ^ q->ab) == 3) {
        q->invalid++;
    } else {
        q->acc = (int8_t)(q->acc + TABLE[(q->ab << 2) | ab]);
    }
    q->ab = ab;
    if (q->acc >= PL_QUAD_STEPS_PER_DETENT) {
        q->acc = (int8_t)(q->acc - PL_QUAD_STEPS_PER_DETENT);
        return 1;
    }
    if (q->acc <= -PL_QUAD_STEPS_PER_DETENT) {
        q->acc = (int8_t)(q->acc + PL_QUAD_STEPS_PER_DETENT);
        return -1;
    }
    return 0;
}
