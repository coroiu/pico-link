// Pico Link firmware -- bead pico-link-dag6.1: the swap. See usb_presence.h.
#include "pico/time.h"
#include "tusb.h"

#include "esp_updater.h"
#include "usb_audio.h"
#include "usb_class.h"
#include "usb_mic.h"
#include "usb_presence.h"
#include "usb_presence_logic.h"
#include "usb_pump.h"

static pl_pres_t s_pres; // zero == presented
static volatile bool s_hidden_flag; // read by descriptor callbacks (any context)
static volatile bool s_want_valid;
static volatile bool s_want_hidden;

bool pl_usb_presence_hidden(void) {
    return s_hidden_flag;
}

bool pl_usb_presence_swapping(void) {
    return s_pres.detached || s_want_valid;
}

unsigned pl_usb_presence_swap_count(void) {
    return s_pres.swaps;
}

bool pl_usb_presence_request(bool hidden) {
    // A request for the personality we are heading to (or already in) is a no-op.
    const bool heading = s_pres.detached ? s_pres.target_hidden : s_pres.hidden;
    if (pl_esp_updater_active() || s_want_valid || heading == hidden) {
        return false;
    }
    if (hidden) {
        // Never hide while a 53wk class trial is uncommitted: a hidden trial
        // sees no audio-class request and would falsely revert after 15 s.
        pl_usb_class_status_t st;
        pl_usb_class_status(&st);
        if (st.trial_boot) {
            return false;
        }
    }
    s_want_hidden = hidden;
    s_want_valid = true;
    return true;
}

void pl_usb_presence_service(void) {
    if (!s_pres.detached && !s_want_valid) {
        return;
    }
    // Held across the pull-up change so tud_task() (the 0xC0 worker) is not
    // mid-request while the bus goes away; if the worker holds it, retry on the
    // next pass.
    if (!pl_usb_lock_try()) {
        return;
    }
    const uint64_t now = time_us_64();
    if (s_pres.detached) {
        if (pl_pres_step(&s_pres, now) == PL_PRES_STEP_ATTACH) {
            s_hidden_flag = s_pres.hidden;
            tud_connect(); // host bus-resets; tud_mount_cb re-arms SOF/servo/mic
        }
    } else {
        const bool want = s_want_hidden;
        s_want_valid = false;
        if (pl_pres_begin(&s_pres, want, now)) {
            tud_disconnect();
            // A pull-up drop raises no UNPLUGGED/umount event, so state a
            // previous host left behind is cleared by hand: a stale `streaming`
            // would block deferred flash writes (persist.h).
            pl_usb_audio_detach_reset();
            pl_usb_mic_bus_reset();
        }
    }
    pl_usb_unlock();
}
