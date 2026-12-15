// Per-board pin map and capabilities. The board is chosen at compile time by
// PICO_BOARD (firmware/CMakeLists.txt); each pico-sdk board header defines a
// detection macro, which this file keys on:
//
//   default, PICO_BOARD=pimoroni_pico_plus2_w_rp2350 (or any other CYW43
//   board with the same Pico form factor):
//     Pimoroni Pico Plus 2 W + Waveshare Pico-LCD-1.3 (240x240 ST7789,
//     5-way joystick, A/B/X/Y).
//
//   PICO_BOARD=pico2_w: stock Raspberry Pi Pico 2 W, headless (no display,
//     no buttons, no PSRAM; onboard LED status; controlled from the web
//     companion). See .planning/decisions/2026-12-14-headless-pico2w.md.
//
//   PICO_BOARD=pico_link_hw (PICO_LINK_HW, firmware/boards/pico_link_hw.h):
//     the custom board, github.com/coroiu/pico-link-hw. Pins are copied from
//     that repository's firmware/src/board_pins.h, which was read from the
//     KiCad netlist and exercised on the first assembled board (all but the
//     display). No CYW43: Bluetooth comes from the ESP32 over HCI UART1
//     (bt_transport_esp32.c + hal_uart_dma_rp2350.c, bead pico-link-6r79.2).
//
// Only the pins the firmware actually drives or reads are given PL_BOARD_*
// names; the rest of the custom board's map is listed for reference so that
// nobody repurposes a pin that is an output of another part.
#ifndef PICO_LINK_BOARD_H
#define PICO_LINK_BOARD_H

// Pulls in pico-sdk's generated config, which includes the board header that
// defines (or not) PICO_LINK_HW. Without it the #if below would silently fall
// through to the default board.
#include "pico.h"

#if defined(PICO_LINK_HW)

#define PL_BOARD_NAME "pico_link_hw"
#define PL_BOARD_HAS_CYW43 0
// Beads pico-link-6r79.4/.6: at 921600 baud the ESP32 HCI link carries ~737 kbps
// and LDAC 990 collapsed it (stop_queue_full 7.5M, resync_drops 161k), so 330
// was the cap. With the ESP32 controller at 3 Mbaud (PL_ESP32_HCI_BAUD, see
// bt_transport_esp32.h) 990 runs clean (3 min soak, queue_full 0, by ear OK).
// If the ESP32 runs a 921600 image, build with -DPL_BT_LDAC_MAX_KBPS=330.
// 0 = unlimited.
#ifndef PL_BT_LDAC_MAX_KBPS
#define PL_BT_LDAC_MAX_KBPS 990
#endif
// Rotary encoder push + A/B/X/Y; no joystick. Encoder rotation (GPIO22/23)
// is decoded to Up/Down intents in input.c (2 steps per detent).
#define PL_BOARD_HAS_DPAD 0

// Display J501, ST7789V in 4-wire SPI mode. GPIO30/31 are SPI1 SCK/TX in the
// RP2350 function table (same instance, spi1, as the default board);
// CS/DC/RST are plain SIO outputs, BL is PWM slice 9 channel A.
#define PL_BOARD_LCD_PIN_CS 29   // panel CS
#define PL_BOARD_LCD_PIN_SCK 30  // panel "RS" pin = SCL in SPI mode
#define PL_BOARD_LCD_PIN_MOSI 31 // panel SDA
#define PL_BOARD_LCD_PIN_DC 32   // panel "WR" pin = D/C in 4-wire SPI
#define PL_BOARD_LCD_PIN_RST 33  // panel RESET, active low
#define PL_BOARD_LCD_PIN_BL 34   // U501 AP3031 CTRL, high = on
// Backlight PWM (bead pico-link-3eic). CTRL goes straight to GPIO34 (no
// filter). At 25 kHz the 0.47uF output cap (C502) keeps the LEDs lit through
// much of each off-time, so duty barely changes brightness. Confirmed by ear
// and eye on hardware 2026-12-07: 200 Hz dims clearly and is silent; 500 Hz
// and 25 kHz were both faintly audible.
// Below 1 kHz the AP3031 soft-starts (~250us) on every pulse, so a lit level
// gets a minimum duty (60 permille = 300us at 200 Hz).
#define PL_BOARD_LCD_BL_PWM_HZ 200
#define PL_BOARD_LCD_BL_MIN_DUTY_PERMILLE 60
// Panel geometry as the UI sees it (landscape). The CFAF240320A0-024SN is
// 240x320 native; 320x240 is the landscape face (pico-link-24wp.14). GRAM
// offsets are 0 until pico-link-jcy7's bring-up measures them.
#define PL_BOARD_LCD_WIDTH 320
#define PL_BOARD_LCD_HEIGHT 240
#define PL_BOARD_LCD_X_OFFSET 0
#define PL_BOARD_LCD_Y_OFFSET 0
// Crystalfontz register init (PORCTRL/VCOMS/gamma...) from pico-link-hw
// test_display.c, run between MADCTL and INVON; see st7789.c.
#define PL_BOARD_LCD_CRYSTALFONTZ_INIT 1
// MADCTL, RGB order (BGR bit clear). 0xA0 = upright for the 2026-12-05 bench
// mounting (panel turned 180 deg, pico-link-xez4/xilk-xaq hookup); the
// production mounting is probably the 180-degree opposite, 0x60. UNVERIFIED
// on hardware (pico-link-jcy7). Single knob: change only this.
#define PL_BOARD_LCD_MADCTL 0xA0
#define PL_BOARD_LCD_INVERT 1 // INVON (Crystalfontz setting; bench-confirmed)
// Panel takes 18-bit (COLMOD 0x66) windows next to 16-bit ones on one frame
// (pico-link-gp08 diagnostic); album art goes out as RGB666. See
// .planning/design/2026-12-07-art-18bit.md.
#define PL_BOARD_LCD_ART666 1

