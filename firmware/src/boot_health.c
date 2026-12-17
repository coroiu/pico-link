// Boot health record (bead pico-link-f1rf.10). See boot_health.h.
//
// The record lives in `.uninitialized_data` (NOLOAD, not zeroed by crt0), the
// same mechanism panic_recorder.c / watchdog_sup.c use, so it survives a
// watchdog reset. After a power cycle SRAM is undefined: the magic and its
// complement then fail (probability of a false pass 2^-64), the record reads as
// invalid and nothing counts. A clean reboot (user, trial, update) is also
// watchdog_reboot(0,0,0), so the record survives it too, but no panic record is
// pending then and the streak resets to 0.
#include <stdint.h>

#include "pico/stdlib.h"

#include "boot_health.h"
#include "panic_recorder.h"
#include "usb_class_logic.h"
#include "usb_pump.h"

#define PL_BH_MAGIC 0x42484c54u // "BHLT"

typedef struct {
    uint32_t magic;
    uint32_t magic_inv;
    uint32_t uptime_s;
    uint8_t class_run;
    uint8_t early_crashes;
    uint8_t pad[2];
} pl_bh_t;

static volatile pl_bh_t __attribute__((section(".uninitialized_data.pl_boot_health"))) s_bh;
static uint32_t s_base_us;
static uint32_t s_last_s;

bool pl_boot_health_begin(void) {
    pl_uc_prev_boot_t prev = {0};
    if (s_bh.magic == PL_BH_MAGIC && s_bh.magic_inv == ~PL_BH_MAGIC) {
        prev.valid = true;
        prev.class_run = s_bh.class_run;
        prev.early_crashes = s_bh.early_crashes;
        prev.uptime_s = s_bh.uptime_s;
    }
    const bool panic = pl_panic_record_pending();
    const pl_uc_crash_t c = pl_uc_crash_eval(&prev, panic);
    if (pl_uc_run_hires_offered(prev.class_run) && panic) {
        pl_log("boot_health: 96 kHz boot crashed after %us (record %s), early streak %u%s\r\n", (unsigned)prev.uptime_s,
               prev.valid ? "valid" : "invalid", (unsigned)c.early_crashes, c.revert ? " -> REVERT: 96 kHz off, class kept" : "");
    }
    s_base_us = time_us_32();
    s_last_s = 0;
    s_bh.uptime_s = 0;
    s_bh.class_run = 0;
    // A revert starts the next streak from zero.
    s_bh.early_crashes = c.revert ? 0u : c.early_crashes;
    s_bh.magic_inv = ~PL_BH_MAGIC;
    s_bh.magic = PL_BH_MAGIC;
    return c.revert;
}

void pl_boot_health_set_class(unsigned class_run) {
    s_bh.class_run = (uint8_t)class_run;
}

void pl_boot_health_tick(void) {
    const uint32_t s = (uint32_t)(time_us_32() - s_base_us) / 1000000u;
    if (s != s_last_s) { // time_us_32 wraps at ~71 min; the delta math stays correct, the count just wraps
        s_last_s = s;
        s_bh.uptime_s = s;
    }
}
