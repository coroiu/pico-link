// ESP32 updater mode: entry flag, USB class driver, status loop and screen.
// See esp_updater.h. Pure parts and the wire contract: esp_updater_logic.h.

#include "esp_updater.h"

#include <string.h>

#include "tusb.h"

#include "hardware/spi.h"
#include "hardware/watchdog.h"
#include "pico/platform.h"
#include "pico/stdlib.h"
#include "pico/time.h"

#include "esp_updater_logic.h"
#include "pico_link_ui.h"
#include "st7789.h"
#include "usb_pump.h"

// Survives a watchdog reboot (same mechanism as the panic recorder's message
// buffer); is random after a power cycle, hence the value+complement pair.
static uint32_t __uninitialized_ram(s_entry_flag)[2];

static bool s_active;

bool pl_esp_updater_take_entry_flag(void) {
    const uint32_t w0 = s_entry_flag[0], w1 = s_entry_flag[1];
    const bool entry = pl_esp_upd_flag_take(s_entry_flag);
    // Only when the words were not already clear: a normal warm reset leaves
    // them zero after the first boot, and a power cycle leaves random bits.
    if (w0 != 0 || w1 != 0) {
        pl_log("esp-updater: boot flag words %08lx %08lx -> %s\r\n", (unsigned long)w0, (unsigned long)w1,
               entry ? "ENTER updater mode" : "ignored");
    }
    return entry;
}

void pl_esp_updater_request_entry(void) {
    pl_esp_upd_flag_set(s_entry_flag);
    watchdog_reboot(0, 0, 100);
    // The superloop's pl_wdt_service() feeds the hardware watchdog every pass,
    // which would keep postponing this 100 ms reboot forever; spin here so
    // nothing feeds it (panic_recorder.c does the same after its reboot).
    while (true) {
        tight_loop_contents();
    }
}

bool pl_esp_updater_active(void) {
    return s_active;
}

// --- State shared between the class driver (IRQ context, the 0xC0 worker) and
// the status loop (thread context). Single-word volatiles; the loop only
// compares and copies them, so a torn multi-field view is at worst one frame
// stale. ---
static volatile uint8_t s_phase = PL_ESP_UPD_PHASE_READY;
static volatile uint8_t s_pct;
static volatile uint8_t s_text;
static volatile uint8_t s_last_error;
static volatile uint32_t s_requests;
static volatile uint32_t s_last_host_ms;
static volatile bool s_exit_pending;
static volatile uint32_t s_exit_at_ms;
static uint32_t s_boot_ms;

static uint8_t s_set_ui_buf[4];
static uint8_t s_exit_buf[4];
static pl_esp_upd_status_wire_t s_status_buf;

static uint32_t now_ms(void) {
    return to_ms_since_boot(get_absolute_time());
}

static uint8_t board_flags(void) {
    return PL_BOARD_HAS_CYW43 ? 0 : PL_ESP_UPD_FLAG_BOARD_HAS_ESP32;
}

// --- USB class driver for the single vendor interface ---

static void upd_init(void) {}
static void upd_reset(uint8_t rhport) { (void)rhport; }

static uint16_t upd_open(uint8_t rhport, tusb_desc_interface_t const *itf_desc, uint16_t max_len) {
    (void)rhport;
    TU_VERIFY(TUSB_CLASS_VENDOR_SPECIFIC == itf_desc->bInterfaceClass &&
              PL_ESP_UPD_INTERFACE_SUBCLASS == itf_desc->bInterfaceSubClass &&
              PL_ESP_UPD_INTERFACE_PROTOCOL == itf_desc->bInterfaceProtocol, 0);
    TU_VERIFY(max_len >= sizeof(tusb_desc_interface_t), 0);
    return sizeof(tusb_desc_interface_t);
}

static bool upd_fail(uint8_t err) {
    s_last_error = err;
    return false; // stall
}