// Inputs: all active low (switch to GND), external pull-ups R303-R309.
#define PL_BOARD_INPUT_PIN_ENC_SW 28 // encoder push switch (SW303 S2)
#define PL_BOARD_INPUT_PIN_ENC_A 22  // encoder channel A (SW303)
#define PL_BOARD_INPUT_PIN_ENC_B 23  // encoder channel B (SW303)
#define PL_BOARD_INPUT_PIN_A 24      // SW305
#define PL_BOARD_INPUT_PIN_B 25      // SW306
#define PL_BOARD_INPUT_PIN_X 26      // SW307
#define PL_BOARD_INPUT_PIN_Y 27      // SW308

// Driven once at boot to a safe state (main.c, pl_board_safe_pins_init),
// otherwise untouched:
#define PL_BOARD_PIN_PSRAM_CS 47 // U103 CS (QMI CS1); only a 100k pull-up (R105)
#define PL_BOARD_PIN_ESP_EN 20    // ESP32 EN, R201 10k pull-up; open-drain use only
#define PL_BOARD_PIN_ESP_BOOT0 21 // ESP32 IO0, R202 10k pull-up; open-drain use only

// Reference only unless noted:
//   GPIO4-7 are driven by hal_uart_dma_rp2350.c (uart1, GPIO_FUNC_UART on all four).
//   GPIO0  -> ESP32 RXD0 (uart0 TX)        GPIO1  <- ESP32 TXD0 (ESP32 drives)
//   GPIO4  -> ESP32 IO18 HCI RX (uart1 TX) GPIO5  <- ESP32 IO5 HCI TX (ESP32 drives)
//   GPIO6  <- ESP32 IO19 HCI RTS (ESP32 drives, uart1 CTS)
//   GPIO7  -> ESP32 IO23 HCI CTS (uart1 RTS)
//   GPIO40/41  USB-C CC1/CC2 sense through 10k (ADC0/ADC1)
//   GPIO2/3, 8-19, 35-39, 42-46: not connected

// Debug builds only (PL_DEBUG_FORCE_565, which CMake refuses without
// PL_DEBUG_REMOTE): time the 565 in-place path at 320x240.
#ifdef PL_DEBUG_FORCE_565
#undef PL_BOARD_LCD_ART666
#define PL_BOARD_LCD_ART666 0
#endif

#else // default: Pimoroni Pico Plus 2 W + Waveshare Pico-LCD-1.3

// The headless Pico 2 W shares this branch so the pin names below still
// compile; with the capability flags off, nothing drives or reads them.
#if defined(RASPBERRYPI_PICO2_W)
#define PL_BOARD_NAME "pico2_w"
#define PL_BOARD_HAS_DISPLAY 0
#define PL_BOARD_HAS_BUTTONS 0
#define PL_BOARD_HAS_PSRAM 0
#define PL_BOARD_HAS_STATUS_LED 1
// BOOTSEL is the one button (bootsel_button.c, pico-link-g40i.4).
#define PL_BOARD_HAS_BOOTSEL_BUTTON 1
#else
#define PL_BOARD_NAME "pimoroni_pico_plus2_w_rp2350"
#endif
#define PL_BOARD_HAS_CYW43 1
#define PL_BT_LDAC_MAX_KBPS 0 // unlimited (CYW43 SDIO/SPI transport has the headroom)
#define PL_BOARD_HAS_DPAD 1

