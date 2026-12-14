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
#include "hardware/clocks.h"
#include "hardware/sync.h"
#include "hardware/structs/qmi.h"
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


// ---- bead pico-link-u4vc.1: staging-rate bench (STAGE) ----------------------
// Root-causes 8.8 MB/s in situ (compose copies one 960 B source row at a time
// with the Rust compiler_builtins memcpy, which lives in FLASH) vs 24.7 MB/s in
// the big-chunk bench. Copies the 230,400 B of ART0 into SRAM in many shapes.
// Every variant logs total us (loop incl. any compute) and copy-only us (time
// inside the copy calls), median of RUNS, as "stage <name> total|copy-only".
// Debug-only (PL_PSRAM_TEST); not compiled into any other build.
// Command: "PSRAM STAGE [BASE|CODE|PRIM|QMI|BG|WIRE|ALL]" (default BASE).
#define STAGE_BYTES 230400u
#define STAGE_ROW 960u
#define STAGE_MAXCHUNK 7680u
#define STAGE_COMPUTE_US 50u // models compose work per 960 B source row
static uint8_t s_stage[STAGE_MAXCHUNK + 4u] __attribute__((aligned(4)));
static uint8_t s_sink[4096] __attribute__((aligned(4096)));

typedef void (*copy_fn)(void *d, const void *s, uint32_t n);

static void __not_in_flash_func(spin_us)(uint32_t us) {
    uint32_t t = time_us_32();
    while (time_us_32() - t < us) {
    }
}

// Copy primitives. memcpy is the flash-resident Rust compiler_builtins one (the
// same code compose uses); the rest are SRAM-resident.
static void cp_memcpy(void *d, const void *s, uint32_t n) { memcpy(d, s, n); }
static void __not_in_flash_func(cp_word)(void *d, const void *s, uint32_t n) {
    uint32_t *dd = d;
    const volatile uint32_t *ss = s;
    for (uint32_t i = 0; i < n / 4u; i++) dd[i] = ss[i];
}
static void __not_in_flash_func(cp_ldm4)(void *d, const void *s, uint32_t n) { // n % 16 == 0
    __asm volatile("1: ldmia %1!, {r3-r6}\n stmia %0!, {r3-r6}\n subs %2, %2, #16\n bne 1b\n"
                   : "+r"(d), "+r"(s), "+r"(n)::"r3", "r4", "r5", "r6", "cc", "memory");
}
static void __not_in_flash_func(cp_ldm8)(void *d, const void *s, uint32_t n) { // n % 32 == 0
    __asm volatile("1: ldmia %1!, {r3-r6,r8-r11}\n stmia %0!, {r3-r6,r8-r11}\n subs %2, %2, #32\n bne 1b\n"
                   : "+r"(d), "+r"(s), "+r"(n)::"r3", "r4", "r5", "r6", "r8", "r9", "r10", "r11", "cc", "memory");
}
static int s_dma_ch = -1;
static void __not_in_flash_func(cp_dma)(void *d, const void *s, uint32_t n) { // 32-bit DMA, one transfer
    dma_channel_config c = dma_channel_get_default_config((uint)s_dma_ch);
    channel_config_set_transfer_data_size(&c, DMA_SIZE_32);
    channel_config_set_read_increment(&c, true);
    channel_config_set_write_increment(&c, true);
    dma_channel_configure((uint)s_dma_ch, &c, d, s, n / 4u, true);
    dma_channel_wait_for_finish_blocking((uint)s_dma_ch);
}

// "Cold" code: the RP2350 XIP cache is 16 KB, 2-way, 8 B lines, so touching other
// flash cannot reliably evict; invalidate it outright before each cold copy.
// (ART0 below is the UNCACHED alias 0x15xxxxxx, the same one compose reads.)
static void make_cold(void) { xip_cache_invalidate_all(); }

