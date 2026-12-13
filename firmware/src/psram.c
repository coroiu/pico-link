// Bead pico-link-24wp.9: PSRAM bring-up. See psram.h and
// .planning/design/2026-12-06-psram-bringup.md (D2-D7, sec 7).
//
// Ported from pico-link-hw firmware/src/test_memory.c:148-235 (psram_setup,
// psram_timing, qmi_transfer, qmi_wait_idle). That code's README states it
// NEVER RAN ON HARDWARE, so the sequence here is unproven until T1-T5 run.
// Changes from the port:
//  - GPIO47 is explicitly handed to QMI (GPIO_FUNC_XIP_CS1) first; the
//    original relied on the board init having done so.
//  - The verbatim SRAM-resident part is split from the flash-resident
//    policy: everything that turns QMI direct mode on is named
//    pl_psram_rt_* and __no_inline_not_in_flash_func, so
//    cmake/check_psram_not_in_flash.cmake can verify it by name.
//  - Added a gate-then-QPI ordering: QPI (0x35) is only entered after the ID
//    matches, and PL_PSRAM_FORCE_FAIL skips it entirely (T5).
//  - Failure path (design sec 7): GPIO47 back to SIO high, M1 registers
//    zeroed, WRITABLE_M1 cleared, so a stray access faults rather than
//    corrupting silently.
//  - The bring-up smoke test (first/last 4 KB + walking ones) is added; the
//    original had only a full-8MB pass. The full pass lives in psram_test.c.
//  - Timing: same formula, but RXDELAY/CLKDIV both = div (as the original).
//  - Status in a struct + pl_log line instead of console_verdict().
#include "psram.h"

#include <stdint.h>
#include <stddef.h>

#include "hardware/clocks.h"
#include "hardware/gpio.h"
#include "hardware/regs/addressmap.h"
#include "hardware/structs/qmi.h"
#include "hardware/structs/xip_ctrl.h"
#include "hardware/sync.h"
#include "pico/stdlib.h"

#include "usb_pump.h"

// QMI CS1 is GPIO47 on both boards (custom: U103, board.h; Pimoroni:
// PIMORONI_PICO_PLUS2_W_PSRAM_CS_PIN in its board header).
#define PSRAM_CS_PIN 47
#define PSRAM_MAX_HZ (75u * 1000u * 1000u)
#define QMI_SPIN_LIMIT 1000000u

// ---- region table sanity (design D6) -------------------------------------
#define REGION_END(name) (name##_OFFSET + name##_SIZE)
_Static_assert(REGION_END(PL_PSRAM_ART0) <= PL_PSRAM_ART1_OFFSET, "ART0 overlaps ART1");
_Static_assert(REGION_END(PL_PSRAM_ART1) <= PL_PSRAM_FRAME666_OFFSET, "ART1 overlaps FRAME666");
_Static_assert(REGION_END(PL_PSRAM_FRAME666) <= PL_PSRAM_XFADE_OFFSET, "FRAME666 overlaps XFADE");
_Static_assert(REGION_END(PL_PSRAM_XFADE) <= PL_PSRAM_SIZE_BYTES, "regions exceed 8 MB");
_Static_assert((PL_PSRAM_XFADE_OFFSET % 1024u) == 0, "XFADE not 1 KB aligned");
_Static_assert((PL_PSRAM_ART0_OFFSET % 1024u) == 0, "ART0 not 1 KB aligned");
_Static_assert((PL_PSRAM_ART1_OFFSET % 1024u) == 0, "ART1 not 1 KB aligned");
_Static_assert((PL_PSRAM_FRAME666_OFFSET % 1024u) == 0, "FRAME666 not 1 KB aligned");

static pl_psram_info_t s_info;

// ---- SRAM-resident QMI direct-mode code ----------------------------------
// Direct mode turns XIP off: nothing here may execute from or read flash.
// Hence no calls into flash-resident functions, no string literals, and
// loops bounded by constants/spin limits.

static bool __no_inline_not_in_flash_func(pl_psram_rt_wait_idle)(void) {
    for (uint32_t i = 0; i < QMI_SPIN_LIMIT; i++) {
        if (!(qmi_hw->direct_csr & QMI_DIRECT_CSR_BUSY_BITS)) return true;
    }
    return false;
}

static void __no_inline_not_in_flash_func(pl_psram_rt_pause)(void) {
    for (volatile int i = 0; i < 200; i++) {
    }
}