// Waveshare Pico-LCD-1.3, ST7789 on spi1.
#define PL_BOARD_LCD_PIN_DC 8
#define PL_BOARD_LCD_PIN_CS 9
#define PL_BOARD_LCD_PIN_SCK 10
#define PL_BOARD_LCD_PIN_MOSI 11
#define PL_BOARD_LCD_PIN_RST 12
#define PL_BOARD_LCD_PIN_BL 13
// Backlight is switched directly; ~25 kHz (Waveshare demo's rate), duty as is.
#define PL_BOARD_LCD_BL_PWM_HZ 25000
#define PL_BOARD_LCD_BL_MIN_DUTY_PERMILLE 0
// Panel geometry and GRAM window offsets (added to CASET/RASET).
#define PL_BOARD_LCD_WIDTH 240
#define PL_BOARD_LCD_HEIGHT 240
#define PL_BOARD_LCD_X_OFFSET 0
#define PL_BOARD_LCD_Y_OFFSET 0
#define PL_BOARD_LCD_CRYSTALFONTZ_INIT 0
#define PL_BOARD_LCD_MADCTL 0x60
#define PL_BOARD_LCD_INVERT 1
// Off until mixed COLMOD is checked on this panel; art is then dithered into
// the RGB565 framebuffer by core.
#define PL_BOARD_LCD_ART666 0

// Joystick.
#define PL_BOARD_INPUT_PIN_UP 2
#define PL_BOARD_INPUT_PIN_DOWN 18
#define PL_BOARD_INPUT_PIN_LEFT 16
#define PL_BOARD_INPUT_PIN_RIGHT 20
#define PL_BOARD_INPUT_PIN_PRESS 3
// Buttons A/B/X/Y.
#define PL_BOARD_INPUT_PIN_A 15
#define PL_BOARD_INPUT_PIN_B 17
#define PL_BOARD_INPUT_PIN_X 19
#define PL_BOARD_INPUT_PIN_Y 21

#endif

// Every other board has the panel, the buttons and the PSRAM, and no status LED.
#ifndef PL_BOARD_HAS_DISPLAY
#define PL_BOARD_HAS_DISPLAY 1
#define PL_BOARD_HAS_BUTTONS 1
#define PL_BOARD_HAS_PSRAM 1
#define PL_BOARD_HAS_STATUS_LED 0
#endif

#ifndef PL_BOARD_HAS_BOOTSEL_BUTTON
#define PL_BOARD_HAS_BOOTSEL_BUTTON 0
#endif

// Whether bootsel_button.c is built: on a board that has the button, or as a
// debug-only timing probe elsewhere (CMake option PL_BOOTSEL_PROBE).
#if PL_BOARD_HAS_BOOTSEL_BUTTON || defined(PL_BOOTSEL_PROBE)
#define PL_BOOTSEL_SAMPLER 1
#else
#define PL_BOOTSEL_SAMPLER 0
#endif

// Rust UI heap arena (pico-link-24wp.22, .planning/design/2026-12-06-rust-heap-per-board.md).
// C owns the buffer and hands it to pl_ui_create(); it must hold the
// framebuffer (W*H*2) plus the non-framebuffer room below. 81,408 B is the
// original room (81,408 B, the measured-safe part of the 192 KiB arena on the
// 240x240 board). Cut to 65,536 B (pico-link-fl24.3): the honest 16 KiB main stack
// takes 8 KiB of RAM below 0x20080000, and libldac's ~24 KiB malloc must still fit
// under the _sbrk cap on the custom board (needed >= 7,060 B). Measured nonfb
// peak is 26,060 B, so 39 KB of margin stays. Revise from the `heap:` console line.
// Cut again to 45,056 B on every board (pico-link-f1rf.9, design
// .planning/design/2026-12-15-hires-memory-plan.md): the Hi-res PCM ring is a fixed
// 64 KiB (+32 KiB over the old ring) and this 20 KiB is part of what pays for it.
// Worst measured nonfb peak 26,060 B (custom) leaves 19.0 KB of margin (Pimoroni
// 24.5 KB); the rule is >= 16 KB, so a peak above 28.9 KB means stop and escalate.
#define PL_UI_HEAP_NONFB_BYTES 45056u
#define PL_BOARD_UI_HEAP_BYTES \
    ((uint32_t)PL_BOARD_LCD_WIDTH * PL_BOARD_LCD_HEIGHT * 2u + PL_UI_HEAP_NONFB_BYTES)

// What the Bluetooth link can carry, for every codec (0 = unlimited). The
// LDAC name above is the build override and stays as its alias.
#ifndef PL_BT_LINK_MAX_KBPS
#define PL_BT_LINK_MAX_KBPS PL_BT_LDAC_MAX_KBPS
#endif

// One predicate for "this board has the ESP32 controller" (the updater feature
// bit and GET_INFO's esp fields both use it).
#define PL_BOARD_HAS_ESP32 (!PL_BOARD_HAS_CYW43)

// SCO voice (HFP AG + USB headset mic). Always on for the custom board; on
// CYW43 boards it needs the pico-sdk #1461 SCO fix (vendor/cyw43439-btpatch,
// applied in bt.c) and is selected by the CMake option PL_CYW43_VOICE.
#ifndef PL_BOARD_HAS_VOICE
#if PL_BOARD_HAS_CYW43
#ifdef PL_CYW43_VOICE
#define PL_BOARD_HAS_VOICE 1
#else
#define PL_BOARD_HAS_VOICE 0
#endif
#else
#define PL_BOARD_HAS_VOICE 1
#endif
#endif

#endif // PICO_LINK_BOARD_H
