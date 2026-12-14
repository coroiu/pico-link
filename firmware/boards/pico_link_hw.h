/*
 * pico-sdk board header for the Pico Link custom board
 * (github.com/coroiu/pico-link-hw, hardware/): RP2350B + ESP32-WROOM-32UE
 * Bluetooth coprocessor + Crystalfontz CFAF240320A0-024SN (ST7789V) panel +
 * rotary encoder and A/B/X/Y buttons.
 *
 * Selected with `cmake -DPICO_BOARD=pico_link_hw` (firmware/CMakeLists.txt
 * adds this directory to PICO_BOARD_HEADER_DIRS). The firmware's own pin map
 * for this board is in src/board.h, not here.
 *
 * Adapted from pico-link-hw's firmware/boards/pico_link_hw.h (its hardware
 * test firmware). That copy uses pico-sdk 2.2's pico_board_cmake_set() macro;
 * this repository pins pico-sdk 2.1.1, which reads the `// pico_cmake_set`
 * comment form below instead.
 */

// -----------------------------------------------------
// NOTE: THIS HEADER IS ALSO INCLUDED BY ASSEMBLER SO
//       SHOULD ONLY CONSIST OF PREPROCESSOR DIRECTIVES
// -----------------------------------------------------

// pico_cmake_set PICO_PLATFORM=rp2350

// Deliberately NO `pico_cmake_set PICO_CYW43_SUPPORTED = 1`: this board has no
// CYW43 radio. GPIO23/24/25/29, which the Pico 2 W family wires to the radio,
// are encoder/button/LCD lines here. Leaving it unset means pico-sdk does not
// even define the pico_cyw43_arch / pico_btstack_cyw43 targets, so nothing
// that could drive those pins can be linked in by accident.

#ifndef _BOARDS_PICO_LINK_HW_H
#define _BOARDS_PICO_LINK_HW_H

// For board detection.
#define PICO_LINK_HW

// U101 is an RP2350B (QFN-80, 48 GPIOs).
#define PICO_RP2350A 0

// No PICO_DEFAULT_UART / I2C / SPI / LED / WS2812 / VSYS pin: GPIO0/1 and
// GPIO4-7 go to the ESP32, and there is no LED or VSYS sense line. Leaving
// the defaults undefined keeps pico-sdk code (stdio UART, examples) from
// claiming those pins.

// Y101 is a 12 MHz ABM8-272-T3, the part on Raspberry Pi's reference design.
// Same longer start-up delay as the Pico 2 board header.
#ifndef PICO_XOSC_STARTUP_DELAY_MULTIPLIER
#define PICO_XOSC_STARTUP_DELAY_MULTIPLIER 64
#endif

// U102: W25Q128JVSIQ, 16 MB QSPI NOR flash (same part and settings as the
// Pimoroni Pico Plus 2 W header).
#define PICO_BOOT_STAGE2_CHOOSE_W25Q080 1

#ifndef PICO_FLASH_SPI_CLKDIV
#define PICO_FLASH_SPI_CLKDIV 2
#endif

// pico_cmake_set_default PICO_FLASH_SIZE_BYTES = (16 * 1024 * 1024)
#ifndef PICO_FLASH_SIZE_BYTES
#define PICO_FLASH_SIZE_BYTES (16 * 1024 * 1024)
#endif

// pico_cmake_set_default PICO_RP2350_A2_SUPPORTED = 1
#ifndef PICO_RP2350_A2_SUPPORTED
#define PICO_RP2350_A2_SUPPORTED 1
#endif

#endif
