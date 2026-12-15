// ESP32 HCI-UART transport (bead pico-link-6r79.2, design
// 2026-12-06-custom-board-bluetooth.md sec 3-6).
//
// BTstack keeps running in a lowest-priority IRQ via
// btstack_run_loop_async_context on OUR OWN async_context_threadsafe_background
// (cyw43_arch built that one on the Pimoroni board), so every "async_context
// only" contract in bt.c / a2dp.c / persist.c holds unchanged.
#include <stdio.h>
#include "bt_transport.h"

#include "bt_transport_esp32.h"

#include "btstack.h"
#include "btstack_control.h"
#include "btstack_memory.h"
#include "pico/btstack_run_loop_async_context.h"
#include "btstack_uart_block.h"
#include "hci.h"
#include "hci_transport.h"
#include "hci_transport_h4.h"

#include "hardware/gpio.h"
#include "hardware/structs/sio.h"
#include "pico/async_context_threadsafe_background.h"
#include "pico/time.h"

#include "board.h"
#include "usb_pump.h"

#define PL_ESP32_EN_PULSE_MS 10

static async_context_threadsafe_background_t s_ctx;
static absolute_time_t s_en_released_at;
static bool s_early_done;

// Open-drain only: output-low asserts, input with pulls off releases (R201/
// R202 10k pull-ups on the board).
static void en_assert(void) {
    gpio_put(PL_BOARD_PIN_ESP_EN, 0);
    gpio_set_dir(PL_BOARD_PIN_ESP_EN, GPIO_OUT);
}
static void en_release(void) {
    gpio_set_dir(PL_BOARD_PIN_ESP_EN, GPIO_IN);
    gpio_disable_pulls(PL_BOARD_PIN_ESP_EN);
}

void pl_bt_transport_radio_kill(void) {
    // en_assert() as bare SIO writes (board_early_init.c made EN SIO).
    sio_hw->gpio_clr = 1u << PL_BOARD_PIN_ESP_EN;
    sio_hw->gpio_oe_set = 1u << PL_BOARD_PIN_ESP_EN;
}
void pl_bt_transport_log_boot_state(void) {}

void pl_bt_transport_on_hci_working(void) {}
bool pl_bt_transport_voice_poll(void) {
    return false;
}
#ifdef PL_DEBUG_REMOTE
int pl_bt_transport_debug_force_reset(void) {
    return -2;
}
#endif

#ifdef PL_DIAG_ESP_BANNER
// Throwaway probe (pico-link-l9py.1): capture ESP32 UART0 (RP uart0 RX, GPIO1)
// from before EN release, with a per-byte microsecond timestamp.
#include "hardware/irq.h"
#include "hardware/uart.h"
#define BN_N 2048
static volatile uint16_t s_bn_n;
static volatile uint32_t s_bn_over, s_bn_err;
static uint8_t s_bn_b[BN_N];
static uint32_t s_bn_t[BN_N];
static void bn_irq(void) {
    while (uart_is_readable(uart0)) {
        uint32_t dr = uart_get_hw(uart0)->dr;
        if (dr & 0xF00u) s_bn_err++;
        if (s_bn_n < BN_N) { s_bn_b[s_bn_n] = (uint8_t)dr; s_bn_t[s_bn_n] = time_us_32(); s_bn_n++; }
        else s_bn_over++;
    }
}
static void bn_start(void) {
    uart_init(uart0, 115200);
    gpio_set_function(1, GPIO_FUNC_UART);
    uart_set_format(uart0, 8, 1, UART_PARITY_NONE);
    uart_set_fifo_enabled(uart0, true);
    irq_set_exclusive_handler(UART0_IRQ, bn_irq);
    irq_set_enabled(UART0_IRQ, true);
    uart_set_irq_enables(uart0, true, false);
}
static uint32_t s_bn_t_en;
#endif

