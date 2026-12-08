// See flash_clk.h.
#include "flash_clk.h"

#include <stdint.h>

#include "hardware/clocks.h"
#include "hardware/flash.h"
#include "hardware/structs/qmi.h"
#include "hardware/sync.h"

#include "flash_lockout.h"
#include "usb_pump.h"

static uint32_t s_boot_timing;
static uint32_t s_seen_writes;
static uint32_t s_seen_timing;

static void log_m0(const char *when, uint32_t writes) {
    const uint32_t timing = qmi_hw->m[0].timing;
    const uint32_t div = (timing & QMI_M0_TIMING_CLKDIV_BITS) >> QMI_M0_TIMING_CLKDIV_LSB;
    pl_log("flash-clk: %s writes=%lu M0 timing=0x%08lX rfmt=0x%08lX rcmd=0x%08lX sck=%luMHz%s\r\n", when,
           (unsigned long)writes, (unsigned long)timing, (unsigned long)qmi_hw->m[0].rfmt,
           (unsigned long)qmi_hw->m[0].rcmd, (unsigned long)(clock_get_hz(clk_sys) / (div ? div : 256u) / 1000000u),
           timing == s_boot_timing ? "" : " CHANGED-FROM-BOOT");
}

void pl_flash_clk_boot_log(void) {
    s_boot_timing = qmi_hw->m[0].timing;
    s_seen_timing = s_boot_timing;
    log_m0("boot", 0);
#ifdef PL_DEBUG_REMOTE
    // JEDEC ID of the fitted part. boot2_pl_xip.S expects EF 40 18 (-IQ, QE
    // set); EF 70 18 ships with QE clear and is not supported. This also runs
    // the SDK's exit-XIP / re-enter-XIP path once.
    const uint8_t tx[4] = {0x9f, 0, 0, 0};
    uint8_t rx[4] = {0};
    const uint32_t irq = save_and_disable_interrupts();
    flash_do_cmd(tx, rx, sizeof tx);
    restore_interrupts(irq);
    pl_log("flash-clk: jedec %02X %02X %02X\r\n", rx[1], rx[2], rx[3]);
    log_m0("after-jedec", 0);
#endif
}

void pl_flash_clk_poll(void) {
    const uint32_t writes = pl_flash_lockout_write_count();
    const uint32_t timing = qmi_hw->m[0].timing;
    if (writes != s_seen_writes) {
        s_seen_writes = writes;
        s_seen_timing = timing;
        log_m0("after-write", writes);
    } else if (timing != s_seen_timing) {
        s_seen_timing = timing;
        log_m0("poll", writes);
    }
}
