// Bead pico-link-24wp.9: PSRAM bring-up test hook. See psram_test.h.
// Maps to design sec 5: TEST = T2a/T2b, FLASH = T2c, BENCH = T3 (a,b,c,d;
// (e) XIP stream FIFO NOT implemented), STRESS = the T4 load arm.
// Every figure is min/median/max over RUNS runs. Not run on hardware by this
// bead -- written blind against the design, treat the first run as a test of
// the test.
#include "psram_test.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "hardware/dma.h"
#include "hardware/flash.h"
#include "hardware/regs/addressmap.h"
#include "hardware/xip_cache.h"
#include "pico/flash.h"
#include "pico/stdlib.h"

#include "psram.h"
#include "st7789.h"
#include "usb_pump.h"
#include "watchdog_sup.h"
#include "hardware/watchdog.h"

#define RUNS 10
#define COPY_BYTES 153600u            // one 320x240 RGB565 image
#define CHUNK 6144u                   // 153600 = 25 * 6144, SRAM scratch
#define WRITE_BYTES 11264u            // small write per stress iteration
#define SCRATCH_FLASH_OFFSET (8u * 1024u * 1024u) // unused flash sector, T2c only

static char s_cmd[48];
static bool s_pending;
static uint8_t s_scratch[CHUNK];

// stress state
static bool s_stress_on;
static uint32_t s_stress_period_ms;
static uint64_t s_stress_end_us;
static uint64_t s_stress_next_us;
static uint32_t s_stress_iters;
static uint32_t s_stress_worst_us;

bool pl_psram_test_request(const char *args) {
    if (s_pending) return false;
    strncpy(s_cmd, args, sizeof s_cmd - 1);
    s_cmd[sizeof s_cmd - 1] = '\0';
    s_pending = true;
    return true;
}

// The hook blocks the superloop for seconds (TEST ~6 s) and
// pl_wdt_blackout_begin() is a stub, so the long loops feed the hardware
// watchdog themselves. Every 64K words is ~20 ms of PSRAM traffic.
#define FEED_MASK 0xFFFFu
static inline void feed(void) { watchdog_update(); }

static uint32_t pat(uint32_t i, uint32_t inv) { return ((i * 0x9e3779b1u) ^ (i >> 7)) ^ inv; }

static int cmp_u32(const void *a, const void *b) {
    uint32_t x = *(const uint32_t *)a, y = *(const uint32_t *)b;
    return (x > y) - (x < y);
}

static void report(const char *name, uint32_t bytes, uint32_t *us, int n) {
    qsort(us, (size_t)n, sizeof us[0], cmp_u32);
    // MB/s = bytes / us (1 MB = 1e6 B here; consistent with the design's units).
    pl_log("psram bench %s: min %lu us (%lu.%02lu MB/s) med %lu us (%lu.%02lu) max %lu us (%lu.%02lu)\r\n", name,
           (unsigned long)us[0], (unsigned long)(bytes / us[0]), (unsigned long)((bytes * 100u / us[0]) % 100u),
           (unsigned long)us[n / 2], (unsigned long)(bytes / us[n / 2]),
           (unsigned long)((bytes * 100u / us[n / 2]) % 100u), (unsigned long)us[n - 1],
           (unsigned long)(bytes / us[n - 1]), (unsigned long)((bytes * 100u / us[n - 1]) % 100u));
}

// ---- T2a / T2b -------------------------------------------------------------
static uint32_t full_pass(uint32_t inv) {
    volatile uint32_t *p = (volatile uint32_t *)PL_PSRAM_UNCACHED_BASE;
    const uint32_t words = PL_PSRAM_SIZE_BYTES / 4u;
    for (uint32_t i = 0; i < words; i++) {
        if (!(i & FEED_MASK)) feed();
        p[i] = pat(i, inv);
    }
    uint32_t bad = 0;
    for (uint32_t i = 0; i < words; i++) {
        if (!(i & FEED_MASK)) feed();
        if (p[i] != pat(i, inv)) {
            if (bad < 5) pl_log("psram TEST mismatch @%lu got %08lX want %08lX\r\n", (unsigned long)i * 4ul,
                               (unsigned long)p[i], (unsigned long)pat(i, inv));
            bad++;
        }
    }
    return bad;
}