// IRQ context: copies bytes and flips flags, nothing else (usb_config_itf.h's
// IRQ discipline).
static bool upd_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const *request) {
    if (request->wIndex != PL_ESP_UPD_ITF ||
        request->bmRequestType_bit.type != TUSB_REQ_TYPE_CLASS ||
        request->bmRequestType_bit.recipient != TUSB_REQ_RCPT_INTERFACE) {
        return false;
    }
    const bool in = request->bmRequestType_bit.direction == TUSB_DIR_IN;

    if (stage == CONTROL_STAGE_SETUP) {
        s_last_host_ms = now_ms();
        s_requests++;
        switch (request->bRequest) {
        case PL_ESP_UPD_REQ_STATUS: {
            if (!in) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_REQUEST);
            }
            const uint32_t now = now_ms();
            memset(&s_status_buf, 0, sizeof s_status_buf);
            s_status_buf.ver = PL_ESP_UPD_STATUS_VER;
            s_status_buf.phase = s_phase;
            s_status_buf.last_error = s_last_error;
            s_status_buf.flags = (uint8_t)(board_flags() | (s_exit_pending ? PL_ESP_UPD_FLAG_EXIT_PENDING : 0));
            s_status_buf.ui_pct = s_pct;
            s_status_buf.ui_text = s_text;
            s_status_buf.uptime_ms = now - s_boot_ms;
            s_status_buf.idle_ms = 0; // this request is itself host activity
            s_status_buf.timeout_ms = PL_ESP_UPD_TIMEOUT_MS;
            s_status_buf.requests = s_requests;
            s_status_buf.chip_magic = 0; // ESP-3
            uint16_t len = (uint16_t)sizeof s_status_buf;
            if (len > request->wLength) {
                len = request->wLength;
            }
            return tud_control_xfer(rhport, request, &s_status_buf, len);
        }
        case PL_ESP_UPD_REQ_SET_UI:
            if (in || request->wLength != 3) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_ARG);
            }
            return tud_control_xfer(rhport, request, s_set_ui_buf, 3);
        case PL_ESP_UPD_REQ_EXIT:
            if (in || request->wLength != 1) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_ARG);
            }
            return tud_control_xfer(rhport, request, s_exit_buf, 1);
        case PL_ESP_UPD_REQ_STRAPS:
        case PL_ESP_UPD_REQ_ROM_CMD:
        case PL_ESP_UPD_REQ_ROM_RESP:
        case PL_ESP_UPD_REQ_PRECHECK:
            return upd_fail(PL_ESP_UPD_ERR_NOT_IMPLEMENTED); // ESP-3
        default:
            return upd_fail(PL_ESP_UPD_ERR_BAD_REQUEST);
        }
    }

    if (stage == CONTROL_STAGE_ACK) {
        if (request->bRequest == PL_ESP_UPD_REQ_SET_UI) {
            if (pl_esp_upd_set_ui_valid(s_set_ui_buf[0], s_set_ui_buf[1])) {
                s_pct = s_set_ui_buf[1];
                s_text = s_set_ui_buf[2];
                s_phase = s_set_ui_buf[0];
            } else {
                s_last_error = PL_ESP_UPD_ERR_BAD_ARG;
            }
        } else if (request->bRequest == PL_ESP_UPD_REQ_EXIT) {
            // Kind 0 is the only one: normal firmware. The status stage has
            // completed by now; the loop reboots a moment later.
            s_exit_at_ms = now_ms() + PL_ESP_UPD_EXIT_DELAY_MS;
            s_exit_pending = true;
        }
    }
    return true;
}

static bool upd_xfer_cb(uint8_t rhport, uint8_t ep_addr, xfer_result_t result, uint32_t xferred_bytes) {
    (void)rhport; (void)ep_addr; (void)result; (void)xferred_bytes;
    return true;
}

static usbd_class_driver_t const s_driver = {
#if CFG_TUSB_DEBUG >= 2
    .name = "PL-ESP-UPD",
#endif
    .init = upd_init,
    .reset = upd_reset,
    .open = upd_open,
    .control_xfer_cb = upd_control_xfer_cb,
    .xfer_cb = upd_xfer_cb,
    .sof = NULL,
};

usbd_class_driver_t const *pl_esp_upd_driver(void) {
    return &s_driver;
}

// --- The updater personality ---

static void reboot_to_normal(void) {
    // The entry flag was consumed at boot, so this lands in normal firmware.
    watchdog_reboot(0, 0, 10);
    while (true) {
        tight_loop_contents();
    }
}

void pl_esp_updater_main(uint8_t *heap, size_t heap_len) {
    s_active = true;
    s_boot_ms = now_ms();
    s_last_host_ms = s_boot_ms;
    // A board without the coprocessor says so on screen from the start.
    s_text = PL_BOARD_HAS_CYW43 ? PL_ESP_UPD_TEXT_NO_COPROCESSOR : 0;

    // The same TinyUSB bring-up main() does, minus stdio/CDC: the descriptor
    // callbacks see pl_esp_updater_active() and serve the single-interface set.
    tusb_rhport_init_t dev_init = {.role = TUSB_ROLE_DEVICE, .speed = TUSB_SPEED_AUTO};
    tusb_init(BOARD_TUD_RHPORT, &dev_init);
    tud_sof_cb_enable(true);
    pl_usb_pump_init();

    st7789_init(spi1);
    st7789_init_and_fill(spi1, 0x0000);
    struct PlUpdaterScreen *screen = pl_updater_screen_create(ST7789_WIDTH, ST7789_HEIGHT, heap, heap_len);

    uint8_t shown_phase = 0xFF, shown_pct = 0xFF, shown_text = 0xFF;
    while (true) {
        const uint32_t now = now_ms();
        if (s_exit_pending && (int32_t)(now - s_exit_at_ms) >= 0) {
            reboot_to_normal();
        }
        if (pl_esp_upd_timed_out(s_phase, now - s_last_host_ms, PL_ESP_UPD_TIMEOUT_MS)) {
            s_last_error = PL_ESP_UPD_ERR_TIMEOUT;
            reboot_to_normal();
        }

        const uint8_t phase = s_phase, pct = s_pct, text = s_text;
        if (screen != NULL && (phase != shown_phase || pct != shown_pct || text != shown_text)) {
            const uint16_t *px = pl_updater_screen_render(screen, phase, pct, text);
            if (px != NULL) {
                st7789_blit_rect(px, ST7789_WIDTH, 0, 0, ST7789_WIDTH, ST7789_HEIGHT);
            }
            shown_phase = phase;
            shown_pct = pct;
            shown_text = text;
        }
        sleep_ms(20);
    }
}