void pl_bt_transport_early(void) {
    // IO0 stays released (high = normal boot); board_early_init.c did that.
    // A warm RP2350 reboot does not reset the ESP32, and a controller with a
    // live ACL and stale handles confuses a fresh host, so always reset it.
    en_assert();
    busy_wait_ms(PL_ESP32_EN_PULSE_MS);
#ifdef PL_DIAG_ESP_BANNER
    bn_start();
#endif
    en_release();
#ifdef PL_DIAG_ESP_BANNER
    s_bn_t_en = time_us_32();
#endif
    s_en_released_at = get_absolute_time();
    s_early_done = true;
}

static void pl_esp32_control_init(const void *config) { (void)config; }
// Boot wait already happened in pl_bt_transport_init; nothing to do (and on()
// runs in IRQ context so it must not block 1.5 s).
static int pl_esp32_control_on(void) { return 0; }
static int pl_esp32_control_off(void) {
    en_assert();
    return 0;
}
static int pl_esp32_control_sleep(void) { return 0; }
static int pl_esp32_control_wake(void) { return 0; }
static void pl_esp32_control_register(void (*cb)(POWER_NOTIFICATION_t event)) { (void)cb; }

static const btstack_control_t pl_esp32_control = {
    .init = pl_esp32_control_init,
    .on = pl_esp32_control_on,
    .off = pl_esp32_control_off,
    .sleep = pl_esp32_control_sleep,
    .wake = pl_esp32_control_wake,
    .register_for_power_notifications = pl_esp32_control_register,
};

static const hci_transport_config_uart_t s_uart_cfg = {
    HCI_TRANSPORT_CONFIG_UART, PL_ESP32_HCI_BAUD, PL_ESP32_HCI_BAUD, 1 /* flow control */, NULL,
    BTSTACK_UART_PARITY_OFF,
};

bool pl_bt_transport_init(void) {
    if (!s_early_done) {
        pl_log("ESP32 transport: pl_bt_transport_early() was not called -- halting\r\n");
        return false;
    }
    // Overlaps with whatever init ran since early().
    sleep_until(delayed_by_ms(s_en_released_at, PL_ESP32_BOOT_MS));
#ifdef PL_DIAG_ESP_BANNER
    sleep_until(delayed_by_ms(s_en_released_at, 2500));
    uart_set_irq_enables(uart0, false, false);
    irq_set_enabled(UART0_IRQ, false);
    uart_deinit(uart0);
    gpio_set_function(1, GPIO_FUNC_NULL);
    pl_log("BN: n=%u over=%u err=%u first_us=%d en_t=%u\r\n", (unsigned)s_bn_n,
           (unsigned)s_bn_over, (unsigned)s_bn_err,
           s_bn_n ? (int)(s_bn_t[0] - s_bn_t_en) : -1, (unsigned)s_bn_t_en);
    {
        char ln[120]; unsigned k = 0; uint32_t lt = 0;
        for (unsigned i = 0; i < s_bn_n; i++) {
            if (k == 0) lt = s_bn_t[i] - s_bn_t_en;
            uint8_t c = s_bn_b[i];
            if (c == '\n' || k >= sizeof ln - 6) {
                ln[k] = 0;
                pl_log("BN @%uus: %s\r\n", (unsigned)lt, ln);
                k = 0;
                continue;
            }
            if (c == '\r') continue;
            if (c >= 32 && c < 127) ln[k++] = (char)c;
            else k += (unsigned)snprintf(ln + k, 6, "\\x%02x", c);
        }
        if (k) { ln[k] = 0; pl_log("BN @%uus: %s(partial)\r\n", (unsigned)lt, ln); }
    }
#endif

    if (!async_context_threadsafe_background_init_with_defaults(&s_ctx)) {
        pl_log("ESP32 transport: async_context init FAILED -- halting\r\n");
        return false;
    }

    btstack_memory_init();
    btstack_run_loop_init(btstack_run_loop_async_context_get_instance(&s_ctx.core));
    hci_init(hci_transport_h4_instance_for_uart(btstack_uart_block_embedded_instance()),
             &s_uart_cfg);
    hci_set_control(&pl_esp32_control);

    pl_log("ESP32 HCI transport init OK (uart1 %u baud, H4, boot wait %u ms)\r\n",
           (unsigned)PL_ESP32_HCI_BAUD, (unsigned)PL_ESP32_BOOT_MS);
    return true;
}
