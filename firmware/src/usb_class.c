// Pico Link firmware -- the USB audio class accessor and the trial/commit
// runtime around it (usb_class.h, usb_class_logic.h).
#include "tusb.h"

#include "pico/time.h"

#include "persist.h"
#include "reboot.h"
#include "usb_class.h"
#include "usb_class_logic.h"
#include "usb_descriptors.h"
#include "usb_pump.h"

static pl_uac_mode_t s_uac_mode = PL_UAC2;

void pl_usb_uac_mode_init(pl_uac_mode_t mode) {
    // Hi-res only when this image has it: an image without PL_HIRES_USB that is
    // somehow handed 3 enumerates as plain UAC2 (the persist layer never does).
    if (mode == PL_UAC1) {
        s_uac_mode = PL_UAC1;
    } else if (PL_HIRES_USB && mode == PL_UAC2_HIRES) {
        s_uac_mode = PL_UAC2_HIRES;
    } else {
        s_uac_mode = PL_UAC2;
    }
}

uint8_t pl_usb_class_id(void) {
    return s_uac_mode == PL_UAC1 ? 1u : 2u;
}

bool pl_usb_hires_offered(void) {
    return PL_HIRES_USB && s_uac_mode == PL_UAC2_HIRES;
}

uint32_t pl_usb_uac_rate_hz(void) {
    return s_uac_mode == PL_UAC2_HIRES ? 96000u : 48000u;
}

pl_uac_mode_t pl_usb_uac_mode(void) {
    return s_uac_mode;
}

uint16_t pl_usb_uac_speaker_desc_len(void) {
    return s_uac_mode == PL_UAC1 ? PL_UAC1_SPEAKER_DESC_LEN : TUD_AUDIO_SPEAKER_STEREO_ADAPTIVE_DESC_LEN;
}

uint16_t pl_usb_uac_mic_desc_len(void) {
    return s_uac_mode == PL_UAC1 ? PL_UAC1_MIC_DESC_LEN : TUD_AUDIO_MIC_ONE_CH_DESC_LEN;
}

// --- Trial / commit / revert (bead pico-link-53wk.2) ---

// Delay between "switch is on flash" and the reboot, so the op's status reaches
// the web first (design sec 4.2 step 2).
#define PL_UC_REBOOT_DELAY_MS 300u

static bool s_trial_boot;                // this boot is an uncommitted trial
static volatile bool s_audio_req_latch;  // set from USB IRQ context
static volatile bool s_result_read_latch; // set when GET_INFO carried the one-shot result
static bool s_committed_this_boot;       // commit staged
static bool s_mounted;
static uint32_t s_mount_ms;
static bool s_sof_seen;
static uint32_t s_first_sof_ms;
static bool s_switch_pending;            // a switch was requested; reboot when flushed
static bool s_reboot_armed;
static uint32_t s_reboot_at_ms;

void pl_usb_class_trial_begin(bool trial_boot) {
    s_trial_boot = trial_boot;
}

void pl_usb_class_note_audio_request(void) {
    s_audio_req_latch = true;
}

void pl_usb_class_note_result_read(void) {
    s_result_read_latch = true;
}

bool pl_usb_class_request_switch(uint8_t cls) {
    if (!pl_persist_usb_class_switch(cls)) {
        return false;
    }
    s_switch_pending = true;
    pl_log("usb-class: switch to class %u requested (trial), rebooting once written\r\n", (unsigned)cls);
    return true;
}

bool pl_usb_class_request_hires(bool on) {
    if (!pl_persist_usb_hires_switch(on)) {
        return false;
    }
    s_switch_pending = true;
    pl_log("usb-class: 96 kHz %s requested (trial), rebooting once written\r\n", on ? "on" : "off");
    return true;
}

void pl_usb_class_status(pl_usb_class_status_t *out) {
    pl_uc_state_t st;
    pl_uh_state_t uh;
    pl_persist_usb_class_state(&st);
    pl_persist_usb_hires_state(&uh);
    out->active = pl_usb_class_id();
    out->hires = pl_uc_hires_info_byte(&st, &uh, pl_usb_hires_offered());
    out->committed = st.committed;
    out->trial = st.trial;
    out->trial_attempts = st.trial_attempts;
    out->last_result = st.last_result;
    out->last_trial = st.last_trial;
    out->trial_boot = s_trial_boot && !s_committed_this_boot;
}

void pl_usb_class_service(uint32_t now_ms) {
    // Commit: the host's audio driver bound. Thread context, so the write goes
    // through persist's queue, never from the IRQ that set the latch.
    if (s_trial_boot && !s_committed_this_boot && s_audio_req_latch) {
        s_committed_this_boot = true;
        if (pl_persist_usb_class_commit()) {
            pl_log("usb-class: audio-class request seen, committing class %u\r\n", (unsigned)s_uac_mode);
        }
    }

    // The one-shot trial result was delivered in a GET_INFO reply: clear it.
    if (s_result_read_latch) {
        s_result_read_latch = false;
        pl_persist_usb_class_ack_result();
    }

    // Fail timer inputs.
    if (!s_sof_seen && pl_usb_pump_sof_count() != 0) {
        s_sof_seen = true;
        s_first_sof_ms = now_ms;
    }
    bool mounted = tud_mounted();
    if (mounted && !s_mounted) {
        s_mount_ms = now_ms;
    }
    s_mounted = mounted;

    pl_uc_timer_t t = {
        .trial_boot = s_trial_boot,
        .committed = s_committed_this_boot,
        .sof_seen = s_sof_seen,
        .mounted = s_mounted,
        .now_ms = now_ms,
        .mount_ms = s_mount_ms,
        .first_sof_ms = s_first_sof_ms,
    };
    if (!s_reboot_armed && pl_uc_trial_timed_out(&t)) {
        pl_log("usb-class: trial class %u: no audio-class request in %u ms, rebooting\r\n", (unsigned)s_uac_mode,
               (unsigned)PL_UC_FAIL_TIMEOUT_MS);
        s_reboot_armed = true;
        s_reboot_at_ms = now_ms;
    }

    // A requested switch reboots once the record is on flash.
    if (s_switch_pending && !s_reboot_armed && pl_persist_usb_class_flushed()) {
        s_reboot_armed = true;
        s_reboot_at_ms = now_ms + PL_UC_REBOOT_DELAY_MS;
    }
    // Re-check the flush at fire time: a second request staged in the 300 ms window
    // (a restore carries both a class and a toggle) must be on flash first.
    if (s_reboot_armed && (int32_t)(now_ms - s_reboot_at_ms) >= 0 && (!s_switch_pending || pl_persist_usb_class_flushed())) {
        pl_reboot_request(PL_REBOOT_TO_FLASH);
        s_reboot_armed = false; // pl_reboot_service() takes it from here
        s_switch_pending = false;
    }
}
