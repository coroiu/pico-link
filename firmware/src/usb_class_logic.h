// Pico Link firmware -- the USB audio class trial/commit/revert state machine
// (bead pico-link-53wk.2, design .planning/design/2026-12-15-uac-runtime-switch.md
// sec 4 and 5). Header-only and free of pico-sdk/TinyUSB so it is host-tested
// (firmware/tests/test_usb_class_logic.c). persist.c owns the PL:S:12 record
// and calls these; usb_class.c owns the fail timer and the commit latch.
//
// Class values are the pl_uac_mode_t values: 1 = UAC1, 2 = UAC2, 3 = UAC2
// Hi-res 96 kHz (bead pico-link-f1rf.4; compiled in only with PL_HIRES_USB).
// A class value this image does not accept (3 in a build without PL_HIRES_USB,
// and 4..255 always) is "unknown = no change" everywhere -- op 27, backup key 9
// restore, and the PL:S:12 record at boot, which is never rewritten (design
// 2026-12-15-ldac-96khz sec 4, f1rf.2). That is also what an older firmware
// does when it reads committed=3 after a downgrade: it runs UAC2 and leaves
// the record alone.
#ifndef PICO_LINK_USB_CLASS_LOGIC_H
#define PICO_LINK_USB_CLASS_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#define PL_UC_CLASS_UAC1 1u
#define PL_UC_CLASS_UAC2 2u
#define PL_UC_CLASS_HIRES 3u
#define PL_UC_CLASS_UNKNOWN_MIN 3u

// Bead pico-link-f1rf.4: the Hi-res (96 kHz USB) class. OFF until f1rf.5 gives
// the pipeline a 96 -> 48 decimator (a 48 kHz sink on a 96 kHz ring would play
// at the wrong speed). OFF: this header, the descriptors and the TinyUSB buffers
// are exactly the pre-f1rf.4 ones. Debug builds for the f1rf.5/.7 proofs set
// -DPL_HIRES_USB=1 (CMake -DPL_HIRES_USB=ON).
#ifndef PL_HIRES_USB
#define PL_HIRES_USB 0
#endif

// GET_INFO v6 usb_modes_supported: bit N set = this image accepts class value N.
#if PL_HIRES_USB
#define PL_UC_MODES_SUPPORTED ((1u << PL_UC_CLASS_UAC1) | (1u << PL_UC_CLASS_UAC2) | (1u << PL_UC_CLASS_HIRES))
#else
#define PL_UC_MODES_SUPPORTED ((1u << PL_UC_CLASS_UAC1) | (1u << PL_UC_CLASS_UAC2))
#endif

// A trial boot is allowed this many boots before it is reverted.
#define PL_UC_MAX_ATTEMPTS 2u
// Trial boot with a host on the bus and no audio request this long: reboot.
#define PL_UC_FAIL_TIMEOUT_MS 15000u

#define PL_UC_RESULT_NONE 0u
#define PL_UC_RESULT_COMMITTED 1u
#define PL_UC_RESULT_REVERTED 2u

// The PL:S:12 payload (persist.c adds the version byte and CRC).
typedef struct {
    uint8_t committed;      // 1, 2 or (PL_HIRES_USB) 3
    uint8_t trial;          // 0 = none, else the candidate class
    uint8_t trial_attempts; // 0..PL_UC_MAX_ATTEMPTS
    uint8_t last_result;    // PL_UC_RESULT_*, one-shot
    // RAM only, NEVER stored (the PL:S:12 record layout is unchanged, so an older
    // firmware reads it as before): the class whose trial last reverted, 0 =
    // unknown. Set by the boot that reverts, cleared with the one-shot result, so
    // it names the failed mode only until a power cycle (bead pico-link-f1rf.6).
    uint8_t last_trial;
} pl_uc_state_t;

// A class this image accepts: exactly the bits of PL_UC_MODES_SUPPORTED.
static inline bool pl_uc_class_valid(uint8_t c) {
    return c >= 1u && c <= 7u && ((PL_UC_MODES_SUPPORTED >> c) & 1u) != 0u;
}