static void run_test(void) {
    uint32_t bad = 0;
    for (int pass = 0; pass < 3; pass++) {
        feed();
        bad += full_pass(0);
        bad += full_pass(0xFFFFFFFFu);
    }
    pl_log("psram TEST T2a: 3 passes (pattern + inverse) over 8 MB, %lu mismatches %s\r\n", (unsigned long)bad,
           bad ? "FAIL" : "PASS");
    // T2b: walking ones, offsets 4, 8, ... 4 MB, unique word at each.
    volatile uint32_t *p = (volatile uint32_t *)PL_PSRAM_UNCACHED_BASE;
    uint32_t aliases = 0, n = 0;
    p[0] = 0xB16B00B5u;
    for (uint32_t off = 1; off < PL_PSRAM_SIZE_BYTES / 4u; off <<= 1, n++) p[off] = 0xC0DE0000u ^ off;
    for (uint32_t off = 1; off < PL_PSRAM_SIZE_BYTES / 4u; off <<= 1) {
        if (p[off] != (0xC0DE0000u ^ off)) aliases++;
    }
    if (p[0] != 0xB16B00B5u) aliases++;
    pl_log("psram TEST T2b: %lu offsets, %lu aliases %s\r\n", (unsigned long)n, (unsigned long)aliases,
           aliases ? "FAIL" : "PASS");
}

// ---- T2c -------------------------------------------------------------------
static void flash_scratch_op(void *unused) {
    (void)unused;
    uint8_t page[FLASH_PAGE_SIZE];
    memset(page, 0x5A, sizeof page);
    flash_range_erase(SCRATCH_FLASH_OFFSET, FLASH_SECTOR_SIZE);
    flash_range_program(SCRATCH_FLASH_OFFSET, page, sizeof page);
}

static uint32_t fill_region_pattern(pl_psram_region_t r, uint32_t inv) {
    volatile uint32_t *p = (volatile uint32_t *)pl_psram_region(r);
    uint32_t words = (uint32_t)pl_psram_region_size(r) / 4u;
    for (uint32_t i = 0; i < words; i++) {
        if (!(i & FEED_MASK)) feed();
        p[i] = pat(i, inv);
    }
    return words;
}

static uint32_t verify_region_pattern(pl_psram_region_t r, uint32_t inv) {
    volatile uint32_t *p = (volatile uint32_t *)pl_psram_region(r);
    uint32_t words = (uint32_t)pl_psram_region_size(r) / 4u, bad = 0;
    for (uint32_t i = 0; i < words; i++) {
        if (!(i & FEED_MASK)) feed();
        bad += (p[i] != pat(i, inv));
    }
    return bad;
}

static void run_flash(void) {
    fill_region_pattern(PL_PSRAM_ART0, 0x11111111u);
    pl_wdt_blackout_begin();
    int rc = flash_safe_execute(flash_scratch_op, NULL, 1000);
    pl_wdt_blackout_end();
    uint32_t bad1 = verify_region_pattern(PL_PSRAM_ART0, 0x11111111u);
    fill_region_pattern(PL_PSRAM_ART0, 0x22222222u);
    uint32_t bad2 = verify_region_pattern(PL_PSRAM_ART0, 0x22222222u);
    pl_log("psram FLASH T2c: flash_safe_execute rc=%d (0=ok), pre-write pattern mismatches %lu, fresh pattern mismatches %lu %s\r\n",
           rc, (unsigned long)bad1, (unsigned long)bad2, (rc == 0 && !bad1 && !bad2) ? "PASS" : "FAIL");
}

// ---- T3 --------------------------------------------------------------------
static uint32_t copy_in(const uint8_t *src) { // PSRAM -> SRAM scratch, memcpy
    uint64_t t = time_us_64();
    for (uint32_t off = 0; off < COPY_BYTES; off += CHUNK) {
        if (!(off & 0xFFFFu)) feed();
        memcpy(s_scratch, src + off, CHUNK);
    }
    return (uint32_t)(time_us_64() - t);
}

static uint32_t copy_out(uint8_t *dst) { // SRAM scratch -> PSRAM, memcpy
    uint64_t t = time_us_64();
    for (uint32_t off = 0; off < COPY_BYTES; off += CHUNK) {
        if (!(off & 0xFFFFu)) feed();
        memcpy(dst + off, s_scratch, CHUNK);
    }
    return (uint32_t)(time_us_64() - t);
}

