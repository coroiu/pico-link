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
#define PL_ESP_UPD_REQ_EXIT   0x03u // OUT, 1 byte: kind (PL_ESP_UPD_EXIT_*)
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
// EXIT kinds. Both reboot into normal firmware; they differ in what happens to
// the "ESP update in progress" record (design sec 5):
//   NORMAL   (0) leaves it alone. If a write touched the chip the next boot comes
//            straight back into updater mode (recovery boot).
//   VERIFIED (1) the browser asserts every region matched its MD5 after the
//            write: clear the record. This is a host assertion, not something
//            the RP re-derives (it never sees the segment contents); a wrong
//            assertion costs a dead controller with no recovery prompt, a
//            missing one only an extra trip through updater mode.
// Any other value is refused (last_error BAD_ARG, no reboot).
#define PL_ESP_UPD_EXIT_NORMAL   0u
#define PL_ESP_UPD_EXIT_VERIFIED 1u

// WRITING is bounded, not exempt (ESP-7). While a write is in progress the
// browser polls ROM_RESP every ~10 ms and every proxy job is itself bounded
// (pl_rom_timeout_ms caps at 60 s, and the loop never judges silence while a job
// is pending/running), so genuine silence between jobs is milliseconds. 180 s is
// three times the worst single-job cap: a slow or throttled tab never trips it,
// a dead host does. On trip the phase becomes FAILED/INTERRUPTED and the normal
// 120 s timeout then applies.
#ifndef PL_ESP_UPD_WRITING_STALE_MS
#define PL_ESP_UPD_WRITING_STALE_MS 180000u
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
    PL_ESP_UPD_ERR_WRITE_STALE = 8,    // WRITING abandoned: host silent too long or the USB bus went away
} pl_esp_upd_err_t;

// STATUS flags.
#define PL_ESP_UPD_FLAG_BOARD_HAS_ESP32 (1u << 0) // this board has the coprocessor wired
#define PL_ESP_UPD_FLAG_EXIT_PENDING    (1u << 1)
#define PL_ESP_UPD_FLAG_RECOVERY_BOOT   (1u << 2) // entered because the in-progress record was set (no web request)
#define PL_ESP_UPD_FLAG_WRITE_RECORD    (1u << 3) // the in-progress record is set right now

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

// What the updater loop does on one pass (the loop calls this; the host test
// drives the same function, so "WRITING leaves after the host dies" is tested on
// the code that runs, not a copy).
//   job_busy      a proxy job is pending or running: bounded elsewhere, never judged
//   bus_gone      USB unmounted/suspended/reset since the last pass while WRITING
//   recovery_boot entered by the in-progress record: waits for the browser with
//                 no idle timeout, because rebooting would only land back here
typedef enum {
    PL_ESP_UPD_TICK_NONE = 0,
    PL_ESP_UPD_TICK_DEMOTE_WRITING = 1, // phase -> FAILED / INTERRUPTED, idle clock restarts
    PL_ESP_UPD_TICK_REBOOT = 2,         // leave for normal firmware
} pl_esp_upd_tick_t;

static inline pl_esp_upd_tick_t pl_esp_upd_tick(uint8_t phase, uint32_t idle_ms, bool job_busy, bool bus_gone,
                                                bool recovery_boot) {
    if (job_busy) {
        return PL_ESP_UPD_TICK_NONE;
    }
    if (phase == PL_ESP_UPD_PHASE_WRITING) {
        return (bus_gone || idle_ms >= PL_ESP_UPD_WRITING_STALE_MS) ? PL_ESP_UPD_TICK_DEMOTE_WRITING
                                                                    : PL_ESP_UPD_TICK_NONE;
    }
    if (recovery_boot) {
        return PL_ESP_UPD_TICK_NONE;
    }
    return pl_esp_upd_timed_out(phase, idle_ms, PL_ESP_UPD_TIMEOUT_MS) ? PL_ESP_UPD_TICK_REBOOT : PL_ESP_UPD_TICK_NONE;
}

