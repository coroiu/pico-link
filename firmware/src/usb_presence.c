// Pico Link firmware -- bead pico-link-dag6.1: the swap. See usb_presence.h.
#include "pico/time.h"
#include "tusb.h"

#include "esp_updater.h"
#include "reboot.h"
#include "usb_presence_env.h"
#include "usb_audio.h"
#include "usb_class.h"
#include "usb_mic.h"
#include "usb_presence.h"
#include "usb_hide_policy_logic.h"
#include "usb_presence_logic.h"
#include "usb_pump.h"

static pl_pres_t s_pres; // zero == presented
static volatile bool s_hidden_flag; // read by descriptor callbacks (any context)
static volatile bool s_want_valid;
static volatile bool s_want_hidden;

// Bead pico-link-dag6.4: the policy. Thread context (superloop) only, except the
// enabled flag, which a setter in another context may write.
static pl_hidepol_t s_pol;
static bool s_pol_inited;
static volatile bool s_hide_enabled; // default Off
static uint64_t s_pol_next_us;
#ifdef PL_DEBUG_REMOTE
static volatile bool s_pol_suspended;
#endif

bool pl_usb_hide_enabled(void) {
    return s_hide_enabled;
}

void pl_usb_hide_set_enabled(bool enabled) {
    s_hide_enabled = enabled;
#ifdef PL_DEBUG_REMOTE
    s_pol_suspended = false;
#endif
}

#ifdef PL_DEBUG_REMOTE
void pl_usb_presence_policy_suspend(bool suspend) {
    s_pol_suspended = suspend;
}

bool pl_usb_presence_policy_suspended(void) {
    return s_pol_suspended;
}
#endif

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

// Runs every ~100 ms from the superloop (the class-status read goes through persist).
static void policy_tick(void) {
    const uint64_t now = time_us_64();
    if (!s_pol_inited) {
        pl_hidepol_init(&s_pol, now);
        s_pol_inited = true;
    }
    if (now < s_pol_next_us) {
        return;
    }
    s_pol_next_us = now + 100000u;
#ifdef PL_DEBUG_REMOTE
    if (s_pol_suspended) {
        return;
    }
#endif
    pl_usb_class_status_t st;
    pl_usb_class_status(&st);
    const pl_hidepol_in_t in = {
        .enabled = s_hide_enabled,
        .link_connected = pl_usb_presence_env_link_connected(),
        .voice_active = pl_usb_presence_env_voice_active(),
        .trial_pending = st.trial_boot,
        .blocked = pl_reboot_pending() || pl_esp_updater_active(),
        .hidden = s_pres.hidden,
        .swapping = s_pres.detached || s_want_valid,
    };
    const pl_hidepol_action_t act = pl_hidepol_decide(&s_pol, &in, now);
    if (act != PL_HIDEPOL_NONE && pl_usb_presence_request(act == PL_HIDEPOL_HIDE)) {
        pl_hidepol_swap_started(&s_pol, now);
    }
}

void pl_usb_presence_service(void) {
    policy_tick();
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
            // Flush the PCM ring so a personality never starts with stale audio
            // (consumer-safety rules: see usb_presence_env.c).
            pl_usb_presence_env_flush_pcm();
        }
    }
    pl_usb_unlock();
}
