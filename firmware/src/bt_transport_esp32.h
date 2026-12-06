// Constants shared by bt_transport_esp32.c and hal_uart_dma_rp2350.c.
#pragma once
#include <stdint.h>

// Fixed at compile time on both ends: BTstack has no chipset driver for the
// ESP32 so it never changes baud, and the Espressif controller example has no
// runtime baud command. Must equal the controller build's
// CONFIG_EXAMPLE_HCI_UART_BAUDRATE. Overridable via -DPL_ESP32_HCI_BAUD=...
#ifndef PL_ESP32_HCI_BAUD
#define PL_ESP32_HCI_BAUD 921600
#endif

// Time from EN release until HCI is expected to answer (to be tightened once
// measured: 5/5 reliable down to 100 ms warm, 250 leaves margin).
#ifndef PL_ESP32_BOOT_MS
#define PL_ESP32_BOOT_MS 250
#endif

// HAL counters for the BT4 utilisation measurement.
void pl_hci_uart_stats(uint32_t *tx_blocks, uint32_t *rx_blocks, uint32_t *tx_bytes,
                       uint32_t *rx_bytes);
