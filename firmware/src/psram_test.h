// Bead pico-link-24wp.9: PSRAM bring-up test hook (design
// .planning/design/2026-12-06-psram-bringup.md sec 4 task 4 / sec 5 T2-T4).
// Compiled ONLY with -DPL_PSRAM_TEST=ON (which requires PL_DEBUG_REMOTE=ON);
// absent from normal builds. Commands arrive over the debug CDC console as
// "PSRAM TEST|BENCH|FLASH|STRESS <period_ms> <seconds>". debug_remote.c only
// stages the line; the work runs from the superloop via pl_psram_test_poll(),
// outside the USB lock.
#ifndef PL_PSRAM_TEST_H
#define PL_PSRAM_TEST_H

#include <stdbool.h>

// Stages a command (the text after "PSRAM "). Returns false if one is already
// pending. Safe from debug_remote's poll (thread context).
bool pl_psram_test_request(const char *args);

// Runs a staged command / the stress timer. Call every superloop iteration.
void pl_psram_test_poll(void);

#endif
