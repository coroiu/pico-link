// ESP32 updater mode: entry flag, USB class driver, status loop and screen.
// See esp_updater.h. Pure parts and the wire contract: esp_updater_logic.h.

#include "esp_updater.h"

#include <string.h>

#include "tusb.h"

#include "hardware/spi.h"
#if !PL_BOARD_HAS_CYW43
#include "hardware/gpio.h"
#include "hardware/uart.h"
#include "bt_transport_esp32.h"
#endif
#include "hardware/watchdog.h"
#include "hardware/flash.h"
#include "pico/flash.h"
#include "pico/platform.h"
#include "pico/stdlib.h"
#include "pico/time.h"

#include "esp_rom_proxy_logic.h"
#include "esp_updater_logic.h"
#include "pico_link_ui.h"
#include "st7789.h"
#include "usb_pump.h"

// Survives a watchdog reboot (same mechanism as the panic recorder's message
// buffer); is random after a power cycle, hence the value+complement pair.
static uint32_t __uninitialized_ram(s_entry_flag)[2];

#if PL_BOARD_HAS_CYW43
#define PL_ESP32_HCI_BAUD_FOR_PRECHECK 0u // proxy requests stall on this board
#else
#define PL_ESP32_HCI_BAUD_FOR_PRECHECK ((uint32_t)PL_ESP32_HCI_BAUD)
#endif

static bool s_active;