// One CS1-framed transfer of single-bit SPI bytes.
static bool __no_inline_not_in_flash_func(pl_psram_rt_transfer)(const uint8_t *tx, uint8_t *rx, size_t count) {
    bool ok = true;
    hw_set_bits(&qmi_hw->direct_csr, QMI_DIRECT_CSR_ASSERT_CS1N_BITS);
    for (size_t i = 0; i < count && ok; i++) {
        qmi_hw->direct_tx = tx[i];
        uint32_t spins = 0;
        while ((qmi_hw->direct_csr & QMI_DIRECT_CSR_RXEMPTY_BITS) && ++spins < QMI_SPIN_LIMIT) {
        }
        ok = spins < QMI_SPIN_LIMIT;
        if (ok) rx[i] = (uint8_t)qmi_hw->direct_rx;
    }
    ok = pl_psram_rt_wait_idle() && ok;
    hw_clear_bits(&qmi_hw->direct_csr, QMI_DIRECT_CSR_ASSERT_CS1N_BITS);
    pl_psram_rt_pause();
    return ok;
}

bool pl_psram_rt_setup(uint8_t id_out[3], uint32_t timing, bool force_fail, bool *configured);

// Resets the chip, reads its ID and (if it is an APS6404L and not forced to
// fail) enters QPI and programs M1. id_out gets MF ID, KGD, EID. Returns
// false on QMI timeout. *configured is set when M1 was programmed.
// Interrupts are disabled by the caller's save_and_disable_interrupts here.
bool __no_inline_not_in_flash_func(pl_psram_rt_setup)(uint8_t id_out[3], uint32_t timing, bool force_fail,
                                                      bool *configured) {
    uint8_t tx[12];
    uint8_t rx[12];
    for (int i = 0; i < 12; i++) {
        ((volatile uint8_t *)tx)[i] = 0;
        ((volatile uint8_t *)rx)[i] = 0;
    }
    *configured = false;

    uint32_t irq = save_and_disable_interrupts();
    uint32_t saved_csr = qmi_hw->direct_csr;
    // CLKDIV 30: slow clock for the serial commands.
    qmi_hw->direct_csr = 30u << QMI_DIRECT_CSR_CLKDIV_LSB | QMI_DIRECT_CSR_EN_BITS;
    bool ok = pl_psram_rt_wait_idle();

    // The chip is not reset with the RP2350 and may still be in QPI from the
    // last boot: send "exit QPI" (0xF5) as a quad transfer.
    hw_set_bits(&qmi_hw->direct_csr, QMI_DIRECT_CSR_ASSERT_CS1N_BITS);
    qmi_hw->direct_tx = QMI_DIRECT_TX_OE_BITS | QMI_DIRECT_TX_NOPUSH_BITS |
                        (QMI_DIRECT_TX_IWIDTH_VALUE_Q << QMI_DIRECT_TX_IWIDTH_LSB) | 0xf5u;
    ok = pl_psram_rt_wait_idle() && ok;
    hw_clear_bits(&qmi_hw->direct_csr, QMI_DIRECT_CSR_ASSERT_CS1N_BITS);
    pl_psram_rt_pause();

    tx[0] = 0x66; // reset enable
    ok = pl_psram_rt_transfer(tx, rx, 1) && ok;
    tx[0] = 0x99; // reset
    ok = pl_psram_rt_transfer(tx, rx, 1) && ok;
    for (volatile int i = 0; i < 20000; i++) {
    }
    tx[0] = 0x9f; // read ID: 3 address bytes, then MF ID, KGD, EID
    ok = pl_psram_rt_transfer(tx, rx, 12) && ok;
    for (int i = 0; i < 3; i++) ((volatile uint8_t *)id_out)[i] = rx[4 + i];

    bool present = ok && rx[4] == 0x0d && rx[5] == 0x5d && !force_fail;
    if (present) {
        tx[0] = 0x35; // enter QPI
        ok = pl_psram_rt_transfer(tx, rx, 1);
    }
    qmi_hw->direct_csr = saved_csr; // direct mode off again

    if (present && ok) {
        qmi_hw->m[1].timing = timing;
        // Fast read quad (0xEB), 6 dummy clocks (24 bits); quad write (0x38).
        qmi_hw->m[1].rfmt =
            QMI_M1_RFMT_PREFIX_WIDTH_VALUE_Q << QMI_M1_RFMT_PREFIX_WIDTH_LSB |
            QMI_M1_RFMT_ADDR_WIDTH_VALUE_Q << QMI_M1_RFMT_ADDR_WIDTH_LSB |
            QMI_M1_RFMT_SUFFIX_WIDTH_VALUE_Q << QMI_M1_RFMT_SUFFIX_WIDTH_LSB |
            QMI_M1_RFMT_DUMMY_WIDTH_VALUE_Q << QMI_M1_RFMT_DUMMY_WIDTH_LSB |
            QMI_M1_RFMT_DATA_WIDTH_VALUE_Q << QMI_M1_RFMT_DATA_WIDTH_LSB |
            QMI_M1_RFMT_PREFIX_LEN_VALUE_8 << QMI_M1_RFMT_PREFIX_LEN_LSB |
            QMI_M1_RFMT_DUMMY_LEN_VALUE_24 << QMI_M1_RFMT_DUMMY_LEN_LSB;
        qmi_hw->m[1].rcmd = 0xeb;
        qmi_hw->m[1].wfmt =
            QMI_M1_WFMT_PREFIX_WIDTH_VALUE_Q << QMI_M1_WFMT_PREFIX_WIDTH_LSB |
            QMI_M1_WFMT_ADDR_WIDTH_VALUE_Q << QMI_M1_WFMT_ADDR_WIDTH_LSB |
            QMI_M1_WFMT_SUFFIX_WIDTH_VALUE_Q << QMI_M1_WFMT_SUFFIX_WIDTH_LSB |
            QMI_M1_WFMT_DUMMY_WIDTH_VALUE_Q << QMI_M1_WFMT_DUMMY_WIDTH_LSB |
            QMI_M1_WFMT_DATA_WIDTH_VALUE_Q << QMI_M1_WFMT_DATA_WIDTH_LSB |
            QMI_M1_WFMT_PREFIX_LEN_VALUE_8 << QMI_M1_WFMT_PREFIX_LEN_LSB;
        qmi_hw->m[1].wcmd = 0x38;
        hw_set_bits(&xip_ctrl_hw->ctrl, XIP_CTRL_WRITABLE_M1_BITS);
        *configured = true;
    }
    restore_interrupts(irq);
    return ok;
}

