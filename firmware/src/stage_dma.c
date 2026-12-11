// Bead pico-link-u4vc.3: see stage_dma.h.
#include "stage_dma.h"

#include <stddef.h>
#include <stdint.h>

#include "hardware/dma.h"
#include "pico/stdlib.h"

#include "usb_pump.h" // pl_log

// Rust (ui-ffi).
extern bool pl_stage_dma_install(void (*start)(uint8_t *, const uint8_t *, size_t), bool (*busy)(void));
extern void pl_stage_dma_set_enabled(bool on);
extern bool pl_stage_dma_stats(uint32_t *hits, uint32_t *misses);

static int s_ch = -1;
static dma_channel_config s_cfg;

// Kept in SRAM: called per row from the compose loop, must not touch the XIP cache.
static void __not_in_flash_func(stage_start)(uint8_t *dst, const uint8_t *src, size_t n) {
    dma_channel_configure((uint)s_ch, &s_cfg, dst, src, (uint32_t)(n / 4u), true);
}

static bool __not_in_flash_func(stage_busy)(void) { return dma_channel_is_busy((uint)s_ch); }

bool pl_stage_dma_init(void) {
    if (s_ch >= 0) {
        return true;
    }
    const int ch = dma_claim_unused_channel(false); // false: no panic, a miss just means plain copies
    if (ch < 0) {
        pl_log("stage_dma: no free DMA channel, art rows use plain copies\r\n");
        return false;
    }
    s_cfg = dma_channel_get_default_config((uint)ch);
    channel_config_set_transfer_data_size(&s_cfg, DMA_SIZE_32);
    channel_config_set_read_increment(&s_cfg, true);
    channel_config_set_write_increment(&s_cfg, true);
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

bool pl_stage_dma_command(const char *arg) {
    if (arg[0] == '0' || arg[0] == '1') {
        pl_stage_dma_set_enabled(arg[0] == '1');
    } else if (arg[0] != '?') {
        return false;
    }
    uint32_t h = 0, m = 0;
    const bool on = pl_stage_dma_stats(&h, &m);
    pl_log("stage_dma: ch=%d live=%d hits=%lu misses=%lu\r\n", s_ch, (int)on, (unsigned long)h, (unsigned long)m);
    return true;
}
