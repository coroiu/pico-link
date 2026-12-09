// XIP setup ("boot2") that runs the flash at clk_sys / PICO_FLASH_SPI_CLKDIV
// (75 MHz at 150 MHz), bead pico-link-r1l6.
//
// With PICO_EMBED_XIP_SETUP=1, crt0 runs this once and keeps a copy in boot
// RAM, and hardware_flash calls that copy after every erase/program/do_cmd.
// So the faster timing needs no re-apply code of ours.
//
// Same read mode as the RP2350 bootrom chose on these boards (EBh quad I/O,
// serial command prefix on every access, 4 dummy clocks, MIN_DESELECT 7,
// 1024-byte page break): only CLKDIV differs from the bootrom's 3. The stock
// boot2_w25q080 is not used because it switches to continuous read, can write
// the flash status registers, and leaves MIN_DESELECT 0 (6.7 ns /CS high at
// 75 MHz, below the part's 10 ns tSHSL1).
//
// Only for W25Q128JV (Pimoroni Pico Plus 2 W: -JVPIQ; pico_link_hw:
// -JVSIQ): quad I/O rated 133 MHz at 3.0-3.6 V, 104 MHz at 2.7-3.0 V. Both
// are -IQ parts, which ship with QE set (JEDEC EF 40 18). Touches only QMI window 0, not the pads or the PSRAM
// window. Must stay position independent and fit 252 bytes.

#include "pico/asm_helper.S"
#include "hardware/regs/addressmap.h"
#include "hardware/regs/qmi.h"
#include "hardware/regs/resets.h"
#include "hardware/regs/pads_bank0.h"
#include "hardware/regs/sio.h"
#include "board.h"

// Safe mode (bead pico-link-c56b), pico_link_hw only. This code runs before
// the knob-held-to-BOOTSEL hook (board_early_init.c) and that board's PCB
// BOOTSEL button faces into the PCB, so a bad fast-flash boot could not be
// recovered. If the encoder knob reads low (pressed) here, return without
// touching the QMI, leaving the bootrom's 50 MHz timing, so the hook can then
// run and enter BOOTSEL. One sample only; the hook does the debounced check.
// Peripherals are not out of reset at this point, so release IO_BANK0 and
// PADS_BANK0 first (safe to repeat; hardware_flash re-runs this copy after
// every flash write, and each run costs ~82 us at 150 MHz, 1-2 ms on the ROSC at boot).
#if defined(PICO_LINK_HW)
#define PL_BOOT2_KNOB 1
#define PL_KNOB_PAD (PADS_BANK0_BASE + PADS_BANK0_GPIO0_OFFSET + 4 * PL_BOARD_INPUT_PIN_ENC_SW)
// IE | PUE | SCHMITT; ISO and PDE clear.
#define PL_KNOB_PAD_CFG (PADS_BANK0_GPIO0_IE_BITS | PADS_BANK0_GPIO0_PUE_BITS | PADS_BANK0_GPIO0_SCHMITT_BITS)
#define PL_KNOB_RESETS (RESETS_RESET_IO_BANK0_BITS | RESETS_RESET_PADS_BANK0_BITS)
#ifndef PL_BOOT2_KNOB_INVERT_TEST
#define PL_BOOT2_KNOB_INVERT_TEST 0
#endif
#endif

#if !defined(PICO_FLASH_SPI_CLKDIV)
#error "PICO_FLASH_SPI_CLKDIV not set by the board header"
#endif
#ifndef PICO_FLASH_SPI_RXDELAY
// Half clk_sys cycles; the SDK's own default for this divider.
#define PICO_FLASH_SPI_RXDELAY 2
#endif

#define INIT_M0_TIMING(div) (\
    1                             << QMI_M0_TIMING_COOLDOWN_LSB |\
    QMI_M0_TIMING_PAGEBREAK_VALUE_1024 << QMI_M0_TIMING_PAGEBREAK_LSB |\
    7                             << QMI_M0_TIMING_MIN_DESELECT_LSB |\
    PICO_FLASH_SPI_RXDELAY        << QMI_M0_TIMING_RXDELAY_LSB |\
    (div)                         << QMI_M0_TIMING_CLKDIV_LSB)