static uint32_t stage_run(const char *name, copy_fn fn, uint32_t chunk, uint32_t stride, uint32_t compute_us,
                      uint32_t dst_off, bool cold) {
    const uint8_t *src = pl_psram_region(PL_PSRAM_ART0);
    const uint32_t n = STAGE_BYTES / chunk;
    uint32_t tot[RUNS], cpy[RUNS];
    bool bad = false; // run 0 verifies every chunk against the source (outside copy-only timing)
    for (int r = 0; r < RUNS; r++) {
        feed();
        uint32_t copy_us = 0;
        uint32_t t0 = time_us_32();
        for (uint32_t i = 0; i < n; i++) {
            if (cold) make_cold();
            uint32_t c0 = time_us_32();
            fn(s_stage + dst_off, src + i * stride, chunk);
            copy_us += time_us_32() - c0;
            if (r == 0 && memcmp(s_stage + dst_off, src + i * stride, chunk) != 0) bad = true;
            if (compute_us) spin_us(compute_us);
        }
        tot[r] = time_us_32() - t0;
        cpy[r] = copy_us;
    }
    char nm[112];
    snprintf(nm, sizeof nm, "stage %s total [data %s]", name, bad ? "CORRUPT" : "ok");
    report(nm, n * chunk, tot, RUNS);
    snprintf(nm, sizeof nm, "stage %s copy-only", name);
    report(nm, n * chunk, cpy, RUNS); // sorts cpy
    return cpy[RUNS / 2];
}

static void stage_base(void) {
    stage_run("(h) 240x960 memcpy", cp_memcpy, STAGE_ROW, STAGE_ROW, 0, 0, false);
    stage_run("(i) 240x960 memcpy +50us compute", cp_memcpy, STAGE_ROW, STAGE_ROW, STAGE_COMPUTE_US, 0, false);
    stage_run("(b2) 120x1920 memcpy", cp_memcpy, 2u * STAGE_ROW, 2u * STAGE_ROW, 0, 0, false);
    stage_run("(b4) 60x3840 memcpy", cp_memcpy, 4u * STAGE_ROW, 4u * STAGE_ROW, 0, 0, false);
    stage_run("(j) 30x7680 memcpy", cp_memcpy, STAGE_MAXCHUNK, STAGE_MAXCHUNK, 0, 0, false);
    stage_run("(l) 30x7680 memcpy +400us compute", cp_memcpy, STAGE_MAXCHUNK, STAGE_MAXCHUNK, 8u * STAGE_COMPUTE_US, 0,
              false);
    stage_run("(m) 240x960 memcpy dst misaligned +1", cp_memcpy, STAGE_ROW, STAGE_ROW, 0, 1, false);
    stage_run("(p) 240x960 memcpy rows on 1024 B stride", cp_memcpy, STAGE_ROW, 1024u, 0, 0, false);
    stage_run("(pi) 240x960 memcpy +50us, 1024 B stride", cp_memcpy, STAGE_ROW, 1024u, STAGE_COMPUTE_US, 0, false);
}

// (1) code placement: flash memcpy hot / cold vs SRAM ldm8 hot / cold, 960 B rows.
static void stage_code(void) {
    uint32_t hot = stage_run("(c1) 960 flash-memcpy hot", cp_memcpy, STAGE_ROW, STAGE_ROW, 0, 0, false);
    uint32_t cold = stage_run("(c2) 960 flash-memcpy COLD (XIP cache invalidated before each row)", cp_memcpy, STAGE_ROW,
                              STAGE_ROW, 0, 0, true);
    stage_run("(c3) 960 SRAM-ldm8 hot", cp_ldm8, STAGE_ROW, STAGE_ROW, 0, 0, false);
    stage_run("(c4) 960 SRAM-ldm8 cache-invalidated (control: should not care)", cp_ldm8, STAGE_ROW, STAGE_ROW, 0, 0, true);
    stage_run("(c5) 960 SRAM-ldm8 +50us compute", cp_ldm8, STAGE_ROW, STAGE_ROW, STAGE_COMPUTE_US, 0, false);
    if (cold * 20u >= hot * 21u) pl_log("psram STAGE code: cold control ok (cold %lu us vs hot %lu us copy-only median, >=5%% slower)\r\n",
                                      (unsigned long)cold, (unsigned long)hot);
    else pl_log("psram STAGE code: COLD CONTROL FAILED (cold %lu us vs hot %lu us copy-only median, <5%% slower): c2 is not cold, ignore the code-placement rows\r\n",
                (unsigned long)cold, (unsigned long)hot);
}

