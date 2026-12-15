// ESP32 HCI-UART transport (bead pico-link-6r79.2, design
// 2026-12-06-custom-board-bluetooth.md sec 3-6).
//
// BTstack keeps running in a lowest-priority IRQ via
// btstack_run_loop_async_context on OUR OWN async_context_threadsafe_background
// (cyw43_arch built that one on the Pimoroni board), so every "async_context
// only" contract in bt.c / a2dp.c / persist.c holds unchanged.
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
#include "hardware/irq.h"
#include "hardware/uart.h"
#include "hardware/structs/sio.h"
#include "pico/async_context_threadsafe_background.h"
#include "pico/time.h"

#include "board.h"
#include "esp_version_logic.h"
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

// ---- Controller version from its UART0 boot log (bead pico-link-l9py.2) ----
// ESP32 UART0 TXD -> RP uart0 RX (GPIO1), 115200. The controller prints
// "App version: ..." ~280 ms after EN release; capture starts before the
// release (the first byte lands 1.3 ms after it) and the RX IRQ feeds the
// line assembler directly (no logging, no allocation). The capture ends, and
// uart0 / GPIO1 are handed back, when the version is found or
// PL_ESPV_WINDOW_MS after EN release, whichever is first; the main loop
// notices through pl_esp_version_poll() (no blocking wait anywhere).
#define PL_ESPV_RX_PIN 1
#define PL_ESPV_BAUD 115200u
#define PL_ESPV_WINDOW_MS 1500

static pl_espv_t s_espv;
static volatile bool s_espv_capturing;
static volatile bool s_espv_found; // written by the IRQ, read by the poll
static uint s_espv_prev_func;
static pl_esp_ver_state_t s_esp_state = PL_ESP_VER_UNKNOWN;
static char s_esp_ver[PL_ESPV_VER_MAX];

static void espv_irq(void) {
    uart_hw_t *hw = uart_get_hw(uart0);
    while (uart_is_readable(uart0)) {
        const uint32_t dr = hw->dr; // error bits (framing on the first byte) ignored
        if (!s_espv_found && pl_espv_feed_byte(&s_espv, (uint8_t)dr)) {
            s_espv_found = true;
        }
    }
}

static void espv_start(void) {
    pl_espv_init(&s_espv);
    s_espv_found = false;
    s_espv_prev_func = gpio_get_function(PL_ESPV_RX_PIN);
    uart_init(uart0, PL_ESPV_BAUD);
    gpio_set_function(PL_ESPV_RX_PIN, GPIO_FUNC_UART);
    uart_set_hw_flow(uart0, false, false);
    uart_set_format(uart0, 8, 1, UART_PARITY_NONE);
    uart_set_fifo_enabled(uart0, true);
    irq_set_exclusive_handler(UART0_IRQ, espv_irq);
    irq_set_enabled(UART0_IRQ, true);
    uart_set_irq_enables(uart0, true, false);
    s_espv_capturing = true;
}

void pl_esp_version_stop(void) {
    if (!s_espv_capturing) {
        return;
    }
    s_espv_capturing = false;
    uart_set_irq_enables(uart0, false, false);
    irq_set_enabled(UART0_IRQ, false);
    irq_remove_handler(UART0_IRQ, espv_irq);
    uart_deinit(uart0);
    gpio_set_function(PL_ESPV_RX_PIN, (gpio_function_t)s_espv_prev_func);
    if (s_esp_state == PL_ESP_VER_UNKNOWN) { // stopped before an answer (updater took uart0)
        s_esp_state = PL_ESP_VER_NO_BANNER;
    }
}

void pl_esp_version_poll(void) {
    if (!s_espv_capturing) {
        return;
    }
    const bool found = s_espv_found;
    if (!found && !time_reached(delayed_by_ms(s_en_released_at, PL_ESPV_WINDOW_MS))) {
        return;
    }
    // Stop first so the assembler is quiescent, then read its result.
    pl_esp_version_stop();
    if (found || pl_espv_finish(&s_espv)) {
        memcpy(s_esp_ver, s_espv.ver, sizeof s_esp_ver);
        s_esp_state = PL_ESP_VER_OK;
        pl_log("ESP: controller version %s\r\n", s_esp_ver);
    } else {
        s_esp_state = PL_ESP_VER_NO_BANNER;
        pl_log("ESP: no controller version banner (%u bytes seen)\r\n", (unsigned)s_espv.bytes);
    }
}

pl_esp_ver_state_t pl_esp_version_get(char out[32]) {
    memcpy(out, s_esp_ver, sizeof s_esp_ver);
    return s_esp_state;
}

void pl_bt_transport_early(void) {
    // IO0 stays released (high = normal boot); board_early_init.c did that.
    // A warm RP2350 reboot does not reset the ESP32, and a controller with a
    // live ACL and stale handles confuses a fresh host, so always reset it.
    en_assert();
    busy_wait_ms(PL_ESP32_EN_PULSE_MS);
    espv_start(); // before the release: the first byte follows it by 1.3 ms
    en_release();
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
