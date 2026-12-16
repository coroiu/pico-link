// One funnel for every deliberate reboot (bead pico-link-g40i.5, design
// .planning/design/2026-12-14-stale-link-after-reboot.md F1): disconnect all
// Bluetooth links, kill the radio, reset. No reset drops the radio by itself,
// and headphones that keep the old link answer the next page with 0x0b.
#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef enum {
    PL_REBOOT_TO_FLASH,   // back into this firmware
    PL_REBOOT_TO_BOOTSEL, // the USB bootloader
} pl_reboot_target_t;

// Ask for a reboot. Any context on core 0, IRQs included; returns at once and
// the reset follows 0.1-0.6 s later (from pl_reboot_service, or from a fallback
// alarm if the superloop is stuck). The first request wins.
void pl_reboot_request(pl_reboot_target_t target);

// BOOTSEL with the bootrom's interface disable mask (picotool's reset request).
void pl_reboot_request_bootsel(uint32_t disable_interface_mask);

// Superloop, once per iteration.
void pl_reboot_service(void);

// True once a reboot was requested (bead pico-link-dag6.4: no USB swap starts then).
bool pl_reboot_pending(void);
