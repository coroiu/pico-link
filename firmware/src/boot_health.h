// Pico Link firmware -- boot health record for the Hi-res crash-revert (bead
// pico-link-f1rf.10, design .planning/design/2026-12-15-ldac-96khz.md sec 4).
// The decision rule is pure (usb_class_logic.h, host-tested); this file only
// owns the RAM record that carries "class run / uptime / early-crash streak"
// across a watchdog reset.
#ifndef PICO_LINK_BOOT_HEALTH_H
#define PICO_LINK_BOOT_HEALTH_H

#include <stdbool.h>

// Call once in main(), AFTER the log ring is up and BEFORE
// pl_persist_usb_class_boot() and pl_panic_report_and_clear(). Reads the
// previous boot's record and the panic scratch, rewrites the record for this
// boot, and returns true when the committed 96 kHz offer must be reverted.
bool pl_boot_health_begin(void);

// Record the class this boot enumerates as (after the class decision).
void pl_boot_health_set_class(unsigned class_run);

// Superloop: cheap, updates the recorded whole-second uptime when it changes.
void pl_boot_health_tick(void);

#endif