// (2) primitive x row batch size.
static void stage_prim(void) {
    static const struct { const char *n; copy_fn f; } P[] = {
        {"flash-memcpy", cp_memcpy}, {"sram-word", cp_word}, {"sram-ldm4", cp_ldm4}, {"sram-ldm8", cp_ldm8}, {"dma32", cp_dma}};
    s_dma_ch = dma_claim_unused_channel(false);
    for (unsigned i = 0; i < sizeof P / sizeof P[0]; i++) {
        if (P[i].f == cp_dma && s_dma_ch < 0) {
            pl_log("psram STAGE prim dma32: no free DMA channel\r\n");
            continue;
        }
        for (uint32_t rows = 1; rows <= 8; rows *= 2) {
            char nm[64];
            snprintf(nm, sizeof nm, "(prim) %s %lu B", P[i].n, (unsigned long)(rows * STAGE_ROW));
            stage_run(nm, P[i].f, rows * STAGE_ROW, rows * STAGE_ROW, 0, 0, false);
        }
    }
    if (s_dma_ch >= 0) {
        dma_channel_unclaim((uint)s_dma_ch);
        s_dma_ch = -1;
    }
}

// (3) QMI as configured, then experiments (restored afterwards). Reads are
// verified by a whole-region checksum against the default-timing checksum.
static uint32_t art_sum(void) {
    const volatile uint32_t *p = (const volatile uint32_t *)pl_psram_region(PL_PSRAM_ART0);
    uint32_t a = 0;
    for (uint32_t i = 0; i < STAGE_BYTES / 4u; i++) a = a * 31u + p[i];
    return a;
}

static void qmi_dump(const char *tag) {
    uint32_t t = qmi_hw->m[1].timing, rf = qmi_hw->m[1].rfmt;
    pl_log("psram STAGE qmi %s: sys %lu Hz timing %08lX clkdiv %lu rxdelay %lu cooldown %lu pagebreak %lu (0=none 1=256 2=512 3=1024) "
           "max_select %lu x64sys min_deselect %lu | rfmt %08lX rcmd %02lX wfmt %08lX wcmd %02lX\r\n",
           tag, (unsigned long)clock_get_hz(clk_sys), (unsigned long)t, (unsigned long)(t & 0xFFu),
           (unsigned long)((t >> QMI_M1_TIMING_RXDELAY_LSB) & 7u), (unsigned long)((t >> QMI_M1_TIMING_COOLDOWN_LSB) & 3u),
           (unsigned long)((t >> QMI_M1_TIMING_PAGEBREAK_LSB) & 3u), (unsigned long)((t >> QMI_M1_TIMING_MAX_SELECT_LSB) & 0x3Fu),
           (unsigned long)((t >> QMI_M1_TIMING_MIN_DESELECT_LSB) & 0x1Fu), (unsigned long)rf,
           (unsigned long)qmi_hw->m[1].rcmd, (unsigned long)qmi_hw->m[1].wfmt, (unsigned long)qmi_hw->m[1].wcmd);
}