#define INIT_M0_TIMING_FAST INIT_M0_TIMING(PICO_FLASH_SPI_CLKDIV)
// The bootrom's own divider on these boards (M0 timing 0x...7203).
#define INIT_M0_TIMING_SAFE INIT_M0_TIMING(3)

// EBh, mode byte 00h (not Axh, so no continuous read).
#define INIT_M0_RCMD (0xeb << QMI_M0_RCMD_PREFIX_LSB)

#define INIT_M0_RFMT (\
    QMI_M0_RFMT_PREFIX_WIDTH_VALUE_S << QMI_M0_RFMT_PREFIX_WIDTH_LSB |\
    QMI_M0_RFMT_ADDR_WIDTH_VALUE_Q   << QMI_M0_RFMT_ADDR_WIDTH_LSB |\
    QMI_M0_RFMT_SUFFIX_WIDTH_VALUE_Q << QMI_M0_RFMT_SUFFIX_WIDTH_LSB |\
    QMI_M0_RFMT_DUMMY_WIDTH_VALUE_Q  << QMI_M0_RFMT_DUMMY_WIDTH_LSB |\
    QMI_M0_RFMT_DATA_WIDTH_VALUE_Q   << QMI_M0_RFMT_DATA_WIDTH_LSB |\
    QMI_M0_RFMT_PREFIX_LEN_VALUE_8   << QMI_M0_RFMT_PREFIX_LEN_LSB |\
    QMI_M0_RFMT_SUFFIX_LEN_VALUE_8   << QMI_M0_RFMT_SUFFIX_LEN_LSB |\
    QMI_M0_RFMT_DUMMY_LEN_VALUE_16   << QMI_M0_RFMT_DUMMY_LEN_LSB)

pico_default_asm_setup
.section .text

// Called as an ordinary function (crt0 and hardware_flash), from RAM.
regular_func _stage2_boot
#ifdef PL_BOOT2_KNOB
    // Release IO_BANK0 + PADS_BANK0 from reset (atomic clear alias), wait.
    ldr r3, =RESETS_BASE
    ldr r0, =PL_KNOB_RESETS
    ldr r1, =(RESETS_BASE + REG_ALIAS_CLR_BITS)
    str r0, [r1]
    ldr r1, =0x10000            // bound the wait; on timeout take the safe branch
1:  ldr r2, [r3, #RESETS_RESET_DONE_OFFSET]
    mvns r2, r2
    tst r0, r2
    beq 4f
    subs r1, #1
    bne 1b
    ldr r2, =INIT_M0_TIMING_SAFE
    b 3f
4:
    // Knob pad: input, pull-up, no isolation; then let it settle.
    ldr r1, =PL_KNOB_PAD
    movs r2, #PL_KNOB_PAD_CFG
    str r2, [r1]
    ldr r2, =0x1000
2:  subs r2, #1
    bne 2b
    ldr r1, =SIO_BASE
    ldr r2, [r1, #SIO_GPIO_IN_OFFSET]
    ldr r0, =(1 << PL_BOARD_INPUT_PIN_ENC_SW)
    tst r2, r0
    ldr r2, =INIT_M0_TIMING_FAST // ldr leaves the flags alone
#if PL_BOOT2_KNOB_INVERT_TEST
    beq 3f                      // bench-only: safe timing when HIGH, to prove the read
#else
    bne 3f
#endif
    ldr r2, =INIT_M0_TIMING_SAFE // low = knob held: the bootrom's CLKDIV
3:
#endif
    ldr r3, =XIP_QMI_BASE
    // Format first, divider last: the ROM leaves a 03h read behind after a
    // flash write, which is only rated to 50 MHz.
    ldr r0, =INIT_M0_RCMD
    str r0, [r3, #QMI_M0_RCMD_OFFSET]
    ldr r0, =INIT_M0_RFMT
    str r0, [r3, #QMI_M0_RFMT_OFFSET]
#ifdef PL_BOOT2_KNOB
    str r2, [r3, #QMI_M0_TIMING_OFFSET]
#else
    ldr r0, =INIT_M0_TIMING_FAST
    str r0, [r3, #QMI_M0_TIMING_OFFSET]
#endif
    bx lr

.global literals
literals:
.ltorg
