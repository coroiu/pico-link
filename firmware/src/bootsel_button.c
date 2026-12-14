// See bootsel_button.h. BOOTSEL pulls QSPI_SS low through ~1 kohm; reading it
// means stopping the chip driving CS, during which no code or data can come
// from flash. So the read runs through pl_xip_off_execute (core1 parked, core0
// interrupts off) and lives entirely in SRAM
// (cmake/check_bootsel_not_in_flash.cmake fails the build otherwise).
//
// DMA: no channel reads XIP while this runs. pico2_w's only DMA users are the
// CYW43 PIO SPI transfers, which are synchronous and sourced from SRAM at run
// time. On the probe boards the stage DMA is quiesced by the lockout helper,
// panel blits are waited for before returning (core1 compose streams from an
// SRAM strip).
#include "bootsel_button.h"

#include <stdbool.h>

#include "hardware/gpio.h"
#include "hardware/regs/sio.h"
#include "hardware/structs/ioqspi.h"
#include "hardware/structs/sio.h"
#include "hardware/structs/timer.h"
#include "hardware/sync.h"
#include "pico/error.h"
#include "pico/multicore.h"
#include "pico/platform.h"
#include "tusb.h"

#include "board.h"
#include "flash_lockout.h"
#include "usb_pump.h"
#include "usb_np_itf.h"

#define PL_BOOTSEL_RATE_MAX_HZ 1000u
// After core1 failed to park, leave it alone for this long.
#define PL_BOOTSEL_BACKOFF_US 1000000u
#define PL_BOOTSEL_HIST_BUCKETS 256u // 1 us each, the last one is "or more"

typedef struct {
    bool pressed;
    uint32_t xip_off_us;
} pl_bootsel_read_t;

// Design default 20 Hz; a probe board starts off and is driven by BTNRATE.
static uint32_t s_rate_hz = PL_BOARD_HAS_BOOTSEL_BUTTON ? 20u : 0u;
static uint64_t s_next_us;

#ifdef PL_DEBUG_REMOTE
static struct {
    uint64_t since_us;
    uint32_t samples;
    uint32_t presses;
    uint32_t timeouts_at_reset;
    uint32_t probes_at_reset;
    uint32_t irqoff_max_us;
    uint32_t xip_off_max_us;
    uint32_t start_max_us;
    uint32_t park_max_us;
    uint32_t hist[PL_BOOTSEL_HIST_BUCKETS];
    bool was_pressed;
} s_stats;
#endif

// pico-examples picoboard/button/button.c (BSD-3-Clause), without its
// interrupt masking, which the caller has already done.
void __no_inline_not_in_flash_func(pl_bootsel_read_xip_off)(void *arg) {
    pl_bootsel_read_t *out = arg;
    const uint32_t start_us = timer_hw->timerawl;
    // io[1] is QSPI_SS.
    hw_write_masked(&ioqspi_hw->io[1].ctrl, (uint32_t)GPIO_OVERRIDE_LOW << IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_LSB,
                    IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_BITS);
    // Settle. No sleep functions: they are in flash.
    for (volatile int i = 0; i < 1000; ++i) {
    }
    out->pressed = !(sio_hw->gpio_hi_in & SIO_GPIO_HI_IN_QSPI_CSN_BITS);
    hw_write_masked(&ioqspi_hw->io[1].ctrl, (uint32_t)GPIO_OVERRIDE_NORMAL << IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_LSB,
                    IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_BITS);
    out->xip_off_us = timer_hw->timerawl - start_us;
}