// A class value a newer (or, for 3 without PL_HIRES_USB, a Hi-res-capable)
// firmware may have written. Not valid here and not nonsense either: it must
// never be rewritten or acted on.
static inline bool pl_uc_class_unknown(uint8_t c) {
    return c >= PL_UC_CLASS_UNKNOWN_MIN && !pl_uc_class_valid(c);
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
    PL_UC_REC_INVALID, // present but corrupt: bad CRC, truncated, or bad fields
    PL_UC_REC_FOREIGN, // a layout this build does not know (newer version or longer): never rewritten
} pl_uc_rec_kind_t;

// Classify the raw PL:S:12 read. `len` is the stored length as reported by a
// read into a buffer larger than the record (so a longer record shows as
// len > rec_size), `version` the first byte, `crc_ok` the CRC check over the
// first rec_size - 2 bytes (ignored when not meaningful). A newer version or a
// longer record belongs to newer firmware: FOREIGN, kept intact. Only a v1
// record of the right length with a bad CRC, a truncated one, or an older/zero
// version is corruption (INVALID, rewritten).
static inline pl_uc_rec_kind_t pl_uc_classify(int len, uint8_t version, bool crc_ok, int rec_size, uint8_t cur_version) {
    if (len <= 0) {
        return PL_UC_REC_ABSENT;
    }
    if (len > rec_size || version > cur_version) {
        return PL_UC_REC_FOREIGN;
    }
    if (len == rec_size && version == cur_version && crc_ok) {
        return PL_UC_REC_VALID;
    }
    return PL_UC_REC_INVALID;
}

// A CRC-good record whose committed or trial holds a class this build does not
// know (and whose other fields are sane): written by newer firmware, then this
// image was flashed over it (a downgrade).
static inline bool pl_uc_state_foreign_class(const pl_uc_state_t *s) {
    bool c_ok = pl_uc_class_valid(s->committed) || pl_uc_class_unknown(s->committed);
    bool t_ok = s->trial == 0 || pl_uc_class_valid(s->trial) || pl_uc_class_unknown(s->trial);
    bool any_unknown = pl_uc_class_unknown(s->committed) || pl_uc_class_unknown(s->trial);
    return any_unknown && c_ok && t_ok && s->trial_attempts <= PL_UC_MAX_ATTEMPTS && s->last_result <= PL_UC_RESULT_REVERTED;
}

typedef struct {
    uint8_t use_class;     // the class this boot enumerates as
    pl_uc_state_t next;    // the state after this boot's decision
    bool write;            // next differs from what is stored: write it
    bool trial_boot;       // this boot is a trial: a commit is still owed
} pl_uc_boot_t;