static void stage_qmi(void) {
    qmi_dump("as configured");
    pl_log("psram STAGE qmi note: part APS6404L-class: quad 0xEB, 6 dummy clk, tCEM 8us max CS low, 1KB page; "
           "fclk max 133 MHz read (this build runs SCK at 75 MHz)\r\n");
    const uint32_t base_timing = qmi_hw->m[1].timing;
    const uint32_t ref = art_sum();
    struct { const char *n; uint32_t clr, set; } E[] = {
        {"max_select x2", 0x3Fu << QMI_M1_TIMING_MAX_SELECT_LSB, (((base_timing >> QMI_M1_TIMING_MAX_SELECT_LSB) & 0x3Fu) * 2u) << QMI_M1_TIMING_MAX_SELECT_LSB},
        {"pagebreak none", 3u << QMI_M1_TIMING_PAGEBREAK_LSB, 0},
        {"min_deselect 0", 0x1Fu << QMI_M1_TIMING_MIN_DESELECT_LSB, 0},
        {"cooldown 0", 3u << QMI_M1_TIMING_COOLDOWN_LSB, 0},
    };
    stage_run("(q0) 960 memcpy default timing", cp_memcpy, STAGE_ROW, STAGE_ROW, 0, 0, false);
    stage_run("(q0) 7680 memcpy default timing", cp_memcpy, STAGE_MAXCHUNK, STAGE_MAXCHUNK, 0, 0, false);
    for (unsigned i = 0; i < sizeof E / sizeof E[0]; i++) {
        uint32_t irq = save_and_disable_interrupts();
        qmi_hw->m[1].timing = (base_timing & ~E[i].clr) | E[i].set;
        restore_interrupts(irq);
        bool same = art_sum() == ref;
        char nm[64];
        qmi_dump(E[i].n);
        snprintf(nm, sizeof nm, "(qx) 960 memcpy %s data=%s", E[i].n, same ? "ok" : "CORRUPT");
        stage_run(nm, cp_memcpy, STAGE_ROW, STAGE_ROW, 0, 0, false);
        snprintf(nm, sizeof nm, "(qx) 7680 memcpy %s", E[i].n);
        stage_run(nm, cp_memcpy, STAGE_MAXCHUNK, STAGE_MAXCHUNK, 0, 0, false);
    }
    uint32_t irq = save_and_disable_interrupts();
    qmi_hw->m[1].timing = base_timing;
    restore_interrupts(irq);
    pl_log("psram STAGE qmi restored, data check %s\r\n", art_sum() == ref ? "ok" : "CORRUPT");
}

// (4a) a second master hammering the QMI (DMA from PSRAM, ring-written into a
// 4 KB SRAM sink) or SRAM-only (control) while the CPU stages.
static uint8_t s_ctl[4096] __attribute__((aligned(4096)));
static void bg_start(bool from_psram) {
    s_dma_ch = dma_claim_unused_channel(false);
    if (s_dma_ch < 0) return;
    dma_channel_config c = dma_channel_get_default_config((uint)s_dma_ch);
    channel_config_set_transfer_data_size(&c, DMA_SIZE_32);
    channel_config_set_read_increment(&c, true);
    channel_config_set_write_increment(&c, false); // fixed SRAM word: only the read side matters
    // Endless transfer, read side wrapping inside an aligned window: 32 KB of
    // ART1 (PSRAM offset 0x40000 is inside ART1) or a 4 KB SRAM block.
    channel_config_set_ring(&c, false, from_psram ? 15 : 12);
    const void *src = from_psram ? (const void *)(PL_PSRAM_UNCACHED_BASE + 0x40000u) : (const void *)s_ctl;
    dma_channel_configure((uint)s_dma_ch, &c, s_sink, src, 0xF0000000u, true); // MODE=endless
}
static void bg_stop(void) {
    if (s_dma_ch < 0) return;
    dma_channel_abort((uint)s_dma_ch);
    dma_channel_unclaim((uint)s_dma_ch);
    s_dma_ch = -1;
}
static void stage_bg(void) {
    for (int mode = 0; mode < 2; mode++) {
        bg_start(mode == 1);
        if (s_dma_ch < 0) {
            pl_log("psram STAGE bg: no free DMA channel\r\n");
            return;
        }
        const char *tag = mode ? "bg-DMA from PSRAM ART1" : "bg-DMA from SRAM (control)";
        char nm[96];
        int ch = s_dma_ch;
        s_dma_ch = -1; // stage_run's cp_memcpy does not use it
        snprintf(nm, sizeof nm, "(bg) 960 memcpy [%s]", tag);
        stage_run(nm, cp_memcpy, STAGE_ROW, STAGE_ROW, 0, 0, false);
        snprintf(nm, sizeof nm, "(bg) 7680 memcpy [%s]", tag);
        stage_run(nm, cp_memcpy, STAGE_MAXCHUNK, STAGE_MAXCHUNK, 0, 0, false);
        s_dma_ch = ch;
        bg_stop();
    }
    pl_log("psram STAGE bg note: endless DMA reader, 32 KB ring in ART1 (or SRAM control), runs for the whole variant\r\n");
}

