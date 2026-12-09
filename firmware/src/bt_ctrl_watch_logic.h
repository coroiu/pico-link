// Decides when the Bluetooth controller chip counts as "not responding"
// (bead pico-link-ltvh). Pure, so it is host-tested
// (tests/test_bt_ctrl_watch_logic.c).
//
// A blank or dead ESP32 never completes HCI init: BTstack resends HCI Reset
// forever. A healthy controller reaches HCI_STATE_WORKING in about 2 s.
//   - No controller HCI event at all for SILENT_MS: nothing is answering.
//   - Events arrive but init still has not finished after SLOW_MS: a slow
//     controller gets 3x the grace before it is called broken.
// The flag clears the moment HCI is WORKING.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define PL_BT_CTRL_SILENT_MS 10000u
#define PL_BT_CTRL_SLOW_MS 30000u

typedef struct {
    bool armed;
    uint64_t start_us;
    bool flagged;
} pl_bt_ctrl_watch_t;

static inline void pl_bt_ctrl_watch_arm(pl_bt_ctrl_watch_t *w, uint64_t now_us) {
    w->armed = true;
    w->start_us = now_us;
    w->flagged = false;
}

// Feed one sample. Returns true when `flagged` CHANGED (the caller pushes the
// new value). `rx_events` is the cumulative count of controller HCI events.
static inline bool pl_bt_ctrl_watch_step(pl_bt_ctrl_watch_t *w, uint64_t now_us, bool hci_working, uint32_t rx_events) {
    if (!w->armed) {
        return false;
    }
    bool want = false;
    if (!hci_working) {
        uint64_t elapsed_ms = (now_us - w->start_us) / 1000u;
        want = elapsed_ms >= (rx_events == 0 ? PL_BT_CTRL_SILENT_MS : PL_BT_CTRL_SLOW_MS);
    }
    if (want == w->flagged) {
        return false;
    }
    w->flagged = want;
    return true;
}
