// Pico Link firmware -- the USB audio class trial/commit/revert state machine
// (bead pico-link-53wk.2, design .planning/design/2026-12-15-uac-runtime-switch.md
// sec 4 and 5). Header-only and free of pico-sdk/TinyUSB so it is host-tested
// (firmware/tests/test_usb_class_logic.c). persist.c owns the PL:S:12 record
// and calls these; usb_class.c owns the fail timer and the commit latch.
//
// Class values are the pl_uac_mode_t values: 1 = UAC1, 2 = UAC2.
#ifndef PICO_LINK_USB_CLASS_LOGIC_H
#define PICO_LINK_USB_CLASS_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#define PL_UC_CLASS_UAC1 1u
#define PL_UC_CLASS_UAC2 2u

// A trial boot is allowed this many boots before it is reverted.
#define PL_UC_MAX_ATTEMPTS 2u
// Trial boot with a host on the bus and no audio request this long: reboot.
#define PL_UC_FAIL_TIMEOUT_MS 15000u

#define PL_UC_RESULT_NONE 0u
#define PL_UC_RESULT_COMMITTED 1u
#define PL_UC_RESULT_REVERTED 2u

// The PL:S:12 payload (persist.c adds the version byte and CRC).
typedef struct {
    uint8_t committed;      // 1 or 2
    uint8_t trial;          // 0 = none, else the candidate class
    uint8_t trial_attempts; // 0..PL_UC_MAX_ATTEMPTS
    uint8_t last_result;    // PL_UC_RESULT_*, one-shot
} pl_uc_state_t;

static inline bool pl_uc_class_valid(uint8_t c) {
    return c == PL_UC_CLASS_UAC1 || c == PL_UC_CLASS_UAC2;
}

// A record that passed its CRC can still hold nonsense: all of these must hold
// or the record is treated as invalid.
static inline bool pl_uc_state_valid(const pl_uc_state_t *s) {
    return pl_uc_class_valid(s->committed) && (s->trial == 0 || pl_uc_class_valid(s->trial)) &&
           s->trial_attempts <= PL_UC_MAX_ATTEMPTS && s->last_result <= PL_UC_RESULT_REVERTED;
}

typedef enum {
    PL_UC_REC_ABSENT,  // no PL:S:12 tag
    PL_UC_REC_VALID,   // CRC, version and fields all good
    PL_UC_REC_INVALID, // present but bad length/version/CRC/fields
} pl_uc_rec_kind_t;

typedef struct {
    uint8_t use_class;     // the class this boot enumerates as
    pl_uc_state_t next;    // the state after this boot's decision
    bool write;            // next differs from what is stored: write it
    bool trial_boot;       // this boot is a trial: a commit is still owed
} pl_uc_boot_t;

// Boot decision (design sec 4.2 step 3 and sec 5). `store_existing` = the
// store shows a prior install (any PL:M/PL:D/PL:P record or PL:S:0..11).
// `default_class` is PL_USB_UAC_DEFAULT, used for a virgin store only.
//
// - Absent or invalid record: an existing install is pinned to UAC2 (a corrupt
//   record never moves a working install to a new class); a virgin store gets
//   the build default.
// - Valid, no trial: obey `committed`.
// - Valid, trial pending: below PL_UC_MAX_ATTEMPTS count the attempt and use the
//   trial class; at the limit clear the trial, record "reverted", use committed.
static inline pl_uc_boot_t pl_uc_boot_decide(pl_uc_rec_kind_t kind, const pl_uc_state_t *stored, bool store_existing,
                                             uint8_t default_class) {
    pl_uc_boot_t out = {0};
    if (kind != PL_UC_REC_VALID || stored == 0 || !pl_uc_state_valid(stored)) {
        uint8_t c = store_existing ? PL_UC_CLASS_UAC2 : (pl_uc_class_valid(default_class) ? default_class : PL_UC_CLASS_UAC2);
        out.use_class = c;
        out.next = (pl_uc_state_t){.committed = c};
        out.write = true;
        return out;
    }
    out.next = *stored;
    if (stored->trial == 0) {
        out.use_class = stored->committed;
        return out;
    }
    if (stored->trial == stored->committed) {
        // Never created by a request; drop it without spending an attempt.
        out.next.trial = 0;
        out.next.trial_attempts = 0;
        out.use_class = stored->committed;
        out.write = true;
        return out;
    }
    if (stored->trial_attempts >= PL_UC_MAX_ATTEMPTS) {
        out.next.trial = 0;
        out.next.trial_attempts = 0;
        out.next.last_result = PL_UC_RESULT_REVERTED;
        out.use_class = stored->committed;
        out.write = true;
        return out;
    }
    out.next.trial_attempts = (uint8_t)(stored->trial_attempts + 1u);
    out.use_class = stored->trial;
    out.write = true;
    out.trial_boot = true;
    return out;
}

// The host's audio driver bound during a trial boot: the trial class becomes
// the committed one. Returns false (state untouched) when no trial is pending.
static inline bool pl_uc_commit(pl_uc_state_t *s) {
    if (s->trial == 0 || !pl_uc_class_valid(s->trial)) {
        return false;
    }
    s->committed = s->trial;
    s->trial = 0;
    s->trial_attempts = 0;
    s->last_result = PL_UC_RESULT_COMMITTED;
    return true;
}

// A switch request (web op, Settings, or a restore from backup: all start a
// TRIAL, never a direct commit). Returns true when the state changed and a
// reboot is needed; false for an invalid class or when the request is already
// the committed class with no trial pending.
static inline bool pl_uc_request_switch(pl_uc_state_t *s, uint8_t cls) {
    if (!pl_uc_class_valid(cls)) {
        return false;
    }
    if (cls == s->committed) {
        if (s->trial == 0) {
            return false;
        }
        // Switching back while a trial is pending: cancel it.
        s->trial = 0;
        s->trial_attempts = 0;
        return true;
    }
    s->trial = cls;
    s->trial_attempts = 0;
    return true;
}

// The web read the one-shot result: clear it. True if it was set.
static inline bool pl_uc_ack_result(pl_uc_state_t *s) {
    if (s->last_result == PL_UC_RESULT_NONE) {
        return false;
    }
    s->last_result = PL_UC_RESULT_NONE;
    return true;
}

// Inputs to the fail timer, all in thread context.
typedef struct {
    bool trial_boot;      // this boot is an uncommitted trial
    bool committed;       // the commit latch fired (or the write is done)
    bool sof_seen;        // the bus carried SOFs: a host is present
    bool mounted;         // tud_mount_cb ran
    uint32_t now_ms;
    uint32_t mount_ms;    // when mounted
    uint32_t first_sof_ms;
} pl_uc_timer_t;

// True when a trial boot should reboot to count the failed attempt: a host is
// present and PL_UC_FAIL_TIMEOUT_MS passed since mount (or, never mounted,
// since the first SOF) without an audio-class request. With no SOFs (charger,
// no host) the timer never runs. Wrap-safe.
static inline bool pl_uc_trial_timed_out(const pl_uc_timer_t *t) {
    if (!t->trial_boot || t->committed || !t->sof_seen) {
        return false;
    }
    uint32_t start = t->mounted ? t->mount_ms : t->first_sof_ms;
    return (uint32_t)(t->now_ms - start) >= PL_UC_FAIL_TIMEOUT_MS;
}

#endif // PICO_LINK_USB_CLASS_LOGIC_H
