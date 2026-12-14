// Bead pico-link-u4vc.2: see stgprobe.h.
#include "stgprobe.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "hardware/clocks.h"
#include "hardware/dma.h"
#include "pico/stdlib.h"

#include "usb_pump.h" // pl_log

// Rust (ui-ffi, feature staging-probe).
extern void pl_stgprobe_install(void (*copy)(uint8_t *, const uint8_t *, size_t), void (*start)(uint8_t *, const uint8_t *, size_t),
                                bool (*busy)(void), uint32_t (*fallback_clock)(void));
extern void pl_stgprobe_set(int32_t mode, int32_t verify);
extern int32_t pl_stgprobe_mode(void);
extern size_t pl_stgprobe_take(uint32_t *out, size_t cap);

#define DEMCR (*(volatile uint32_t *)0xE000EDFCu)
#define DWT_CTRL (*(volatile uint32_t *)0xE0001000u)
#define DWT_CYCCNT (*(volatile uint32_t *)0xE0001004u)

enum { // order of core/src/stageprobe.rs `S`
    S_ROWS, S_KTOTAL, S_KSTAGED, S_KCOPY, S_KCOPY2, S_KKICK, S_KWAIT, S_KVERIFY, S_KBYTES, S_ALLCALLS, S_ALLCYC, S_ALLBYTES,
    S_OTHCALLS, S_OTHCYC, S_H0, S_H1, S_H2, S_H3, S_H4, S_H5, S_CMAX, S_CMIN, S_CFIRST, S_MISAL, S_DSTLOW, S_SRCLOW, S_PFHIT,
    S_PFMISS, S_VFYBAD, S_N = 32
};

static bool s_up;
static int s_dma_ch = -1;
static dma_channel_config s_dma_cfg;
static bool s_rot;
static bool s_rot_verify;
static uint32_t s_rot_pos;
static uint32_t s_swaps, s_dwt_ok;
static uint32_t s_last_print_ms;
static const int8_t s_rot_modes[] = {0, 1, 2, 3, 6, 4};

static uint32_t fallback_clock(void) { // only if DWT CYCCNT does not count
    return time_us_32() * (clock_get_hz(clk_sys) / 1000000u);
}

// SRAM ldm8 copy, n % 32 == 0 (same primitive as psram_test.c cp_ldm8).
static void __not_in_flash_func(cp_ldm8)(uint8_t *d, const uint8_t *s, size_t n) {
    uint32_t nn = (uint32_t)n;
    __asm volatile("1: ldmia %1!, {r3-r6,r8-r11}\n stmia %0!, {r3-r6,r8-r11}\n subs %2, %2, #32\n bne 1b\n"
                   : "+r"(d), "+r"(s), "+r"(nn)::"r3", "r4", "r5", "r6", "r8", "r9", "r10", "r11", "cc", "memory");
}

static void __not_in_flash_func(dma_start)(uint8_t *d, const uint8_t *s, size_t n) {
    dma_channel_configure((uint)s_dma_ch, &s_dma_cfg, d, s, (uint32_t)(n / 4u), true);
}

static bool __not_in_flash_func(dma_busy)(void) { return dma_channel_is_busy((uint)s_dma_ch); }

static void up(void) {
    if (s_up) {
        return;
    }
    DEMCR |= 1u << 24; // TRCENA
    DWT_CTRL |= 1u;    // CYCCNTENA
    const uint32_t a = DWT_CYCCNT;
    for (volatile int i = 0; i < 16; i++) {
    }
    const uint32_t b = DWT_CYCCNT;
    s_dwt_ok = (b != a);
    s_dma_ch = dma_claim_unused_channel(false);
    if (s_dma_ch >= 0) {
        s_dma_cfg = dma_channel_get_default_config((uint)s_dma_ch);
        channel_config_set_transfer_data_size(&s_dma_cfg, DMA_SIZE_32);
        channel_config_set_read_increment(&s_dma_cfg, true);
        channel_config_set_write_increment(&s_dma_cfg, true);
    }
    pl_stgprobe_install(cp_ldm8, dma_start, dma_busy, s_dwt_ok ? NULL : fallback_clock);
    pl_log("stg: up dwt=%s dma_ch=%d sys_hz=%lu\r\n", s_dwt_ok ? "ok" : "DEAD(fallback time_us*mhz)", s_dma_ch,
           (unsigned long)clock_get_hz(clk_sys));
    s_up = true;
}

bool pl_stgprobe_command(const char *arg) {
    if (strcmp(arg, "OFF") == 0) {
        pl_stgprobe_set(-1, 0);
        s_rot = false;
        pl_log("stg: off\r\n");
        return true;
    }
    if (strcmp(arg, "ROT") == 0 || strcmp(arg, "ROTV") == 0) {
        up();
        s_rot = true;
        s_rot_verify = (arg[3] == 'V');
        s_rot_pos = 0;
        pl_stgprobe_set(s_rot_modes[0], 0);
        pl_log("stg: rot on verify=%d modes=0,1,2,3,6,4\r\n", (int)s_rot_verify);
        return true;
    }
    if (arg[0] >= '0' && arg[0] <= '6' && (arg[1] == '\0' || (arg[1] == 'v' && arg[2] == '\0'))) {
        up();
        s_rot = false;
        pl_stgprobe_set(arg[0] - '0', arg[1] == 'v');
        pl_log("stg: mode %c%s\r\n", arg[0], arg[1] == 'v' ? " +verify" : "");
        return true;
    }
    return false;
}

