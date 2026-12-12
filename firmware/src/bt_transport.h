// Bluetooth controller transport seam (bead pico-link-6r79.1).
//
// All board-specific knowledge of how the BTstack host reaches its controller
// (CYW43 radio on the Pico 2 W / Pimoroni Plus 2 W, ESP32 over HCI UART on the
// custom board) lives behind these two calls. main.c, bt.c and a2dp.c must not
// know which one is linked. See .planning/design/2026-12-06-custom-board-bluetooth.md.
#pragma once

#include <stdbool.h>

// Very early in main(), before USB/UI init. CYW43: no-op. ESP32: will reset the
// controller and stamp the time so init can overlap its boot with other work.
void pl_bt_transport_early(void);

// Bring the controller and BTstack's run loop up (everything before pl_bt_init).
// Returns false on failure; the caller halts. Logs its own progress.
bool pl_bt_transport_init(void);

// Called by bt.c each time HCI reaches HCI_STATE_WORKING (on the BTstack run
// loop). CYW43: applies the SCO buffer-pool fix (pico-sdk #1461) -- the patch
// lives in BT-core RAM, so it is re-applied after every controller reload.
// ESP32: no-op.
void pl_bt_transport_on_hci_working(void);
