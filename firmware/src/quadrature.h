// Pure quadrature-decoder state machine for the custom board's rotary
// encoder (bead pico-link-8fn1). No pico-sdk dependency so it builds and is
// tested on the host (tests/test_quadrature.c).
//
// Part: Alps EC11E18244AU, 36 detents / 18 pulses per turn = 4 transitions
// per pulse, 2 transitions ("steps") per detent. Reference decoder:
// pico-link-hw firmware/src/test_input.c.
#ifndef PICO_LINK_QUADRATURE_H
#define PICO_LINK_QUADRATURE_H

#include <stdint.h>

#define PL_QUAD_STEPS_PER_DETENT 2

typedef struct {
    uint8_t ab;       // last sampled (A<<1 | B)
    int8_t acc;       // signed steps not yet converted to a detent
    uint32_t invalid; // both channels changed between samples (diagnostic)
} pl_quad_t;

void pl_quad_init(pl_quad_t *q, uint8_t ab);

// Feed one raw sample of (A<<1 | B). Returns the number of detents completed
// by this sample: +1, -1 or 0. Steps in the positive direction (table below)
// are +1. Bounce that reverses within a detent cancels in `acc`; an invalid
// double-channel jump is counted and ignored (direction unknowable).
int pl_quad_feed(pl_quad_t *q, uint8_t ab);

#endif
