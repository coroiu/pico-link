// See reboot.h.
#include "reboot.h"

#include <stdbool.h>

#include "hardware/sync.h"
#include "hardware/watchdog.h"
#include "pico/bootrom.h"
#include "pico/time.h"

#include "bt.h"
#include "bt_transport.h"
#include "usb_pump.h"

#define PL_REBOOT_DISCONNECT_TIMEOUT_US 500000u
// Lets the request's own USB status stage and the log line get out.
#define PL_REBOOT_MIN_US 100000u
#define PL_REBOOT_LOG_DRAIN_US 50000u
// The superloop is stuck if it has not reset by now: reset from IRQ instead, so
// picotool's BOOTSEL request still works on a hung main loop.
#define PL_REBOOT_FALLBACK_MS 900u

static volatile bool s_requested;
static volatile pl_reboot_target_t s_target;
static volatile uint32_t s_bootsel_mask;
static uint64_t s_requested_at_us;

static enum { PL_REBOOT_START, PL_REBOOT_WAIT, PL_REBOOT_FLUSH } s_state;
static uint64_t s_reset_at_us;

static void __attribute__((noreturn)) reboot_now(void) {
    // No interrupts from here: the radio driver must not run against a chip
    // that is off, and a fault there would turn a BOOTSEL request into a panic.
    (void)save_and_disable_interrupts();
    pl_bt_transport_radio_kill();
    busy_wait_us(5000);
    if (s_target == PL_REBOOT_TO_BOOTSEL) {
        // No activity LED wired on any board.
        rom_reset_usb_boot_extra(-1, s_bootsel_mask, false);
    } else {
        watchdog_reboot(0, 0, 0);
    }
    while (true) {
        tight_loop_contents();
    }
}

static int64_t reboot_fallback(alarm_id_t id, void *user) {
    (void)id;
    (void)user;
    reboot_now();
}

static void request(pl_reboot_target_t target, uint32_t mask) {
    uint32_t irq = save_and_disable_interrupts();
    bool first = !s_requested;
    if (first) {
        s_target = target;
        s_bootsel_mask = mask;
        s_requested_at_us = time_us_64();
        s_requested = true;
    }
    restore_interrupts(irq);
    if (first && add_alarm_in_ms(PL_REBOOT_FALLBACK_MS, reboot_fallback, NULL, true) < 0) {
        reboot_now(); // no fallback for a stuck superloop: reset without the disconnect
    }
}

void pl_reboot_request(pl_reboot_target_t target) {
    request(target, 0);
}

void pl_reboot_request_bootsel(uint32_t disable_interface_mask) {
    request(PL_REBOOT_TO_BOOTSEL, disable_interface_mask);
}

bool pl_reboot_pending(void) {
    return s_requested;
}

void pl_reboot_service(void) {
    if (!s_requested) {
        return;
    }
    uint64_t now = time_us_64();
    switch (s_state) {
        case PL_REBOOT_START:
            pl_log("reboot: %s requested, disconnecting\r\n",
                   s_target == PL_REBOOT_TO_BOOTSEL ? "BOOTSEL" : "restart");
            pl_bt_reboot_disconnect();
            s_state = PL_REBOOT_WAIT;
            break;
        case PL_REBOOT_WAIT: {
            int left = pl_bt_reboot_links_left();
            if (left != 0 && now - s_requested_at_us < PL_REBOOT_DISCONNECT_TIMEOUT_US) {
                break;
            }
            unsigned long ms = (unsigned long)((now - s_requested_at_us) / 1000u);
            if (left == 0) {
                pl_log("reboot: disconnected n=%d in %lu ms\r\n", pl_bt_reboot_links_dropped(), ms);
            } else {
                pl_log("reboot: disconnect timed out after %lu ms (n=%d left=%d)\r\n", ms,
                       pl_bt_reboot_links_dropped(), left);
            }
            uint64_t earliest = s_requested_at_us + PL_REBOOT_MIN_US;
            s_reset_at_us = now + PL_REBOOT_LOG_DRAIN_US > earliest ? now + PL_REBOOT_LOG_DRAIN_US : earliest;
            s_state = PL_REBOOT_FLUSH;
            break;
        }
        case PL_REBOOT_FLUSH:
            if (now >= s_reset_at_us) {
                reboot_now();
            }
            break;
    }
}
