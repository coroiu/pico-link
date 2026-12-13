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
// Called from the voice tick while a SCO link is up; self-rate-limited (~1 Hz).
// cyw43: polls the patch liveness/stats; when the controller reset (patchram is
// volatile) it re-applies the patch and returns true so the caller drops and
// recovers the voice link. Other transports: no-op, false.
bool pl_bt_transport_voice_poll(void);

#ifdef PL_DEBUG_REMOTE
// Debug: simulate a cyw43 controller reset (clears the patch's patchram enables)
// so the next poll proves recovery. 0 = done, -1 = refused (SCO link not OFF),
// -2 = unsupported transport. Core 0 / BTstack context only.
int pl_bt_transport_debug_force_reset(void);
// q3ww: log one core_ready/probe sample (raw SP/reset-vector words, hci state, timestamp). cyw43 only.
void pl_bt_transport_debug_core_sample(const char *tag);
// q3ww: start the 100 ms boot sampler (cyw43, BTstack context).
void pl_bt_transport_debug_core_sample_boot(void);
// q3ww: full BT power cycle (HCI_POWER_OFF then ON) with the sampler running. 0 ok, -1 refused, -2 unsupported.
int pl_bt_transport_debug_btcycle(void);
#endif