// Boot decision (design sec 4.2 step 3 and sec 5). `store_existing` = the
// store shows a prior install (any PL:M/PL:D/PL:P record or PL:S:0..11).
// `default_class` is PL_USB_UAC_DEFAULT, used for a virgin store only (UAC1 or
// UAC2: a virgin store never starts in Hi-res).
//
// - Absent or invalid record: an existing install is pinned to UAC2 (a corrupt
//   record never moves a working install to a new class); a virgin store gets
//   the build default.
// - Valid but holding a class value from newer firmware (3..255): see
//   pl_uc_state_foreign_class; run a known class, never write.
// - Valid, no trial: obey `committed`.
// - Valid, trial pending: below PL_UC_MAX_ATTEMPTS count the attempt and use the
//   trial class; at the limit clear the trial, record "reverted", use committed.
static inline pl_uc_boot_t pl_uc_boot_decide(pl_uc_rec_kind_t kind, const pl_uc_state_t *stored, bool store_existing,
                                             uint8_t default_class) {
    pl_uc_boot_t out = {0};
    if (kind == PL_UC_REC_FOREIGN) {
        // Newer firmware wrote this: leave it alone and run the safe class.
        out.use_class = PL_UC_CLASS_UAC2;
        out.next = (pl_uc_state_t){.committed = PL_UC_CLASS_UAC2};
        return out;
    }
    if (kind == PL_UC_REC_VALID && stored != 0 && pl_uc_state_foreign_class(stored)) {
        // Unknown class value: never rewritten (the newer firmware's intent stays
        // on flash). An unknown committed class runs the safe UAC2; a known
        // committed class with an unknown trial pending keeps running committed.
        uint8_t c = pl_uc_class_valid(stored->committed) ? stored->committed : PL_UC_CLASS_UAC2;
        out.use_class = c;
        out.next = (pl_uc_state_t){.committed = c};
        return out;
    }
    if (kind != PL_UC_REC_VALID || stored == 0 || !pl_uc_state_valid(stored)) {
        uint8_t c = store_existing ? PL_UC_CLASS_UAC2 : (pl_uc_class_valid(default_class) && default_class != PL_UC_CLASS_HIRES ? default_class : PL_UC_CLASS_UAC2);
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
        out.next.last_trial = stored->trial;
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

// --- Crash-revert of a committed Hi-res class (bead pico-link-f1rf.10, design
// 2026-12-15-ldac-96khz sec 4) ---
//
// A committed class 3 that panics/hardfaults/trips the watchdog soon after boot
// must not leave the user in a crash loop. boot_health.c keeps a small RAM
// record across watchdog resets (never across a power cycle: its magic is then
// garbage and the record reads as invalid, so a power cycle never counts). The
// panic record itself carries no uptime and is read after the class decision,
// so this record supplies it. Rule: the previous boot ran class 3, ended with a
// panic record pending, and lived under PL_UC_CRASH_EARLY_S -> one early crash;
// PL_UC_CRASH_LIMIT in a row revert committed to UAC2. Anything else (clean
// reboot, trial reboot, update, a crash after the threshold, an unreadable
// record) resets the streak to 0.
#define PL_UC_CRASH_EARLY_S 60u
#define PL_UC_CRASH_LIMIT 2u

typedef struct {
    bool valid;           // the RAM record's magic/check held (not a power cycle)
    uint8_t class_run;    // class the previous boot enumerated as, 0 = not yet known
    uint8_t early_crashes; // streak up to and including the previous boot's start
    uint32_t uptime_s;    // last uptime the previous boot recorded, whole seconds
} pl_uc_prev_boot_t;

typedef struct {
    uint8_t early_crashes; // streak after this boot's evaluation
    bool revert;           // the streak reached the limit
} pl_uc_crash_t;

static inline pl_uc_crash_t pl_uc_crash_eval(const pl_uc_prev_boot_t *prev, bool panic_pending) {
    pl_uc_crash_t out = {0};
    if (prev != 0 && prev->valid && panic_pending && prev->class_run == PL_UC_CLASS_HIRES && prev->uptime_s < PL_UC_CRASH_EARLY_S) {
        unsigned n = (unsigned)prev->early_crashes + 1u;
        out.early_crashes = (uint8_t)(n > 255u ? 255u : n);
        out.revert = out.early_crashes >= PL_UC_CRASH_LIMIT;
    }
    return out;
}

// pl_uc_boot_decide plus the crash rule: with `crash_revert` and a valid record
// holding committed = Hi-res and no trial pending, revert to UAC2 -- committed
// becomes UAC2, last_result REVERTED, last_trial 3 (the revert notice names the
// failed class). A pending trial is left to the trial machine (it has its own
// attempt count).
static inline pl_uc_boot_t pl_uc_boot_decide_crash(pl_uc_rec_kind_t kind, const pl_uc_state_t *stored, bool store_existing,
                                                   uint8_t default_class, bool crash_revert) {
    if (crash_revert && kind == PL_UC_REC_VALID && stored != 0 && pl_uc_state_valid(stored) &&
        stored->committed == PL_UC_CLASS_HIRES && stored->trial == 0) {
        pl_uc_boot_t out = {0};
        out.use_class = PL_UC_CLASS_UAC2;
        out.next = *stored;
        out.next.committed = PL_UC_CLASS_UAC2;
        out.next.trial_attempts = 0;
        out.next.last_result = PL_UC_RESULT_REVERTED;
        out.next.last_trial = PL_UC_CLASS_HIRES;
        out.write = true;
        return out;
    }
    return pl_uc_boot_decide(kind, stored, store_existing, default_class);
}

// The record write the decision asked for did not land (store_tag != 0: bank
// full or write failed). A trial boot whose attempt could not be counted must
// not run: with nothing recorded a crash loop would repeat "attempt 1" forever.
// Fall back to the committed class with no trial this boot; RAM mirrors what is
// still on flash so a later flush cannot invent state. Other writes (the
// migration pin, a clean-up, a revert record) need no fallback: the class
// chosen is already the committed/safe one and the next boot decides again.
static inline void pl_uc_boot_write_failed(pl_uc_boot_t *b, const pl_uc_state_t *stored, bool stored_valid) {
    if (b->trial_boot && stored_valid) {
        b->use_class = stored->committed;
        b->next = *stored;
        b->trial_boot = false;
    }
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
    s->last_trial = 0;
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
    s->last_trial = 0;
    return true;
}

// GET_INFO v6's four class bytes (bead pico-link-53wk.3), in wire order
// {active, committed, trial, last_result}. `active` is the class this boot
// enumerated as. Returns true when the reply carries a one-shot result, so
// the caller owes a pl_uc_ack_result() from thread context afterwards.
static inline bool pl_uc_info_fields(const pl_uc_state_t *s, uint8_t active, uint8_t out[4]) {
    out[0] = active;
    out[1] = s->committed;
    out[2] = s->trial;
    out[3] = s->last_result;
    return s->last_result != PL_UC_RESULT_NONE;
}

// A GET_INFO reply carries the one-shot result only when the host's clamped
// reply covers last_result. `result_end` is offsetof(last_result) + 1, NOT
// sizeof(info): later appends must not raise the threshold. A shorter wLength
// read must not consume the latch.
static inline bool pl_uc_info_reply_carries_result(uint16_t reply_len, uint16_t result_end) {
    return reply_len >= result_end;
}

// --- SET_USB_CLASS over BLE (beads pico-link-l838.11, l838.16) ---
//
// Op 27 is allowed over BLE (a dongle plugged into a console is switched from
// the phone). The one guard is a rate limit: a bonded phone must not be able to
// reboot-loop the dongle, so a BLE-originated switch is refused (status 5
// REFUSED, no reboot) when the dongle booted less than PL_UC_BLE_MIN_UPTIME_MS
// ago. Every accepted switch reboots, so alternating requests are at least this
// far apart.
//
// Deliberately NOT guarded (Andreas 2026-12-16, l838.16): an active A2DP/USB
// stream. The user asked for the switch and expects the sound to cut while the
// dongle re-enumerates. A pending trial / trial boot is not guarded either: the
// uptime limit already bounds the loop rate, and refusing on it was a dead end
// (a trial boot with no USB host never commits or reverts, so the phone could
// never switch again). A new request during a trial replaces it, and asking for
// the committed class cancels it (pl_uc_request_switch).
// The commit itself is board-side (usb_class.c): the USB host's audio-class
// request commits the trial, so a BLE-only phone session need not stay up.
// USB-originated switches are unaffected (the host is present to confirm).
#define PL_UC_BLE_MIN_UPTIME_MS 60000u

typedef enum {
    PL_UC_BLE_OK = 0,
    PL_UC_BLE_REFUSE_UPTIME = 2,
} pl_uc_ble_refusal_t;

static inline pl_uc_ble_refusal_t pl_uc_ble_switch_refusal(uint32_t uptime_ms) {
    return uptime_ms < PL_UC_BLE_MIN_UPTIME_MS ? PL_UC_BLE_REFUSE_UPTIME : PL_UC_BLE_OK;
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
// since the first SOF) without an audio-class request. In the firmware the
// SOF counter is armed in tud_mount_cb, so a host with SOFs seen has mounted
// and the never-mounted branch is effectively dead; it is kept only so the
// function stays correct if the SOF source changes. With no SOFs (charger,
// no host) the timer never runs. Wrap-safe.
static inline bool pl_uc_trial_timed_out(const pl_uc_timer_t *t) {
    if (!t->trial_boot || t->committed || !t->sof_seen) {
        return false;
    }
    uint32_t start = t->mounted ? t->mount_ms : t->first_sof_ms;
    return (uint32_t)(t->now_ms - start) >= PL_UC_FAIL_TIMEOUT_MS;
}

#endif // PICO_LINK_USB_CLASS_LOGIC_H
