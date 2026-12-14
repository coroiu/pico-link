// BTstack hal_uart_dma.h on RP2350 uart1 + two DMA channels (bead
// pico-link-6r79.2, design 2026-12-06-custom-board-bluetooth.md sec 4.1).
//
// Custom board only: GPIO4 TX, GPIO5 RX, GPIO6 CTS, GPIO7 RTS to the ESP32
// HCI controller. All four pins use GPIO_FUNC_UART (F2) -- NOT
// UART_FUNCSEL_NUM(), which picks the aux UART function (F11) for 6/7 and is
// wrong on this board (measured in pico-link-hw).
//
// DMA completion runs on DMA_IRQ_1 and only invokes the BTstack callbacks,
// which (btstack_uart_block_embedded) merely set a flag and call
// btstack_run_loop_poll_data_sources_from_irq(). No BTstack work happens here.
#include "hal_uart_dma.h"

#include "hardware/dma.h"
#include "hardware/gpio.h"
#include "hardware/irq.h"
#include "hardware/uart.h"

#include "bt_transport_esp32.h"

#define HCI_UART uart1
#define PL_HCI_PIN_TX 4
#define PL_HCI_PIN_RX 5
#define PL_HCI_PIN_CTS 6
#define PL_HCI_PIN_RTS 7

static void (*s_block_received)(void);
static void (*s_block_sent)(void);

static int s_tx_chan = -1;
static int s_rx_chan = -1;

// Counters for the later utilisation measurement (bead BT4); read-only
// from outside via pl_hci_uart_stats().
static volatile uint32_t s_tx_blocks, s_rx_blocks, s_tx_bytes, s_rx_bytes;

void pl_hci_uart_stats(uint32_t *tx_blocks, uint32_t *rx_blocks, uint32_t *tx_bytes,
                       uint32_t *rx_bytes) {
    *tx_blocks = s_tx_blocks;
    *rx_blocks = s_rx_blocks;
    *tx_bytes = s_tx_bytes;
    *rx_bytes = s_rx_bytes;
}

static void hci_uart_dma_irq(void) {
    const uint32_t pending = dma_hw->ints1;
    if (s_tx_chan >= 0 && (pending & (1u << s_tx_chan))) {
        dma_hw->ints1 = 1u << s_tx_chan;
        s_tx_blocks++;
        if (s_block_sent) {
            s_block_sent();
        }
    }
    if (s_rx_chan >= 0 && (pending & (1u << s_rx_chan))) {
        dma_hw->ints1 = 1u << s_rx_chan;
        s_rx_blocks++;
        if (s_block_received) {
            s_block_received();
        }
    }
}

void hal_uart_dma_init(void) {
    uart_init(HCI_UART, PL_ESP32_HCI_BAUD);
    uart_set_format(HCI_UART, 8, 1, UART_PARITY_NONE);
    uart_set_fifo_enabled(HCI_UART, true);

    gpio_set_function(PL_HCI_PIN_TX, GPIO_FUNC_UART);
    gpio_set_function(PL_HCI_PIN_RX, GPIO_FUNC_UART);
    gpio_set_function(PL_HCI_PIN_CTS, GPIO_FUNC_UART);
    gpio_set_function(PL_HCI_PIN_RTS, GPIO_FUNC_UART);
    uart_set_hw_flow(HCI_UART, true, true);

    // Drain boot garbage so H4 cannot start desynchronised.
    while (uart_is_readable(HCI_UART)) {
        (void)uart_get_hw(HCI_UART)->dr;
    }

    if (s_tx_chan < 0) {
        s_tx_chan = dma_claim_unused_channel(true);
        s_rx_chan = dma_claim_unused_channel(true);
        dma_channel_set_irq1_enabled((uint)s_tx_chan, true);
        dma_channel_set_irq1_enabled((uint)s_rx_chan, true);
        irq_add_shared_handler(DMA_IRQ_1, hci_uart_dma_irq,
                               PICO_SHARED_IRQ_HANDLER_DEFAULT_ORDER_PRIORITY);
        irq_set_enabled(DMA_IRQ_1, true);
    }
}

void hal_uart_dma_set_block_received(void (*callback)(void)) { s_block_received = callback; }
void hal_uart_dma_set_block_sent(void (*callback)(void)) { s_block_sent = callback; }

int hal_uart_dma_set_baud(uint32_t baud) {
    // btstack_uart_block_embedded calls this right after init with the
    // configured rate; harmless re-set of the same value.
    uart_set_baudrate(HCI_UART, baud);
    return 0;
}

int hal_uart_dma_set_flowcontrol(int flowcontrol) {
    uart_set_hw_flow(HCI_UART, flowcontrol != 0, flowcontrol != 0);
    return 0;
}

void hal_uart_dma_send_block(const uint8_t *data, uint16_t size) {
    dma_channel_config c = dma_channel_get_default_config((uint)s_tx_chan);
    channel_config_set_transfer_data_size(&c, DMA_SIZE_8);
    channel_config_set_read_increment(&c, true);
    channel_config_set_write_increment(&c, false);
    channel_config_set_dreq(&c, uart_get_dreq(HCI_UART, true));
    s_tx_bytes += size;
    dma_channel_configure((uint)s_tx_chan, &c, &uart_get_hw(HCI_UART)->dr, data, size, true);
}

void hal_uart_dma_receive_block(uint8_t *buffer, uint16_t len) {
    dma_channel_config c = dma_channel_get_default_config((uint)s_rx_chan);
    channel_config_set_transfer_data_size(&c, DMA_SIZE_8);
    channel_config_set_read_increment(&c, false);
    channel_config_set_write_increment(&c, true);
    channel_config_set_dreq(&c, uart_get_dreq(HCI_UART, false));
    s_rx_bytes += len;
    dma_channel_configure((uint)s_rx_chan, &c, buffer, &uart_get_hw(HCI_UART)->dr, len, true);
}

// No eHCILL / sleep: the Espressif example controller never sleeps the link.
void hal_uart_dma_set_csr_irq_handler(void (*csr_irq_handler)(void)) { (void)csr_irq_handler; }
void hal_uart_dma_set_sleep(uint8_t sleep) { (void)sleep; }