// ---- flash-resident policy -----------------------------------------------

// QMI M1 timing for the current clk_sys. Returns the timing word, *sck_hz the
// resulting SCK. Same formula as pico-link-hw psram_timing(); recomputed from
// clock_get_hz() so a future clock change cannot silently break it.
static uint32_t psram_timing(uint32_t *sck_hz) {
    uint32_t sys = clock_get_hz(clk_sys);
    uint32_t div = (sys + PSRAM_MAX_HZ - 1) / PSRAM_MAX_HZ;
    if (div < 2) div = 2;
    *sck_hz = sys / div;
    uint32_t mhz = sys / 1000000;
    // CS may stay low 8 us at most (tCEM; units of 64 sysclks) and must stay
    // high 50 ns between accesses.
    uint32_t max_select = 8 * mhz / 64;
    uint32_t min_deselect = (50 * mhz + 999) / 1000;
    min_deselect = min_deselect > (div + 1) / 2 ? min_deselect - (div + 1) / 2 : 0;
    return 1u << QMI_M1_TIMING_COOLDOWN_LSB |
           QMI_M1_TIMING_PAGEBREAK_VALUE_1024 << QMI_M1_TIMING_PAGEBREAK_LSB |
           max_select << QMI_M1_TIMING_MAX_SELECT_LSB |
           min_deselect << QMI_M1_TIMING_MIN_DESELECT_LSB |
           div << QMI_M1_TIMING_RXDELAY_LSB |
           div << QMI_M1_TIMING_CLKDIV_LSB;
}

static void psram_fail_safe_state(void) {
    // M1 unconfigured, writes disallowed, CS back to the board-init safe state
    // (SIO output high, see board_early_init.c): any stray access faults.
    hw_clear_bits(&xip_ctrl_hw->ctrl, XIP_CTRL_WRITABLE_M1_BITS);
    qmi_hw->m[1].timing = 0;
    qmi_hw->m[1].rfmt = 0;
    qmi_hw->m[1].rcmd = 0;
    qmi_hw->m[1].wfmt = 0;
    qmi_hw->m[1].wcmd = 0;
    gpio_init(PSRAM_CS_PIN);
    gpio_put(PSRAM_CS_PIN, 1);
    gpio_set_dir(PSRAM_CS_PIN, GPIO_OUT);
}

