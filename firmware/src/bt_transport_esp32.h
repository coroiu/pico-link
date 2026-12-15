// Constants shared by bt_transport_esp32.c and hal_uart_dma_rp2350.c.
#pragma once
#include <stdint.h>

// Fixed at compile time on both ends: BTstack has no chipset driver for the
// ESP32 so it never changes baud, and the Espressif controller example has no
// runtime baud command. Must equal the
// controller build's runtime bt_cfg.hci_uart_baudrate (3 Mbaud patch:
// .planning/design/2026-12-06-esp32-hci-3mbaud.patch; a stock example image is
// 921600 -- then build with -DPL_ESP32_HCI_BAUD=921600 -DPL_BT_LDAC_MAX_KBPS=330).
#ifndef PL_ESP32_HCI_BAUD
#define PL_ESP32_HCI_BAUD 3000000
#endif

// Time from EN release until HCI is expected to answer (to be tightened once
// measured: 5/5 reliable down to 100 ms warm, 250 leaves margin).
#ifndef PL_ESP32_BOOT_MS
#define PL_ESP32_BOOT_MS 250
#endif

// HAL counters for the BT4 utilisation measurement.
void pl_hci_uart_stats(uint32_t *tx_blocks, uint32_t *rx_blocks, uint32_t *tx_bytes,
                       uint32_t *rx_bytes);

// Controller version, read from its UART0 boot log (bead pico-link-l9py.2).
// Core 0 / main loop only.
typedef enum {
    PL_ESP_VER_UNKNOWN = 0, // capture still running (or never started)
    PL_ESP_VER_OK,          // version string valid
    PL_ESP_VER_NO_BANNER,   // window ended without an "App version:" line
} pl_esp_ver_state_t;

// Main loop, every iteration: ends the capture (found, or ~1.5 s after EN
// release), releases uart0 and GPIO1, caches the result, logs one line.
void pl_esp_version_poll(void);
// Stop the capture now and release uart0 (idempotent). The ESP32 updater calls
// this before it takes uart0.
void pl_esp_version_stop(void);
// Copies the cached 32-byte NUL-terminated version ("" unless OK) and returns
// the state.
pl_esp_ver_state_t pl_esp_version_get(char out[32]);
