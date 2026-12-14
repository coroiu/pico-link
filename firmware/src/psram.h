// Bead pico-link-24wp.9: PSRAM (APS6404L, QMI chip select 1, GPIO47) bring-up
// and the fixed art region table. Design of record:
// .planning/design/2026-12-06-psram-bringup.md (Ada). Both boards carry the
// same part on the same pin, so one init path serves both.
//
// RULES (design D4-D7, sec 3.4; do not relax without a new design):
//  - Thread context only, and ONLY from the core0 superloop. Never from an IRQ
//    handler, never from core1, never while a flash write is in flight.
//  - Only the UNCACHED no-allocate alias (0x15000000) is ever exposed, so
//    PSRAM data can never evict flash lines from the shared 16 KB XIP cache
//    and there are no dirty lines to go stale.
//  - PSRAM is deliberately NOT declared in FLASH_DEVINFO, so pico-sdk restores
//    our M1 timing/format registers after every flash write and the ROM never
//    sends a flash XIP-exit to the chip.
//  - If init fails there is NO fallback: pl_psram_ok() is false, every region
//    accessor returns NULL, art is disabled. Nothing else depends on PSRAM.
#ifndef PL_PSRAM_H
#define PL_PSRAM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define PL_PSRAM_SIZE_BYTES (8u * 1024u * 1024u)
// QMI window for chip select 1, UNCACHED + no-allocate alias
// (XIP_NOCACHE_NOALLOC_BASE 0x14000000 + 16 MB).
#define PL_PSRAM_UNCACHED_BASE 0x15000000u

// Fixed region table (design D6). Sized for the largest face (Cover 320x240),
// reused by every style. A new consumer adds a named row, it does not malloc.
typedef enum {
    PL_PSRAM_ART0 = 0,  // art buffer A, 320 x 240 x 3 = 230,400 B
    PL_PSRAM_ART1,      // art buffer B, same
    PL_PSRAM_FRAME666,  // buffered-frame wire bytes (ju78), 320 x 240 x 3 = 230,400 B
    PL_PSRAM_XFADE,     // cover transition (u4vc): two 320x240 666 slots, rows interleaved
    PL_PSRAM_REGION_COUNT
} pl_psram_region_t;

#define PL_PSRAM_ART0_OFFSET 0x000000u
#define PL_PSRAM_ART0_SIZE 230400u
#define PL_PSRAM_ART1_OFFSET 0x038400u
#define PL_PSRAM_ART1_SIZE 230400u
#define PL_PSRAM_FRAME666_OFFSET 0x070800u // end of ART1
#define PL_PSRAM_FRAME666_SIZE 230400u
#define PL_PSRAM_XFADE_OFFSET 0x0A8C00u // end of FRAME666
#define PL_PSRAM_XFADE_SIZE 460800u     // 2 slots x 320 x 240 x 3

typedef struct {
    bool ok;             // init succeeded and smoke test passed
    bool forced_fail;    // built with PL_PSRAM_FORCE_FAIL=1
    bool smoke_pass;
    uint8_t mf_id;       // read-ID bytes (0x0D / 0x5D expected)
    uint8_t kgd;
    uint8_t eid;
    uint8_t sck_mhz;     // PSRAM SCK in MHz (0 if not configured)
    uint32_t timing;     // QMI M1 timing word actually written
    uint32_t init_us;    // total pl_psram_init() duration
    const char *reason;  // NULL when ok, else short failure cause
} pl_psram_info_t;

// Runs the bring-up. Call ONCE from main(), before tusb_init(), before core1
// is launched and before any flash write. Returns pl_psram_ok(). On failure
// GPIO47 is returned to SIO output high and M1 is left unconfigured.
bool pl_psram_init(void);

// True only if init fully succeeded. This is the flag the now-playing code
// reads to decide whether art can be taken (false -> "takes no art").
bool pl_psram_ok(void);

const pl_psram_info_t *pl_psram_info(void);

// Uncached pointer to a region, or NULL if PSRAM is not usable / bad index.
uint8_t *pl_psram_region(pl_psram_region_t r);
size_t pl_psram_region_size(pl_psram_region_t r);

// Writes the one-line boot result via pl_log().
void pl_psram_log_boot_result(void);

#endif // PL_PSRAM_H