void pl_stgprobe_frame_begin(void) {
    if (s_up) {
        uint32_t d[S_N];
        (void)pl_stgprobe_take(d, S_N);
    }
}

static uint32_t x10(uint64_t cyc, uint32_t mhz) { // cycles -> tenths of a microsecond
    return (uint32_t)(cyc * 10u / (mhz ? mhz : 1u));
}

#define US(c) (unsigned long)(x10((c), mhz) / 10u), (unsigned long)(x10((c), mhz) % 10u)

void pl_stgprobe_frame_end(void) {
    if (!s_up) {
        return;
    }
    uint32_t p[S_N] = {0};
    (void)pl_stgprobe_take(p, S_N);
    const int32_t mode = pl_stgprobe_mode();
    if (mode < 0 || p[S_ROWS] < 64) {
        return;
    }
    const bool swap = p[S_OTHCALLS] != 0;
    const uint32_t now_ms = to_ms_since_boot(get_absolute_time());
    if (!swap && now_ms - s_last_print_ms < 2000u) {
        return;
    }
    if (!swap) {
        s_last_print_ms = now_ms;
    }
    const uint32_t mhz = clock_get_hz(clk_sys) / 1000000u;
    const uint32_t rows = p[S_ROWS];
    const uint64_t rest = (uint64_t)p[S_KTOTAL] - p[S_KSTAGED];
    // Line 1: the split for this frame. us = microseconds, per-row values are mean us.
    // total_k = whole keys_to_art666 rows; stg = the staged_k call; copy = strictly the copy
    // primitive (or the DMA wait in mode 3); rest = total_k - stg (per-row work around it).
    pl_log("stg: n=%lu swap=%d m=%ld rows=%lu mhz=%lu | total_k=%lu.%luus stg=%lu.%luus copy=%lu.%luus (copy2=%lu.%luus kick=%lu.%luus wait=%lu.%luus) rest=%lu.%luus | per row us: k=%lu.%lu stg=%lu.%lu copy=%lu.%lu rest=%lu.%lu | copy MB/s=%lu bytes=%lu\r\n",
           (unsigned long)s_swaps, swap, (long)mode, (unsigned long)rows, (unsigned long)mhz, US(p[S_KTOTAL]), US(p[S_KSTAGED]),
           US(p[S_KCOPY]), US(p[S_KCOPY2]), US(p[S_KKICK]), US(p[S_KWAIT]), US(rest), US(p[S_KTOTAL] / rows),
           US(p[S_KSTAGED] / rows), US(p[S_KCOPY] / rows), US(rest / rows),
           (unsigned long)((uint64_t)p[S_KBYTES] * mhz / (p[S_KCOPY] ? p[S_KCOPY] : 1u)), (unsigned long)p[S_KBYTES]);
    // Line 2: the old 'st' bucket re-derived (staged() from ANY caller) vs this probe's keys-only
    // bucket, row-copy-time histogram, alignment, prefetch and verify results.
    pl_log("stg: old_st(all callers)=%lu.%luus calls=%lu bytes=%lu | other callers=%lu.%luus calls=%lu | copy/row hist us <30,<45,<60,<90,<150,>=150: %lu,%lu,%lu,%lu,%lu,%lu | copy/row min=%lu.%lu max=%lu.%lu first=%lu.%lu | misaligned rows=%lu dst&7=%lu src&7=%lu | pf hit=%lu miss=%lu | verify bad=%lu cost=%lu.%luus\r\n",
           US(p[S_ALLCYC]), (unsigned long)p[S_ALLCALLS], (unsigned long)p[S_ALLBYTES], US(p[S_OTHCYC]), (unsigned long)p[S_OTHCALLS],
           (unsigned long)p[S_H0], (unsigned long)p[S_H1], (unsigned long)p[S_H2], (unsigned long)p[S_H3], (unsigned long)p[S_H4],
           (unsigned long)p[S_H5], US(p[S_CMIN]), US(p[S_CMAX]), US(p[S_CFIRST]), (unsigned long)p[S_MISAL],
           (unsigned long)(p[S_DSTLOW] & 7u), (unsigned long)p[S_SRCLOW], (unsigned long)p[S_PFHIT], (unsigned long)p[S_PFMISS],
           (unsigned long)p[S_VFYBAD], US(p[S_KVERIFY]));
    if (swap) {
        s_swaps++;
        if (s_rot) {
            s_rot_pos = (s_rot_pos + 1) % (uint32_t)sizeof s_rot_modes;
            const int m = s_rot_modes[s_rot_pos];
            pl_stgprobe_set(m, s_rot_verify && (m == 1 || m == 2 || m == 3));
        }
    }
}