// (4b) staging inside the real wire loop: fill callback copies one 7,680 B strip
// from PSRAM while the previous strip is DMA'd to the (maybe absent) panel.
static uint32_t s_wire_us, s_wire_n;
static size_t wire_fill(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap) {
    (void)ctx;
    const size_t n = (size_t)rows * ST7789_WIDTH * 3u;
    if (n > cap) return 0;
    uint32_t t = time_us_32();
    cp_ldm8(out, pl_psram_region(PL_PSRAM_ART0) + (size_t)y * ST7789_WIDTH * 3u, (uint32_t)n);
    s_wire_us += time_us_32() - t;
    s_wire_n++;
    return n;
}
static void stage_wire(void) {
    uint32_t t[RUNS], f[RUNS];
    for (int r = 0; r < RUNS; r++) {
        feed();
        st7789_blit666_stats_t st;
        s_wire_us = s_wire_n = 0;
        st7789_blit_rows666(0, ST7789_HEIGHT, wire_fill, NULL, &st);
        t[r] = st.total_us;
        f[r] = s_wire_us;
    }
    report("stage (wire) full blit total, PSRAM staged inside fill, wire DMA from SRAM strip", STAGE_BYTES, t, RUNS);
    report("stage (wire) fill-only (ldm8 PSRAM->strip) while wire runs", STAGE_BYTES, f, RUNS);
    stage_run("(wire-ref) 30x7680 ldm8, wire idle", cp_ldm8, STAGE_MAXCHUNK, STAGE_MAXCHUNK, 0, 0, false);
    pl_log("psram STAGE wire note: garbage is drawn on a fitted panel; fills=%lu (0 means it never ran)\r\n",
           (unsigned long)s_wire_n);
}

static void run_stage(const char *mode) {
    static const char *const known[] = {"BASE", "CODE", "PRIM", "QMI", "BG", "WIRE", "ALL"};
    bool ok = !*mode;
    for (unsigned i = 0; i < sizeof known / sizeof known[0]; i++) ok |= strcmp(mode, known[i]) == 0;
    if (!ok) {
        pl_log("psram STAGE: unknown mode '%s' (BASE CODE PRIM QMI BG WIRE ALL); nothing ran\r\n", mode);
        return;
    }
    if (!*mode) mode = "BASE";
    pl_log("psram STAGE begin mode=%s (tag the capture idle or usb-audio; %u B from ART0, RUNS=%d)\r\n", mode,
           (unsigned)STAGE_BYTES, RUNS);
    bool all = strcmp(mode, "ALL") == 0;
    if (all || strcmp(mode, "BASE") == 0) stage_base();
    if (all || strcmp(mode, "CODE") == 0) stage_code();
    if (all || strcmp(mode, "PRIM") == 0) stage_prim();
    if (all || strcmp(mode, "QMI") == 0) stage_qmi();
    if (all || strcmp(mode, "BG") == 0) stage_bg();
    if (all || strcmp(mode, "WIRE") == 0) stage_wire();
    pl_log("psram STAGE done mode=%s (rows present = ran)\r\n", mode);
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
    else if (strcmp(cmd, "STAGE") == 0) run_stage("");
    else if (strncmp(cmd, "STAGE ", 6) == 0) run_stage(cmd + 6);
    else if (strcmp(cmd, "FLASH") == 0) { pl_wdt_blackout_end(); run_flash(); return; }
    else if (strncmp(cmd, "STRESS", 6) == 0) stress_start(cmd);
    else pl_log("psram: unknown test command '%s'\r\n", cmd);
    pl_wdt_blackout_end();
}