// ---- The "ESP update in progress" record (design sec 5) ----
// One 4 KiB flash sector directly below the persist bank (see CMakeLists.txt,
// PL_ESP_RECORD_FLASH_OFFSET); only its first 16 bytes are used. It is NOT part of
// the persist TLV store, so the persist schema and its tests are untouched.
// Blank (erased, all 0xFF) = no update in progress. Set = erase + program once,
// BEFORE the first FLASH_BEGIN reaches the ESP32; clear = erase only (a torn clear
// reads as invalid and invalid counts as clear, which is safe: a clear is only
// ever issued after a verified write).
#define PL_ESP_REC_MAGIC   0x52505345u // "ESPR"
#define PL_ESP_REC_VERSION 1u
#define PL_ESP_REC_STATE_IN_PROGRESS 1u
#define PL_ESP_REC_LEN 16u

typedef enum {
    PL_ESP_REC_BLANK = 0,       // erased: no update in progress
    PL_ESP_REC_IN_PROGRESS = 1, // valid record: the chip may be half written
    PL_ESP_REC_INVALID = 2,     // not blank, not valid (torn erase/program): treated as clear
} pl_esp_rec_class_t;

static inline uint32_t pl_esp_rec_crc32(const uint8_t *p, unsigned n) {
    uint32_t c = 0xFFFFFFFFu;
    for (unsigned i = 0; i < n; i++) {
        c ^= p[i];
        for (int k = 0; k < 8; k++) {
            c = (c >> 1) ^ (0xEDB88320u & (0u - (c & 1u)));
        }
    }
    return ~c;
}

static inline void pl_esp_rec_put32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8);
    p[2] = (uint8_t)(v >> 16);
    p[3] = (uint8_t)(v >> 24);
}
static inline uint32_t pl_esp_rec_get32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

// Fills the first PL_ESP_REC_LEN bytes of `page` with the in-progress record.
static inline void pl_esp_rec_encode(uint8_t *page) {
    pl_esp_rec_put32(page, PL_ESP_REC_MAGIC);
    page[4] = PL_ESP_REC_VERSION;
    page[5] = PL_ESP_REC_STATE_IN_PROGRESS;
    page[6] = 0;
    page[7] = 0;
    pl_esp_rec_put32(page + 8, 0);
    pl_esp_rec_put32(page + 12, pl_esp_rec_crc32(page, 12));
}

// Classifies the first PL_ESP_REC_LEN bytes read from the record sector.
static inline pl_esp_rec_class_t pl_esp_rec_classify(const uint8_t *p) {
    bool blank = true;
    for (unsigned i = 0; i < PL_ESP_REC_LEN; i++) {
        if (p[i] != 0xFF) {
            blank = false;
            break;
        }
    }
    if (blank) {
        return PL_ESP_REC_BLANK;
    }
    if (pl_esp_rec_get32(p) == PL_ESP_REC_MAGIC && p[4] == PL_ESP_REC_VERSION &&
        p[5] == PL_ESP_REC_STATE_IN_PROGRESS && pl_esp_rec_get32(p + 12) == pl_esp_rec_crc32(p, 12)) {
        return PL_ESP_REC_IN_PROGRESS;
    }
    return PL_ESP_REC_INVALID;
}

// Boot decision (design sec 5). The entry flag (a web ENTER) always wins and is
// plain updater mode. Otherwise a set record sends the boot into updater mode
// (recovery) unless the escape button (B) is held, which gives normal firmware
// for that boot only (the record stays set, so the next boot asks again).
typedef enum {
    PL_ESP_BOOT_NORMAL = 0,
    PL_ESP_BOOT_UPDATER_REQUESTED = 1,
    PL_ESP_BOOT_UPDATER_RECOVERY = 2,
} pl_esp_boot_t;

static inline pl_esp_boot_t pl_esp_boot_decide(bool entry_flag, pl_esp_rec_class_t rec, bool escape_held) {
    if (entry_flag) {
        return PL_ESP_BOOT_UPDATER_REQUESTED;
    }
    if (rec == PL_ESP_REC_IN_PROGRESS && !escape_held) {
        return PL_ESP_BOOT_UPDATER_RECOVERY;
    }
    return PL_ESP_BOOT_NORMAL;
}