static bool take_entry_flag(void) {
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

// --- The "ESP update in progress" record (design sec 5): one flash sector below
// the persist bank, custom board only (the Pimoroni has no ESP32 to interrupt).
// See esp_updater_logic.h for the format and the clear/torn rules.
static volatile bool s_record_set;
static bool s_recovery_boot;

#if !PL_BOARD_HAS_CYW43
#ifndef PL_ESP_RECORD_FLASH_OFFSET
#error "PL_ESP_RECORD_FLASH_OFFSET is defined by firmware/CMakeLists.txt"
#endif
_Static_assert(PL_ESP_RECORD_FLASH_OFFSET + FLASH_SECTOR_SIZE == PICO_FLASH_BANK_STORAGE_OFFSET,
               "the ESP32 record sector must sit directly below the persist bank");
_Static_assert(PL_ESP_RECORD_FLASH_OFFSET % FLASH_SECTOR_SIZE == 0, "record sector must be sector aligned");

static uint8_t s_rec_page[FLASH_PAGE_SIZE];

static pl_esp_rec_class_t rec_read(void) {
    return pl_esp_rec_classify((const uint8_t *)(XIP_BASE + PL_ESP_RECORD_FLASH_OFFSET));
}

static void rec_erase_cb(void *unused) {
    (void)unused;
    flash_range_erase(PL_ESP_RECORD_FLASH_OFFSET, FLASH_SECTOR_SIZE);
}
static void rec_program_cb(void *unused) {
    (void)unused;
    flash_range_program(PL_ESP_RECORD_FLASH_OFFSET, s_rec_page, FLASH_PAGE_SIZE);
}

// Thread context only (flash_safe_execute blocks interrupts for the erase).
// Erase, program, then read back: true only if the record reads as set.
static bool rec_set(void) {
    if (rec_read() == PL_ESP_REC_IN_PROGRESS) {
        return true;
    }
    memset(s_rec_page, 0xFF, sizeof s_rec_page);
    pl_esp_rec_encode(s_rec_page);
    if (flash_safe_execute(rec_erase_cb, NULL, 1000) != PICO_OK ||
        flash_safe_execute(rec_program_cb, NULL, 1000) != PICO_OK) {
        return false;
    }
    return rec_read() == PL_ESP_REC_IN_PROGRESS;
}

static bool rec_clear(void) {
    if (rec_read() == PL_ESP_REC_BLANK) {
        return true;
    }
    if (flash_safe_execute(rec_erase_cb, NULL, 1000) != PICO_OK) {
        return false;
    }
    return rec_read() == PL_ESP_REC_BLANK;
}

// Escape button B at boot: pulled up, active low, must read low on every sample
// over ~25 ms (the same all-samples-low idea as the knob hook).
static bool escape_held(void) {
    gpio_init(PL_BOARD_INPUT_PIN_B);
    gpio_pull_up(PL_BOARD_INPUT_PIN_B);
    sleep_ms(5);
    for (int i = 0; i < 20; i++) {
        if (gpio_get(PL_BOARD_INPUT_PIN_B)) {
            return false;
        }
        sleep_ms(1);
    }
    return true;
}
#else
static pl_esp_rec_class_t rec_read(void) { return PL_ESP_REC_BLANK; }
static bool rec_set(void) { return false; }
static bool rec_clear(void) { return true; }
static bool escape_held(void) { return false; }
#endif

pl_esp_boot_t pl_esp_updater_boot_decision(void) {
    const bool flag = take_entry_flag();
    const pl_esp_rec_class_t rec = rec_read();
    if (rec == PL_ESP_REC_INVALID) {
        pl_log("esp-updater: record sector is neither blank nor valid; treated as clear\r\n");
    }
    s_record_set = rec == PL_ESP_REC_IN_PROGRESS;
    // Sample B only when it matters: a set record and no web request.
    const bool held = (!flag && s_record_set) ? escape_held() : false;
    const pl_esp_boot_t mode = pl_esp_boot_decide(flag, rec, held);
    if (s_record_set) {
        pl_log("esp-updater: in-progress record SET; boot -> %s\r\n",
               mode == PL_ESP_BOOT_UPDATER_RECOVERY    ? "updater recovery"
               : mode == PL_ESP_BOOT_UPDATER_REQUESTED ? "updater (web request)"
                                                       : "normal firmware (B held)");
    }
    return mode;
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
static volatile bool s_exit_verified;
static volatile bool s_bus_gone;
static volatile uint32_t s_exit_at_ms;
static uint32_t s_boot_ms;

static uint8_t s_set_ui_buf[4];
static uint8_t s_exit_buf[4];
static pl_esp_upd_status_wire_t s_status_buf;

static uint32_t now_ms(void) {
    return to_ms_since_boot(get_absolute_time());
}

static uint8_t board_flags(void) {
    return (uint8_t)((PL_BOARD_HAS_CYW43 ? 0 : PL_ESP_UPD_FLAG_BOARD_HAS_ESP32) |
                     (s_recovery_boot ? PL_ESP_UPD_FLAG_RECOVERY_BOOT : 0) |
                     (s_record_set ? PL_ESP_UPD_FLAG_WRITE_RECORD : 0));
}

void pl_esp_updater_on_bus_gone(void) {
    // Only a write in progress cares; any other phase has its own timeout (and
    // an unmount at enumeration time must not poison a later write).
    if (s_active && s_phase == PL_ESP_UPD_PHASE_WRITING) {
        s_bus_gone = true;
    }
}

// --- Guarded ROM proxy (ESP-3). Jobs are accepted in IRQ context and run here in
// thread context, one at a time. Every wait is bounded: the hardware watchdog is
// not armed in updater mode, so a loop without a deadline would hang the board.
typedef enum { JOB_IDLE = 0, JOB_PENDING, JOB_RUNNING, JOB_FINISHED } job_state_t;
typedef enum { JK_NONE = 0, JK_STRAPS, JK_ROM_CMD, JK_PRECHECK } job_kind_t;
typedef enum { STRAPS_UNTOUCHED = 0, STRAPS_DOWNLOAD, STRAPS_NORMAL } straps_state_t;

static volatile job_state_t s_job_state = JOB_IDLE;
static volatile job_kind_t s_job_kind = JK_NONE;     // set at SETUP, consumed by the worker
static job_kind_t s_staged_kind = JK_NONE;            // OUT data stage in flight
static uint16_t s_job_arg;
static volatile uint16_t s_job_len;
static uint8_t s_job_buf[PL_ROM_CMD_MAX];
static uint8_t s_res_state = PL_PX_RESP_NONE;
static uint8_t s_res_err;
static uint16_t s_res_len;
static uint8_t s_res_buf[PL_ROM_RESP_MAX];
static uint8_t s_resp_wire[PL_PX_RESP_HDR + PL_ROM_RESP_MAX];
static volatile uint32_t s_chip_magic;
static straps_state_t s_straps = STRAPS_UNTOUCHED;
static pl_px_guard_t s_guard;

static bool job_busy(void) {
    const job_state_t st = s_job_state;
    return st == JOB_PENDING || st == JOB_RUNNING;
}

static void job_finish(uint8_t state, uint8_t err, const uint8_t *payload, size_t len) {
    if (len > sizeof s_res_buf) {
        len = 0;
    }
    if (len) {
        memcpy(s_res_buf, payload, len);
    }
    s_res_len = (uint16_t)len;
    s_res_err = err;
    s_res_state = state;
    if (state == PL_PX_RESP_FAIL) {
        s_last_error = PL_ESP_UPD_ERR_PROXY;
    }
    s_last_host_ms = now_ms(); // the job counted as host activity
    __dmb();
    s_job_state = JOB_FINISHED;
}

#if !PL_BOARD_HAS_CYW43
#define PX_UART uart0
#define PX_UART_BAUD 115200u
#define PX_UART_TX_PIN 0
#define PX_UART_RX_PIN 1

// Open-drain only (R201/R202 pull the lines up): output-low asserts, input with
// pulls off releases.
static void pin_assert(uint pin) {
    gpio_put(pin, 0);
    gpio_set_dir(pin, GPIO_OUT);
}
static void pin_release(uint pin) {
    gpio_set_dir(pin, GPIO_IN);
    gpio_disable_pulls(pin);
}

static bool s_uart_up;
static void px_uart_up(void) {
    if (s_uart_up) {
        return;
    }
    uart_init(PX_UART, PX_UART_BAUD);
    gpio_set_function(PX_UART_TX_PIN, GPIO_FUNC_UART);
    gpio_set_function(PX_UART_RX_PIN, GPIO_FUNC_UART);
    uart_set_hw_flow(PX_UART, false, false);
    uart_set_format(PX_UART, 8, 1, UART_PARITY_NONE);
    uart_set_fifo_enabled(PX_UART, true);
    s_uart_up = true;
}

static void px_drain_rx(void) {
    // Bounded: at most a few FIFO-fulls per call, the ESP32 cannot refill faster
    // than 115200 baud.
    for (int i = 0; i < 4096 && uart_is_readable(PX_UART); i++) {
        (void)uart_get_hw(PX_UART)->dr;
    }
    uart_get_hw(PX_UART)->rsr = 0xFF; // clear overrun/framing flags
}

static void straps_apply(uint mode) {
    pl_px_guard_on_reset(&s_guard); // the ESP32 is about to reset: no flash session survives
    if (mode == PL_PX_STRAPS_DOWNLOAD) {
        pin_assert(PL_BOARD_PIN_ESP_BOOT0);
        pin_assert(PL_BOARD_PIN_ESP_EN);
        sleep_ms(100);
        pin_release(PL_BOARD_PIN_ESP_EN);
        sleep_ms(100); // the ROM samples IO0 at EN rising
        pin_release(PL_BOARD_PIN_ESP_BOOT0);
        px_uart_up();
        sleep_ms(50);
        px_drain_rx(); // the "waiting for download" banner
        s_straps = STRAPS_DOWNLOAD;
    } else {
        pin_release(PL_BOARD_PIN_ESP_BOOT0);
        pin_assert(PL_BOARD_PIN_ESP_EN);
        sleep_ms(100);
        pin_release(PL_BOARD_PIN_ESP_EN);
        sleep_ms(50);
        s_straps = STRAPS_NORMAL;
    }
}

// Waits for one SLIP frame answering `op`, until `deadline_us`. Returns
// PL_PX_OK with the decoded frame in `frame`/`*flen`.
static pl_px_err_t px_wait_response(uint8_t op, uint64_t deadline_us, uint8_t *frame, size_t cap, size_t *flen) {
    pl_slip_dec_t dec;
    pl_slip_dec_init(&dec, frame, cap);
    bool saw_bad = false;
    while (time_us_64() < deadline_us) {
        if (!uart_is_readable(PX_UART)) {
            busy_wait_us_32(50);
            continue;
        }
        const pl_slip_dec_result_t r = pl_slip_dec_feed(&dec, (uint8_t)uart_get_hw(PX_UART)->dr);
        if (r == PL_SLIP_DEC_ERROR) {
            saw_bad = true;
        } else if (r == PL_SLIP_DEC_FRAME) {
            const pl_rom_resp_t rr = pl_rom_parse_response(frame, dec.len);
            if (rr.valid && rr.op == op) {
                *flen = dec.len;
                return PL_PX_OK;
            }
            saw_bad = true; // stale response of another op (e.g. extra SYNC replies)
        }
    }
    return saw_bad ? PL_PX_ROM_BAD_FRAME : PL_PX_ROM_TIMEOUT;
}

static void run_rom_cmd(void) {
    if (s_straps != STRAPS_DOWNLOAD) {
        job_finish(PL_PX_RESP_FAIL, PL_PX_BAD_STRAPS, NULL, 0); // UART0 is not talking to the ROM
        return;
    }
    const pl_px_err_t g = pl_px_check_command(&s_guard, s_job_buf, s_job_len);
    if (g != PL_PX_OK) {
        job_finish(PL_PX_RESP_FAIL, (uint8_t)g, NULL, 0);
        return;
    }
    const uint8_t op = s_job_buf[1];
    if (op == PL_ROM_OP_FLASH_BEGIN && !s_record_set) {
        // Before the FIRST erase can reach the chip: from here a half-written
        // controller is possible, so the next boot must offer updater mode.
        // Refuse the erase if the record cannot be made durable.
        if (!rec_set()) {
            pl_px_guard_on_response(&s_guard, op, false);
            pl_log("esp-updater: could not write the in-progress record; FLASH_BEGIN refused\r\n");
            job_finish(PL_PX_RESP_FAIL, PL_PX_RECORD, NULL, 0);
            return;
        }
        s_record_set = true;
        pl_log("esp-updater: in-progress record set\r\n");
    }
    static uint8_t tx[PL_SLIP_MAX_ENCODED(PL_ROM_CMD_MAX)];
    const size_t txn = pl_slip_encode(s_job_buf, s_job_len, tx, sizeof tx);
    if (txn == 0) {
        pl_px_guard_on_response(&s_guard, op, false);
        job_finish(PL_PX_RESP_FAIL, PL_PX_BAD_LENGTH, NULL, 0);
        return;
    }
    px_drain_rx();
    uart_write_blocking(PX_UART, tx, txn); // bounded by the baud rate
    uart_tx_wait_blocking(PX_UART);

    const uint32_t tmo = pl_rom_timeout_ms(op, s_job_buf + PL_ROM_HDR_LEN, s_job_len - PL_ROM_HDR_LEN);
    uint8_t frame[PL_ROM_RESP_MAX];
    size_t flen = 0;
    const pl_px_err_t w = px_wait_response(op, time_us_64() + (uint64_t)tmo * 1000u, frame, sizeof frame, &flen);
    if (w != PL_PX_OK) {
        pl_px_guard_on_response(&s_guard, op, false);
        job_finish(PL_PX_RESP_FAIL, (uint8_t)w, NULL, 0);
        return;
    }
    const pl_rom_resp_t rr = pl_rom_parse_response(frame, flen);
    pl_px_guard_on_response(&s_guard, op, rr.status_ok);
    if (rr.status_ok && op == PL_ROM_OP_READ_REG &&
        pl_rom_rd32(s_job_buf + PL_ROM_HDR_LEN) == PL_ROM_CHIP_MAGIC_REG) {
        s_chip_magic = rr.value;
    }
    job_finish(rr.status_ok ? PL_PX_RESP_DONE : PL_PX_RESP_FAIL, rr.status_ok ? PL_PX_OK : PL_PX_ROM_STATUS, frame,
               flen);
}

// Leaves the ESP32 running normally if the proxy ever touched its straps.
static void px_release_esp32(void) {
    if (s_straps == STRAPS_UNTOUCHED || s_straps == STRAPS_NORMAL) {
        return;
    }
    straps_apply(PL_PX_STRAPS_NORMAL);
}
#else
static void straps_apply(uint mode) { (void)mode; }
static void run_rom_cmd(void) { job_finish(PL_PX_RESP_FAIL, PL_PX_NO_COPROCESSOR, NULL, 0); }
static void px_release_esp32(void) {}
#endif

static void run_job(void) {
    if (s_job_state != JOB_PENDING) {
        return;
    }
    s_job_state = JOB_RUNNING;
    switch (s_job_kind) {
    case JK_STRAPS:
        if (s_job_arg > PL_PX_STRAPS_DOWNLOAD) {
            job_finish(PL_PX_RESP_FAIL, PL_PX_BAD_ARG, NULL, 0);
        } else {
            straps_apply(s_job_arg);
            job_finish(PL_PX_RESP_DONE, PL_PX_OK, NULL, 0);
        }
        break;
    case JK_ROM_CMD:
        run_rom_cmd();
        break;
    case JK_PRECHECK: {
        const pl_px_err_t e = pl_px_precheck(&s_guard, s_job_buf, s_job_len, PL_ESP32_HCI_BAUD_FOR_PRECHECK);
        job_finish(e == PL_PX_OK ? PL_PX_RESP_DONE : PL_PX_RESP_FAIL, (uint8_t)e, NULL, 0);
        break;
    }
    default:
        job_finish(PL_PX_RESP_FAIL, PL_PX_BAD_ARG, NULL, 0);
        break;
    }
}

// --- USB class driver for the single vendor interface ---

static void upd_init(void) {}
static void upd_reset(uint8_t rhport) {
    (void)rhport;
    pl_esp_updater_on_bus_gone(); // bus reset / unplug
}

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
            s_status_buf.chip_magic = s_chip_magic;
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
            if (in || request->wLength != 0) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_ARG);
            }
            if (PL_BOARD_HAS_CYW43) {
                return upd_fail(PL_ESP_UPD_ERR_NO_COPROCESSOR);
            }
            if (request->wValue > PL_PX_STRAPS_DOWNLOAD) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_ARG);
            }
            if (job_busy()) {
                return upd_fail(PL_ESP_UPD_ERR_BUSY);
            }
            s_job_arg = request->wValue;
            s_job_kind = JK_STRAPS;
            __dmb();
            s_job_state = JOB_PENDING; // no data stage: hand over now
            return tud_control_status(rhport, request);
        case PL_ESP_UPD_REQ_ROM_CMD:
        case PL_ESP_UPD_REQ_PRECHECK: {
            const bool pre = request->bRequest == PL_ESP_UPD_REQ_PRECHECK;
            if (in) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_REQUEST);
            }
            if (PL_BOARD_HAS_CYW43) {
                return upd_fail(PL_ESP_UPD_ERR_NO_COPROCESSOR);
            }
            if (request->wLength == 0 || request->wLength > (pre ? PL_PRECHECK_LEN : PL_ROM_CMD_MAX)) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_ARG);
            }
            if (job_busy()) {
                return upd_fail(PL_ESP_UPD_ERR_BUSY);
            }
            s_staged_kind = pre ? JK_PRECHECK : JK_ROM_CMD;
            return tud_control_xfer(rhport, request, s_job_buf, request->wLength);
        }
        case PL_ESP_UPD_REQ_ROM_RESP: {
            if (!in) {
                return upd_fail(PL_ESP_UPD_ERR_BAD_REQUEST);
            }
            const job_state_t st = s_job_state;
            uint16_t plen = 0;
            uint8_t rstate = PL_PX_RESP_NONE, rerr = 0;
            if (st == JOB_PENDING || st == JOB_RUNNING) {
                rstate = PL_PX_RESP_BUSY;
            } else if (st == JOB_FINISHED) {
                rstate = s_res_state;
                rerr = s_res_err;
                plen = s_res_len;
                memcpy(s_resp_wire + PL_PX_RESP_HDR, s_res_buf, plen);
            }
            s_resp_wire[0] = rstate;
            s_resp_wire[1] = rerr;
            s_resp_wire[2] = (uint8_t)plen;
            s_resp_wire[3] = (uint8_t)(plen >> 8);
            uint16_t len = (uint16_t)(PL_PX_RESP_HDR + plen);
            if (len > request->wLength) {
                len = request->wLength;
            }
            return tud_control_xfer(rhport, request, s_resp_wire, len);
        }
        default:
            return upd_fail(PL_ESP_UPD_ERR_BAD_REQUEST);
        }
    }

    if (stage == CONTROL_STAGE_ACK) {
        if (request->bRequest == PL_ESP_UPD_REQ_ROM_CMD || request->bRequest == PL_ESP_UPD_REQ_PRECHECK) {
            s_job_len = request->wLength;
            s_job_kind = s_staged_kind;
            __dmb();
            s_job_state = JOB_PENDING;
        }
        if (request->bRequest == PL_ESP_UPD_REQ_SET_UI) {
            if (pl_esp_upd_set_ui_valid(s_set_ui_buf[0], s_set_ui_buf[1])) {
                s_pct = s_set_ui_buf[1];
                s_text = s_set_ui_buf[2];
                if (s_set_ui_buf[0] == PL_ESP_UPD_PHASE_WRITING) {
                    s_bus_gone = false; // a (re)connected host is driving a write again
                }
                s_phase = s_set_ui_buf[0];
            } else {
                s_last_error = PL_ESP_UPD_ERR_BAD_ARG;
            }
        } else if (request->bRequest == PL_ESP_UPD_REQ_EXIT) {
            // The status stage has completed by now; the loop reboots a moment
            // later (and clears the in-progress record first for VERIFIED).
            const uint8_t kind = s_exit_buf[0];
            if (kind == PL_ESP_UPD_EXIT_NORMAL || kind == PL_ESP_UPD_EXIT_VERIFIED) {
                s_exit_verified = kind == PL_ESP_UPD_EXIT_VERIFIED;
                s_exit_at_ms = now_ms() + PL_ESP_UPD_EXIT_DELAY_MS;
                s_exit_pending = true;
            } else {
                s_last_error = PL_ESP_UPD_ERR_BAD_ARG;
            }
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
    // Leave the ESP32 booted normally if the proxy put it in download mode, so
    // the normal firmware's own EN pulse finds it in a known state.
    px_release_esp32();
    // The entry flag was consumed at boot, so this lands in normal firmware.
    watchdog_reboot(0, 0, 10);
    while (true) {
        tight_loop_contents();
    }
}

void pl_esp_updater_main(uint8_t *heap, size_t heap_len, pl_esp_boot_t mode) {
    s_active = true;
    s_recovery_boot = mode == PL_ESP_BOOT_UPDATER_RECOVERY;
    s_boot_ms = now_ms();
    s_last_host_ms = s_boot_ms;
    // A board without the coprocessor says so on screen from the start.
    s_text = PL_BOARD_HAS_CYW43 ? PL_ESP_UPD_TEXT_NO_COPROCESSOR : (s_recovery_boot ? PL_ESP_UPD_TEXT_INTERRUPTED : 0);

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
        run_job(); // may block (bounded); `now` must be read after it
        const uint32_t now = now_ms();
        if (s_exit_pending && (int32_t)(now - s_exit_at_ms) >= 0) {
            if (s_exit_verified && s_record_set) {
                // The browser verified every region: the chip is whole again. If
                // the clear fails the next boot lands in recovery, the web
                // resumes (MD5 matches everywhere, nothing is rewritten) and
                // clears it then.
                pl_log("esp-updater: EXIT verified; record clear %s\r\n", rec_clear() ? "ok" : "FAILED");
            }
            reboot_to_normal();
        }
        const bool bus_gone = s_bus_gone;
        switch (pl_esp_upd_tick(s_phase, now - s_last_host_ms, job_busy(), bus_gone, s_recovery_boot)) {
        case PL_ESP_UPD_TICK_DEMOTE_WRITING:
            s_bus_gone = false;
            s_last_error = PL_ESP_UPD_ERR_WRITE_STALE;
            s_text = PL_ESP_UPD_TEXT_INTERRUPTED;
            s_last_host_ms = now; // the ordinary timeout now runs from here
            s_phase = PL_ESP_UPD_PHASE_FAILED;
            pl_log("esp-updater: WRITING abandoned (%s)\r\n", bus_gone ? "usb gone" : "host silent");
            break;
        case PL_ESP_UPD_TICK_REBOOT:
            s_last_error = PL_ESP_UPD_ERR_TIMEOUT;
            reboot_to_normal();
            break;
        case PL_ESP_UPD_TICK_NONE:
            break;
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
        sleep_ms(2);
    }
}