void pl_bootsel_button_service(struct PlUi *ui, uint64_t now_us) {
    if (s_rate_hz == 0 || now_us < s_next_us) {
        return;
    }
    const uint64_t period_us = 1000000u / s_rate_hz;
    s_next_us += period_us;
    if (s_next_us <= now_us) {
        s_next_us = now_us + period_us;
    }
#ifdef PL_ENCODER_ON_CORE1
    // Until core1 registers as a lockout victim the helper would not park it,
    // while it already runs from flash.
    if (!multicore_lockout_victim_is_initialized(1)) {
        return;
    }
#endif
    pl_bootsel_read_t read = {0};
    if (pl_xip_off_execute(pl_bootsel_read_xip_off, &read) != PICO_OK) {
        s_next_us = now_us + PL_BOOTSEL_BACKOFF_US;
        return;
    }

#ifdef PL_DEBUG_REMOTE
    s_stats.samples++;
    if (read.pressed && !s_stats.was_pressed) {
        s_stats.presses++;
    }
    s_stats.was_pressed = read.pressed;
    const uint32_t irqoff_us = pl_xip_off_last_irqoff_us();
    const uint32_t start_us = pl_xip_off_last_start_us();
    if (irqoff_us > s_stats.irqoff_max_us) {
        s_stats.irqoff_max_us = irqoff_us;
    }
    if (read.xip_off_us > s_stats.xip_off_max_us) {
        s_stats.xip_off_max_us = read.xip_off_us;
    }
    if (start_us > s_stats.start_max_us) {
        s_stats.start_max_us = start_us;
    }
    const uint32_t park_us = pl_xip_off_last_park_us();
    if (park_us > s_stats.park_max_us) {
        s_stats.park_max_us = park_us;
    }
    s_stats.hist[irqoff_us < PL_BOOTSEL_HIST_BUCKETS ? irqoff_us : PL_BOOTSEL_HIST_BUCKETS - 1u]++;
#endif

#if PL_BOARD_HAS_BOOTSEL_BUTTON
    // tud_ready: a suspended host gets no media key queued for later.
    pl_ui_button_sample(ui, read.pressed, tud_ready(), now_us);
#else
    (void)ui; // timing probe only: no button actions on this board
#endif
}

void pl_bootsel_button_wait(struct PlUi *ui, uint64_t deadline_us) {
    while (s_rate_hz != 0 && s_next_us < deadline_us) {
        pl_np_itf_idle_wait(ui, s_next_us);
        pl_bootsel_button_service(ui, time_us_64());
    }
    pl_np_itf_idle_wait(ui, deadline_us);
}

#ifdef PL_DEBUG_REMOTE
void pl_bootsel_button_set_rate(uint32_t hz) {
    s_rate_hz = hz > PL_BOOTSEL_RATE_MAX_HZ ? PL_BOOTSEL_RATE_MAX_HZ : hz;
    s_next_us = 0;
    s_stats = (typeof(s_stats)){
        .since_us = time_us_64(),
        .timeouts_at_reset = pl_xip_off_timeout_count(),
        .probes_at_reset = pl_xip_off_count(),
    };
    pl_log("btn: rate=%lu Hz, statistics cleared\r\n", (unsigned long)s_rate_hz);
}

void pl_bootsel_button_log_stats(void) {
    uint32_t p99_us = 0;
    uint32_t seen = 0;
    const uint32_t need = s_stats.samples - s_stats.samples / 100u;
    for (uint32_t i = 0; i < PL_BOOTSEL_HIST_BUCKETS && s_stats.samples != 0; i++) {
        seen += s_stats.hist[i];
        if (seen >= need) {
            p99_us = i;
            break;
        }
    }
    // Two short lines: the console is not line-atomic.
    pl_log("btn: rate=%lu ms=%lu samples=%lu presses=%lu timeouts=%lu probes=%lu\r\n", (unsigned long)s_rate_hz,
           (unsigned long)((time_us_64() - s_stats.since_us) / 1000u), (unsigned long)s_stats.samples,
           (unsigned long)s_stats.presses, (unsigned long)(pl_xip_off_timeout_count() - s_stats.timeouts_at_reset),
           (unsigned long)(pl_xip_off_count() - s_stats.probes_at_reset));
    pl_log("btn: irqoff_max_us=%lu irqoff_p99_us=%lu xipoff_max_us=%lu start_max_us=%lu park_max_us=%lu\r\n",
           (unsigned long)s_stats.irqoff_max_us, (unsigned long)p99_us, (unsigned long)s_stats.xip_off_max_us,
           (unsigned long)s_stats.start_max_us, (unsigned long)s_stats.park_max_us);
}
#endif
