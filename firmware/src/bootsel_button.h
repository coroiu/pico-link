// The BOOTSEL button as a user button (design
// .planning/design/2026-12-14-bootsel-button.md). This is only the sampler:
// gestures and actions are core's. Built when PL_BOOTSEL_SAMPLER (board.h).
#ifndef PL_BOOTSEL_BUTTON_H
#define PL_BOOTSEL_BUTTON_H

#include <stdint.h>

#include "pico_link_ui.h"

// Takes a sample if one is due. Superloop (thread context) only: never from an
// IRQ or a BTstack callback.
void pl_bootsel_button_service(struct PlUi *ui, uint64_t now_us);

// The superloop's idle sleep until `deadline_us`, taking samples as they come
// due so that rates above the loop rate (BTNRATE stress) are reached.
void pl_bootsel_button_wait(struct PlUi *ui, uint64_t deadline_us);

#ifdef PL_DEBUG_REMOTE
// "BTNRATE <hz>" (0 = off, at most 1000): sets the rate, clears the statistics.
void pl_bootsel_button_set_rate(uint32_t hz);
// "BTNSTAT": logs the statistics since the last BTNRATE (or boot).
void pl_bootsel_button_log_stats(void);
#endif

#endif // PL_BOOTSEL_BUTTON_H