static uint32_t dma_in(const uint8_t *src) { // PSRAM -> SRAM scratch, 32-bit DMA
    int ch = dma_claim_unused_channel(false);
    if (ch < 0) return 0;
    dma_channel_config c = dma_channel_get_default_config((uint)ch);
    channel_config_set_transfer_data_size(&c, DMA_SIZE_32);
    channel_config_set_read_increment(&c, true);
    channel_config_set_write_increment(&c, true);
    uint64_t t = time_us_64();
    for (uint32_t off = 0; off < COPY_BYTES; off += CHUNK) {
        dma_channel_configure((uint)ch, &c, s_scratch, src + off, CHUNK / 4u, true);
        uint64_t guard = time_us_64();
        while (dma_channel_is_busy((uint)ch) && time_us_64() - guard < 100000u) {
        }
    }
    uint32_t us = (uint32_t)(time_us_64() - t);
    dma_channel_abort((uint)ch);
    dma_channel_unclaim((uint)ch);
    return us;
}

static void run_frame_bench(void);

static void run_bench(void) {
    uint8_t *u = pl_psram_region(PL_PSRAM_ART0); // uncached
    // Cached alias of the same bytes: 0x11000000 + offset (uncached is 0x15000000).
    const uint8_t *cached = (const uint8_t *)((uintptr_t)u - 0x04000000u);
    uint32_t t[RUNS];
    memset(s_scratch, 0xA5, sizeof s_scratch);

    for (int i = 0; i < RUNS; i++) t[i] = copy_in(u);
    report("(a) memcpy uncached PSRAM->SRAM", COPY_BYTES, t, RUNS);
    for (int i = 0; i < RUNS; i++) { // BENCH ONLY (design D5): cached alias
        xip_cache_invalidate_all();
        t[i] = copy_in(cached);
    }
    report("(b) memcpy CACHED PSRAM->SRAM [bench only]", COPY_BYTES, t, RUNS);
    xip_cache_invalidate_all(); // leave no stale PSRAM lines behind
    int dma_ok = 1;
    for (int i = 0; i < RUNS; i++) {
        t[i] = dma_in(u);
        if (t[i] == 0) { dma_ok = 0; break; }
    }
    if (dma_ok) report("(c) DMA32 uncached PSRAM->SRAM", COPY_BYTES, t, RUNS);
    else pl_log("psram bench (c): no free DMA channel\r\n");
    for (int i = 0; i < RUNS; i++) t[i] = copy_out(u);
    report("(d) memcpy SRAM->uncached PSRAM", COPY_BYTES, t, RUNS);
    pl_log("psram bench (e) XIP stream FIFO: not implemented in this hook\r\n");
    run_frame_bench();
}

// ---- ju78 J1: buffered-frame store + stream --------------------------------
// (f) strip-store: 30 x one real strip (ST7789_STRIP666_BYTES) memcpy SRAM ->
// FRAME666, as phase A would. (g) frame-stream: st7789_blit_rows666 over the
// whole panel with a fill that memcpys FRAME666 -> strip, as phase B would.
// Real SPI, works with no panel. Draws garbage on a fitted panel.
#define FRAME_BYTES ((uint32_t)ST7789_WIDTH * ST7789_HEIGHT * 3u)
_Static_assert(FRAME_BYTES <= PL_PSRAM_FRAME666_SIZE, "frame exceeds FRAME666");
static uint8_t s_store_strip[ST7789_STRIP666_BYTES] __attribute__((aligned(4)));
static uint32_t s_fill_us;
static uint32_t s_fill_n;

static size_t frame_fill(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap) {
    const size_t n = (size_t)rows * ST7789_WIDTH * 3u;
    if (n > cap) return 0;
    uint32_t t = time_us_32();
    memcpy(out, (const uint8_t *)ctx + (size_t)y * ST7789_WIDTH * 3u, n);
    s_fill_us += time_us_32() - t;
    s_fill_n++;
    return n;
}

