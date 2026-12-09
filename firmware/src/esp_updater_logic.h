// ESP32 updater mode: the pure parts (bead pico-link-zj1c.14, ESP-2).
// Design: .planning/design/2026-12-08-esp32-update.md sec 3 and 5. Host-tested
// (tests/test_esp_updater_logic.c); no SDK or TinyUSB includes here.
//
// Updater mode is a separate boot personality: the running firmware writes an
// entry flag into uninitialised RAM and watchdog-reboots; main() reads it
// first thing and, if valid, never starts audio/Bluetooth/PSRAM. A power cycle
// leaves RAM random, so the flag is a value plus its complement and is cleared
// the moment it is read: the next boot is always normal firmware.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define PL_ESP_UPD_FLAG_MAGIC 0x45535055u // "ESPU"

// The flag, stored as two words in .uninitialized_data.
static inline void pl_esp_upd_flag_set(uint32_t w[2]) {
    w[0] = PL_ESP_UPD_FLAG_MAGIC;
    w[1] = ~PL_ESP_UPD_FLAG_MAGIC;
}

// True exactly once per set: reading consumes (clears) it.
static inline bool pl_esp_upd_flag_take(uint32_t w[2]) {
    const bool valid = (w[0] == PL_ESP_UPD_FLAG_MAGIC) && (w[1] == (uint32_t)~PL_ESP_UPD_FLAG_MAGIC);
    w[0] = 0;
    w[1] = 0;
    return valid;
}

// iface-6 ENTER_ESP_UPDATER must carry this wValue, so a stray request (a
// buggy or curious host) cannot reboot the dongle into updater mode.
#define PL_ESP_UPD_ENTER_WVALUE 0x4553u // "ES"

// Updater-interface requests (CLASS, interface recipient, wIndex = PL_ESP_UPD_ITF).
#define PL_ESP_UPD_REQ_STATUS 0x01u // IN, <= sizeof(pl_esp_upd_status_wire_t)
#define PL_ESP_UPD_REQ_SET_UI 0x02u // OUT, 3 bytes: phase, pct, text_id
#define PL_ESP_UPD_REQ_EXIT   0x03u // OUT, 1 byte: kind (0 = normal firmware)
// Guarded ROM proxy (ESP-3, esp_rom_proxy_logic.h has the rules and the
// ROM_RESP header). Every job (STRAPS / ROM_CMD / PRECHECK) is accepted by an
// OUT transfer and executed in thread context; the host polls ROM_RESP (IN),
// which answers BUSY until the job finished. One job at a time (a second one
// while BUSY stalls with PL_ESP_UPD_ERR_BUSY).
//   STRAPS    OUT wValue = mode (0 normal boot, 1 download), no data
//   ROM_CMD   OUT data = one unframed ESP ROM packet (8..1048 bytes)
//   ROM_RESP  IN  4-byte header (state, err, len le16) + decoded ROM packet
//   PRECHECK  OUT data = the first 1024 bytes of the ESP32 app image
// Custom board only; the Pimoroni stalls them with PL_ESP_UPD_ERR_NO_COPROCESSOR.
#define PL_ESP_UPD_REQ_STRAPS   0x10u
#define PL_ESP_UPD_REQ_ROM_CMD  0x11u
#define PL_ESP_UPD_REQ_ROM_RESP 0x12u
#define PL_ESP_UPD_REQ_PRECHECK 0x13u

#define PL_ESP_UPD_ITF 0 // the one vendor interface of the updater configuration
#define PL_ESP_UPD_INTERFACE_SUBCLASS 0x03
#define PL_ESP_UPD_INTERFACE_PROTOCOL 0x01

// Host-inactivity timeout (design sec 5): not applied while a write is in
// progress. Overridable at build time for bench runs.
#ifndef PL_ESP_UPD_TIMEOUT_MS
#define PL_ESP_UPD_TIMEOUT_MS 120000u
#endif
// Delay between accepting EXIT and rebooting, so the status stage completes.
#define PL_ESP_UPD_EXIT_DELAY_MS 300u

typedef enum {
    PL_ESP_UPD_PHASE_READY = 0,     // waiting for the browser
    PL_ESP_UPD_PHASE_CHECKING = 1,  // identify / read-only
    PL_ESP_UPD_PHASE_WRITING = 2,   // flash write in progress: timeout suspended
    PL_ESP_UPD_PHASE_VERIFYING = 3,
    PL_ESP_UPD_PHASE_DONE = 4,
    PL_ESP_UPD_PHASE_FAILED = 5,
    PL_ESP_UPD_PHASE_COUNT
} pl_esp_upd_phase_t;

// SET_UI / screen text ids (0 = the phase's own text); mirrors
// core/src/render/updater_screen.rs.
#define PL_ESP_UPD_TEXT_NO_COPROCESSOR 1
#define PL_ESP_UPD_TEXT_INTERRUPTED    2

typedef enum {
    PL_ESP_UPD_ERR_NONE = 0,
    PL_ESP_UPD_ERR_BAD_REQUEST = 1,    // unknown bRequest or wrong direction
    PL_ESP_UPD_ERR_NOT_IMPLEMENTED = 2,
    PL_ESP_UPD_ERR_BAD_ARG = 3,
    PL_ESP_UPD_ERR_TIMEOUT = 4,        // recorded just before the timeout reboot
    PL_ESP_UPD_ERR_NO_COPROCESSOR = 5, // proxy request on a board without the ESP32
    PL_ESP_UPD_ERR_BUSY = 6,           // proxy job already pending or running
    PL_ESP_UPD_ERR_PROXY = 7,          // a proxy job failed; the exact reason is the ROM_RESP err byte
} pl_esp_upd_err_t;

// STATUS flags.
#define PL_ESP_UPD_FLAG_BOARD_HAS_ESP32 (1u << 0) // this board has the coprocessor wired
#define PL_ESP_UPD_FLAG_EXIT_PENDING    (1u << 1)

typedef struct __attribute__((packed)) {
    uint8_t ver;        // 1
    uint8_t phase;
    uint8_t last_error;
    uint8_t flags;
    uint8_t ui_pct;
    uint8_t ui_text;
    uint16_t reserved;
    uint32_t uptime_ms;
    uint32_t idle_ms;    // since the last host request on the updater interface
    uint32_t timeout_ms; // PL_ESP_UPD_TIMEOUT_MS
    uint32_t requests;   // host requests seen
    uint32_t chip_magic; // value of the last successful READ_REG 0x40001000 (ESP32 = 0x00f01d83); 0 until seen
} pl_esp_upd_status_wire_t;
_Static_assert(sizeof(pl_esp_upd_status_wire_t) == 28, "status wire layout is part of the host contract");

#define PL_ESP_UPD_STATUS_VER 1

// SET_UI argument check. The screen only ever sees validated values.
static inline bool pl_esp_upd_set_ui_valid(uint8_t phase, uint8_t pct) {
    return phase < PL_ESP_UPD_PHASE_COUNT && pct <= 100;
}

// True when the host has been silent too long. A write in progress never times
// out: the browser may be slow, and rebooting mid-write is exactly the
// interrupted-update case the design tries to avoid causing itself.
static inline bool pl_esp_upd_timed_out(uint8_t phase, uint32_t idle_ms, uint32_t timeout_ms) {
    return phase != PL_ESP_UPD_PHASE_WRITING && idle_ms >= timeout_ms;
}
