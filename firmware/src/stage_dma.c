// Bead pico-link-u4vc.3: see stage_dma.h.
#include "stage_dma.h"

#include <stddef.h>
#include <stdint.h>

#include "hardware/dma.h"
#ifdef PL_XFADE
#include "hardware/regs/addressmap.h"
#include "hardware/structs/xip_aux.h"
#include "hardware/structs/xip_ctrl.h"
#include "hardware/sync.h"
#endif
#include "pico/stdlib.h"

#include "usb_pump.h" // pl_log

#ifdef PL_STAGE_PROFILE
// Bead pico-link-u4vc.7: DWT cycle counter on for the Rust-side prefetch brackets.
#define PL_DEMCR (*(volatile uint32_t *)0xE000EDFCu)
#define PL_DWT_CTRL (*(volatile uint32_t *)0xE0001000u)
extern void pl_stage_dma_prof(uint32_t *out, bool reset);
#endif

// Rust (ui-ffi).
extern bool pl_stage_dma_install(void (*start)(uint8_t *, const uint8_t *, size_t), bool (*busy)(void));
extern void pl_stage_dma_set_enabled(bool on);
extern bool pl_stage_dma_stats(uint32_t *hits, uint32_t *misses);
extern void pl_stage_dma_invalidate(void);

static int s_ch = -1;
static dma_channel_config s_cfg;

// The two hooks are in SRAM (no XIP fetch while a flash write has XIP off). The Rust
// Engine::fetch that calls them is ordinary flash-resident code, as the rest of core is.
#ifdef PL_XFADE
// Bead pico-link-u4vc.9: during the cover transition the prefetch runs through the
// XIP streaming FIFO. A DMA reading uncached PSRAM directly holds the DMA engine's
// one read port for ~160 ns a word and starves the SPI channel (a 24.6 ms frame
// took 34 ms); the stream engine reads the chip in the background and the DMA only
// drains a FIFO with zero wait states. Uncached, so no cache pollution.
static dma_channel_config s_cfg_stream;
static volatile bool s_stream;

void pl_stage_dma_set_stream(bool on) { s_stream = on; }

static void __not_in_flash_func(stage_start_stream)(uint8_t *dst, const uint8_t *src, size_t n) {
    // IRQs off while arming: a flash lockout landing between the stream start and the
    // DMA trigger would see an idle channel and turn XIP off under a half-armed stream.
    const uint32_t irq = save_and_disable_interrupts();
    // The DMA of the previous row has finished (core waits), so the engine is idle;
    // drop anything left in the FIFO before pointing it elsewhere.
    xip_ctrl_hw->stream_ctr = 0;
    while (!(xip_ctrl_hw->stat & XIP_STAT_FIFO_EMPTY_BITS)) {
        (void)xip_ctrl_hw->stream_fifo;
    }
    // The stream address is in the cached XIP window (0x10000000 up, CS1 at +16 MB).
    xip_ctrl_hw->stream_addr = (uint32_t)src - (XIP_NOCACHE_NOALLOC_BASE - XIP_BASE);
    xip_ctrl_hw->stream_ctr = (uint32_t)(n / 4u);
    dma_channel_configure((uint)s_ch, &s_cfg_stream, dst, &xip_aux_hw->stream, (uint32_t)(n / 4u), true);
    restore_interrupts(irq);
}
#endif

static void __not_in_flash_func(stage_start)(uint8_t *dst, const uint8_t *src, size_t n) {
#ifdef PL_XFADE
    if (s_stream && (uint32_t)src >= XIP_NOCACHE_NOALLOC_BASE && (uint32_t)src < XIP_NOCACHE_NOALLOC_END) {
        stage_start_stream(dst, src, n);
        return;
    }
#endif
    dma_channel_configure((uint)s_ch, &s_cfg, dst, src, (uint32_t)(n / 4u), true);
}

static bool __not_in_flash_func(stage_busy)(void) { return dma_channel_is_busy((uint)s_ch); }

bool pl_stage_dma_init(void) {
    if (s_ch >= 0) {
        return true;
    }
#ifdef PL_STAGE_PROFILE
    PL_DEMCR |= (1u << 24); // TRCENA
    PL_DWT_CTRL |= 1u;      // CYCCNTENA
#endif
    const int ch = dma_claim_unused_channel(false); // false: no panic, a miss just means plain copies
    if (ch < 0) {
        pl_log("stage_dma: no free DMA channel, art rows use plain copies\r\n");
        return false;
    }
    s_cfg = dma_channel_get_default_config((uint)ch);
    channel_config_set_transfer_data_size(&s_cfg, DMA_SIZE_32);
    channel_config_set_read_increment(&s_cfg, true);
    channel_config_set_write_increment(&s_cfg, true);
#ifdef PL_XFADE
    s_cfg_stream = s_cfg;
    channel_config_set_read_increment(&s_cfg_stream, false);
    channel_config_set_dreq(&s_cfg_stream, DREQ_XIP_STREAM);
#endif
    s_ch = ch;
    if (!pl_stage_dma_install(stage_start, stage_busy)) {
        s_ch = -1;
        dma_channel_unclaim((uint)ch);
        pl_log("stage_dma: core built without the prefetch, channel released\r\n");
        return false;
    }
    pl_log("stage_dma: art-row prefetch on DMA ch %d\r\n", ch);
    return true;
}

void __not_in_flash_func(pl_stage_dma_quiesce)(void) {
    if (s_ch < 0) {
        return;
    }
    // Bounded: a row takes ~40 us; ~1e5 polls is far beyond that and far under the 250 ms WDT deadline.
    for (uint32_t n = 0; n < 100000u && dma_channel_is_busy((uint)s_ch); n++) {
    }
}

void pl_stage_dma_quiesce_and_invalidate(void) {
    if (s_ch < 0) {
        return;
    }
    pl_stage_dma_quiesce();
    pl_stage_dma_invalidate();
}

bool pl_stage_dma_command(const char *arg) {
    if (arg[0] == '0' || arg[0] == '1') {
        pl_stage_dma_set_enabled(arg[0] == '1');
    } else if (arg[0] != '?') {
        return false;
    }
    uint32_t h = 0, m = 0;
    const bool on = pl_stage_dma_stats(&h, &m);
    pl_log("stage_dma: ch=%d live=%d hits=%lu misses=%lu\r\n", s_ch, (int)on, (unsigned long)h, (unsigned long)m);
#ifdef PL_STAGE_PROFILE
    {
        // Counters of the frame in flight / last frame (restarted at each frame start), in core cycles.
        uint32_t p[9];
        pl_stage_dma_prof(p, false);
        pl_log("stage_dma: sdp=%lu/%lu/%lu/%lu/%lu/%lu/%lu/%lu/%lu (n/fetch/wait/spins/wmax/kick/miss/gap/blocked)\r\n",
               (unsigned long)p[0], (unsigned long)p[1], (unsigned long)p[2], (unsigned long)p[3], (unsigned long)p[4],
               (unsigned long)p[5], (unsigned long)p[6], (unsigned long)p[7], (unsigned long)p[8]);
    }
#endif
    return true;
}