static bool psram_smoke_test(void) {
    volatile uint32_t *p = (volatile uint32_t *)PL_PSRAM_UNCACHED_BASE;
    const uint32_t words = PL_PSRAM_SIZE_BYTES / 4u;
    const uint32_t span = 4096u / 4u;
    // First and last 4 KB.
    for (uint32_t i = 0; i < span; i++) {
        p[i] = (i * 0x9e3779b1u) ^ 0xA5A5A5A5u;
        p[words - span + i] = (i * 0x85ebca6bu) ^ 0x5A5A5A5Au;
    }
    for (uint32_t i = 0; i < span; i++) {
        if (p[i] != ((i * 0x9e3779b1u) ^ 0xA5A5A5A5u)) return false;
        if (p[words - span + i] != ((i * 0x85ebca6bu) ^ 0x5A5A5A5Au)) return false;
    }
    // Walking ones: a unique word at every power-of-two word offset, then read
    // all back (an address-line alias shows as a clobbered value).
    for (uint32_t off = 1; off < words; off <<= 1) p[off] = 0xC0DE0000u ^ off;
    for (uint32_t off = 1; off < words; off <<= 1) {
        if (p[off] != (0xC0DE0000u ^ off)) return false;
    }
    return true;
}

bool pl_psram_init(void) {
    uint64_t t0 = time_us_64();
    s_info = (pl_psram_info_t){0};
#ifdef PL_PSRAM_FORCE_FAIL
    s_info.forced_fail = true;
#endif

    // Hand GPIO47 to QMI (it is SIO-high from board_early_init.c); QMI drives
    // CS1 high when idle.
    gpio_set_function(PSRAM_CS_PIN, GPIO_FUNC_XIP_CS1);

    uint32_t sck_hz = 0;
    uint32_t timing = psram_timing(&sck_hz);
    uint8_t id[3] = {0, 0, 0};
    bool configured = false;
    bool io_ok = pl_psram_rt_setup(id, timing, s_info.forced_fail, &configured);
    s_info.mf_id = id[0];
    s_info.kgd = id[1];
    s_info.eid = id[2];

    if (s_info.forced_fail) {
        s_info.reason = "forced failure (PL_PSRAM_FORCE_FAIL)";
    } else if (!io_ok) {
        s_info.reason = "QMI timeout";
    } else if (id[0] != 0x0d || id[1] != 0x5d) {
        s_info.reason = "ID mismatch (expected 0D 5D)";
    } else if (!configured) {
        s_info.reason = "M1 not configured";
    } else {
        s_info.timing = timing;
        s_info.sck_mhz = (uint8_t)(sck_hz / 1000000u);
        s_info.smoke_pass = psram_smoke_test();
        if (!s_info.smoke_pass) s_info.reason = "smoke test mismatch";
    }

    s_info.ok = (s_info.reason == NULL);
    if (!s_info.ok) {
        s_info.sck_mhz = 0;
        psram_fail_safe_state();
    }
    s_info.init_us = (uint32_t)(time_us_64() - t0);
    return s_info.ok;
}

bool pl_psram_ok(void) { return s_info.ok; }

const pl_psram_info_t *pl_psram_info(void) { return &s_info; }

static const uint32_t k_offsets[PL_PSRAM_REGION_COUNT] = {PL_PSRAM_ART0_OFFSET, PL_PSRAM_ART1_OFFSET,
                                                           PL_PSRAM_FRAME666_OFFSET, PL_PSRAM_XFADE_OFFSET};
static const uint32_t k_sizes[PL_PSRAM_REGION_COUNT] = {PL_PSRAM_ART0_SIZE, PL_PSRAM_ART1_SIZE,
                                                         PL_PSRAM_FRAME666_SIZE, PL_PSRAM_XFADE_SIZE};

uint8_t *pl_psram_region(pl_psram_region_t r) {
    if (!s_info.ok || (unsigned)r >= PL_PSRAM_REGION_COUNT) return NULL;
    return (uint8_t *)(uintptr_t)(PL_PSRAM_UNCACHED_BASE + k_offsets[r]);
}

size_t pl_psram_region_size(pl_psram_region_t r) {
    return ((unsigned)r < PL_PSRAM_REGION_COUNT) ? k_sizes[r] : 0u;
}

void pl_psram_log_boot_result(void) {
    if (s_info.ok) {
        pl_log("psram: OK id %02X %02X %02X 8MB %uMHz timing=0x%08lX smoke=pass init=%luus\r\n",
               s_info.mf_id, s_info.kgd, s_info.eid, (unsigned)s_info.sck_mhz, (unsigned long)s_info.timing,
               (unsigned long)s_info.init_us);
    } else {
        pl_log("psram: DISABLED (%s) id %02X %02X %02X smoke=%s init=%luus\r\n", s_info.reason, s_info.mf_id,
               s_info.kgd, s_info.eid, s_info.smoke_pass ? "pass" : "fail", (unsigned long)s_info.init_us);
    }
}
