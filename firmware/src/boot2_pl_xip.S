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

#if !defined(PICO_FLASH_SPI_CLKDIV)
#error "PICO_FLASH_SPI_CLKDIV not set by the board header"
#endif
#ifndef PICO_FLASH_SPI_RXDELAY
// Half clk_sys cycles; the SDK's own default for this divider.
#define PICO_FLASH_SPI_RXDELAY 2
#endif

#define INIT_M0_TIMING (\
    1                             << QMI_M0_TIMING_COOLDOWN_LSB |\
    QMI_M0_TIMING_PAGEBREAK_VALUE_1024 << QMI_M0_TIMING_PAGEBREAK_LSB |\
    7                             << QMI_M0_TIMING_MIN_DESELECT_LSB |\
    PICO_FLASH_SPI_RXDELAY        << QMI_M0_TIMING_RXDELAY_LSB |\
    PICO_FLASH_SPI_CLKDIV         << QMI_M0_TIMING_CLKDIV_LSB)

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
    ldr r3, =XIP_QMI_BASE
    // Format first, divider last: the ROM leaves a 03h read behind after a
    // flash write, which is only rated to 50 MHz.
    ldr r0, =INIT_M0_RCMD
    str r0, [r3, #QMI_M0_RCMD_OFFSET]
    ldr r0, =INIT_M0_RFMT
    str r0, [r3, #QMI_M0_RFMT_OFFSET]
    ldr r0, =INIT_M0_TIMING
    str r0, [r3, #QMI_M0_TIMING_OFFSET]
    bx lr

.global literals
literals:
.ltorg
