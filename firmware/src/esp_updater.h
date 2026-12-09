// ESP32 updater mode (bead pico-link-zj1c.14, ESP-2: the skeleton).
// Design: .planning/design/2026-12-08-esp32-update.md sec 3, 5.
//
// A boot personality, not a feature of the normal firmware. The running firmware
// calls pl_esp_updater_request_entry() (from the iface-6 ENTER_ESP_UPDATER
// request, via the superloop) which sets a flag in uninitialised RAM and
// watchdog-reboots. main() calls pl_esp_updater_take_entry_flag() before
// anything else that matters (before PSRAM, audio, BTstack and the ESP32 EN
// pulse); on true it calls pl_esp_updater_main() and never returns.
//
// In updater mode the dongle runs only USB (one vendor interface, no CDC, no
// audio, no HID: no tty and no kext on macOS), the panel and a status loop.
// ESP-2 touches no ESP32 pin and speaks no ROM protocol; the proxy requests are
// reserved and stall (esp_updater_logic.h). The host-inactivity timeout and the
// EXIT request both end in a reboot into normal firmware (the flag is already
// consumed, so a power cycle can never land here by itself).
#ifndef PICO_LINK_ESP_UPDATER_H
#define PICO_LINK_ESP_UPDATER_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "device/usbd_pvt.h"

#include "board.h"

// iface-6 ENTER_ESP_UPDATER is accepted on the custom board always, and on the
// Pimoroni only in PL_DEBUG_REMOTE builds (bench: enumeration, screen, timeout,
// exit without an ESP32 present). A release Pimoroni build stalls the request.
#if !PL_BOARD_HAS_CYW43 || defined(PL_DEBUG_REMOTE)
#define PL_ESP_UPDATER_ENTRY_ALLOWED 1
#else
#define PL_ESP_UPDATER_ENTRY_ALLOWED 0
#endif

#include "esp_updater_logic.h"

// Must be the first thing main() decides on. Consumes the entry flag (set by
// pl_esp_updater_request_entry(), true exactly once) and, on the custom board,
// reads the "ESP update in progress" record: a set record sends the boot into
// updater mode (PL_ESP_BOOT_UPDATER_RECOVERY) unless B is held (design sec 5).
// Pimoroni builds never have a record and never return RECOVERY.
pl_esp_boot_t pl_esp_updater_boot_decision(void);

// USB unmount / suspend / bus reset (IRQ or usb task context): if a write is in
// progress the loop abandons WRITING instead of waiting for a host that is gone.
// No-op outside updater mode. Called from usb_np_itf.c's tud_umount_cb and
// tud_suspend_cb (the one definition of those callbacks) and from the driver's
// reset hook.
void pl_esp_updater_on_bus_gone(void);

// Thread context. Sets the flag and reboots via the watchdog ~100 ms out; spins
// until it fires, so never returns.
void pl_esp_updater_request_entry(void) __attribute__((noreturn));

// True once pl_esp_updater_main() has started: selects the updater USB
// descriptors in usb_descriptors.c.
bool pl_esp_updater_active(void);

// Never returns. `heap` is the board's UI arena (see main.c); updater mode
// creates no PlUi.
// `mode` is the result of pl_esp_updater_boot_decision() (never NORMAL).
void pl_esp_updater_main(uint8_t *heap, size_t heap_len, pl_esp_boot_t mode) __attribute__((noreturn));

// The TinyUSB class driver for the updater interface, for usb_reset.c's
// usbd_app_driver_get_cb. Never matches in the normal configuration.
usbd_class_driver_t const *pl_esp_upd_driver(void);

#endif // PICO_LINK_ESP_UPDATER_H