static void run_frame_bench(void) {
    uint8_t *frame = pl_psram_region(PL_PSRAM_FRAME666);
    uint32_t t[RUNS], fills[RUNS], strips = ST7789_HEIGHT / ST7789_STRIP666_ROWS;
    for (uint32_t i = 0; i < sizeof s_store_strip; i++) s_store_strip[i] = (uint8_t)(i * 7u);
    for (int r = 0; r < RUNS; r++) {
        feed();
        uint64_t t0 = time_us_64();
        for (uint32_t s = 0; s < strips; s++) memcpy(frame + s * ST7789_STRIP666_BYTES, s_store_strip, ST7789_STRIP666_BYTES);
        t[r] = (uint32_t)(time_us_64() - t0);
    }
    pl_log("psram bench (f) strip-store: %lu strips x %lu B = %lu B\r\n", (unsigned long)strips,
           (unsigned long)ST7789_STRIP666_BYTES, (unsigned long)(strips * ST7789_STRIP666_BYTES));
    report("(f) strip-store SRAM->FRAME666", strips * ST7789_STRIP666_BYTES, t, RUNS);
    int bad = 0;
    for (uint32_t s = 0; s < strips && !bad; s++)
        bad = memcmp(frame + s * ST7789_STRIP666_BYTES, s_store_strip, ST7789_STRIP666_BYTES) != 0;
    for (int r = 0; r < RUNS; r++) {
        feed();
        st7789_blit666_stats_t st;
        s_fill_us = 0;
        s_fill_n = 0;
        bool ok = st7789_blit_rows666(0, ST7789_HEIGHT, frame_fill, frame, &st);
        t[r] = st.total_us;
        fills[r] = s_fill_us;
        if (!ok || s_fill_n != strips) bad |= 2;
    }
    report("(g) frame-stream total (blit_rows666)", strips * ST7789_STRIP666_BYTES, t, RUNS);
    report("(g) frame-stream fill sum (PSRAM->strip memcpy)", strips * ST7789_STRIP666_BYTES, fills, RUNS);
    pl_log("psram bench (f/g) verify: %s (store readback + all %lu strips filled; 0 strips means it never ran)\r\n",
           bad ? "FAIL" : "ok", (unsigned long)s_fill_n);
}

// ---- T4 load arm -----------------------------------------------------------
static void stress_start(const char *args) {
    unsigned period = 0, secs = 0;
    if (sscanf(args, "STRESS %u %u", &period, &secs) != 2 || period == 0 || secs == 0) {
        pl_log("psram STRESS: usage STRESS <period_ms> <seconds>\r\n");
        return;
    }
    s_stress_period_ms = period;
    s_stress_iters = 0;
    s_stress_worst_us = 0;
    s_stress_next_us = time_us_64();
    s_stress_end_us = s_stress_next_us + (uint64_t)secs * 1000000u;
    s_stress_on = true;
    pl_log("psram STRESS: %u ms period for %u s (153600 B read + 11264 B write each)\r\n", period, secs);
}

static void stress_step(void) {
    feed(); // worst iteration 19.4 ms; keep the dog fed even if a step runs long
    uint64_t now = time_us_64();
    if (now >= s_stress_end_us) {
        s_stress_on = false;
        pl_log("psram STRESS done: iterations=%lu worst_iteration=%lu us (iterations 0 means it never ran)\r\n",
               (unsigned long)s_stress_iters, (unsigned long)s_stress_worst_us);
        return;
    }
    if (now < s_stress_next_us) return;
    s_stress_next_us = now + (uint64_t)s_stress_period_ms * 1000u;
    uint32_t us = copy_in(pl_psram_region(PL_PSRAM_ART1));
    uint8_t *dst = pl_psram_region(PL_PSRAM_ART0);
    uint64_t t = time_us_64();
    for (uint32_t off = 0; off + CHUNK <= WRITE_BYTES; off += CHUNK) memcpy(dst + off, s_scratch, CHUNK);
    memcpy(dst + CHUNK, s_scratch, WRITE_BYTES - CHUNK);
    us += (uint32_t)(time_us_64() - t);
    s_stress_iters++;
    if (us > s_stress_worst_us) s_stress_worst_us = us;
}

void pl_psram_test_poll(void) {
    if (s_stress_on) stress_step();
    if (!s_pending) return;
    char cmd[sizeof s_cmd];
    memcpy(cmd, s_cmd, sizeof cmd);
    s_pending = false;
    if (!pl_psram_ok()) {
        pl_log("psram: test refused, PSRAM not OK (%s)\r\n", pl_psram_info()->reason ? pl_psram_info()->reason : "?");
        return;
    }
    pl_wdt_blackout_begin();
    if (strcmp(cmd, "TEST") == 0) run_test();
    else if (strcmp(cmd, "BENCH") == 0) run_bench();
    else if (strcmp(cmd, "FLASH") == 0) { pl_wdt_blackout_end(); run_flash(); return; }
    else if (strncmp(cmd, "STRESS", 6) == 0) stress_start(cmd);
    else pl_log("psram: unknown test command '%s'\r\n", cmd);
    pl_wdt_blackout_end();
}
