// Pico Link firmware -- the USB audio configuration trial/commit/revert state
// machine (bead pico-link-53wk.2, design .planning/design/2026-12-15-uac-runtime-switch.md
// sec 4 and 5; generalised to (class, 96 kHz) by bead pico-link-f1rf.16.8, design
// .planning/design/2026-12-17-hires-as-setting.md sec 4 and 5). Header-only and
// free of pico-sdk/TinyUSB so it is host-tested (firmware/tests/test_usb_class_logic.c).
// persist.c owns the PL:S:12 and PL:S:15 records and calls these; usb_class.c owns
// the fail timer and the commit latch.
//
// Two independent axes: the class (1 = UAC1 / Compatible, 2 = UAC2 / Standard;
// pl_uac_mode_t values) and the 96 kHz toggle (0/1; compiled in only with
// PL_HIRES_USB). A class value this image does not accept (3 and 4..255) is
// "unknown = no change" everywhere -- op 27, backup key 9 restore, and the
// PL:S:12 record at boot, which is never rewritten -- with ONE exception: 3 is
// the v0.19/v0.20 Hi-res class, migrated once to class 2 + toggle ON (sec 5.1,
// pl_uc_migrate_legacy, PL_HIRES_USB images only).
//
// Records. PL:S:12 (layout unchanged since v1, so v0.19/v0.20 read it as before):
// committed class, trial class (0 = no trial), attempts, last result. PL:S:15
// (new): [version 1, on, pending]. `on` is the committed toggle; `pending` is the
// rider of a trial: 0 none, 1 the trial wants OFF, 2 wants ON. A trial is pending
// iff PL:S:12.trial != 0; the candidate configuration is
// (trial, pending ? pending - 1 : on). A toggle-only trial stores
// trial == committed plus a rider; an older image drops trial == committed as
// "never created" and ignores PL:S:15, so a downgrade is free.
//
// WRITE ORDER, always PL:S:15 before PL:S:12 (persist.c): a power cut between the
// two leaves PL:S:12 still showing the trial, so the next boot repeats an
// already-applied step. The reverse order could leave an orphan rider that
// silently loses a commit. Residual (documented, accepted): a cut after the
// PL:S:15 write of a commit that changed BOTH axes, followed by a trial that then
// reverts, leaves the toggle at its new value with the old class.
#ifndef PICO_LINK_USB_CLASS_LOGIC_H
#define PICO_LINK_USB_CLASS_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#define PL_UC_CLASS_UAC1 1u
#define PL_UC_CLASS_UAC2 2u
// v0.19/v0.20 Hi-res class value. Not a class any more: read by migration only.
#define PL_UC_CLASS_LEGACY_HIRES 3u
#define PL_UC_CLASS_UNKNOWN_MIN 3u

// Bead pico-link-f1rf.4 / f1rf.16: the 96 kHz USB toggle. OFF: the toggle is never
// offered, PL:S:15 is never read or written, op 32 is UNKNOWN_OP, and this header,
// the descriptors and the TinyUSB buffers are exactly the 48 kHz-only ones.
#ifndef PL_HIRES_USB
#define PL_HIRES_USB 0
#endif

// GET_INFO usb_modes_supported: bit N set = this image accepts class value N.
#define PL_UC_MODES_SUPPORTED ((1u << PL_UC_CLASS_UAC1) | (1u << PL_UC_CLASS_UAC2))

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
    // RAM only, NEVER stored (the PL:S:12 record layout is unchanged, so an older
    // firmware reads it as before): the class whose trial last reverted, 0 =
    // unknown. Set by the boot that reverts, cleared with the one-shot result, so
    // it names the failed mode only until a power cycle (bead pico-link-f1rf.6).
    // When only the 96 kHz axis reverted it carries the committed class.
    uint8_t last_trial;
    // RAM only: the last revert's candidate differed from committed in the 96 kHz
    // axis (GET_INFO usb_hires bit 4). Cleared with the one-shot result.
    bool last_hi;
} pl_uc_state_t;

// The PL:S:15 payload (persist.c adds the version byte and CRC).
#define PL_UH_PENDING_NONE 0u
#define PL_UH_PENDING_OFF 1u
#define PL_UH_PENDING_ON 2u
typedef struct {
    uint8_t on;      // committed toggle, 0 or 1
    uint8_t pending; // PL_UH_PENDING_*
} pl_uh_state_t;

// One USB configuration: what the host sees at enumeration.
typedef struct {
    uint8_t cls;
    bool hi;
} pl_uc_cfg_t;

static inline bool pl_uc_cfg_eq(pl_uc_cfg_t a, pl_uc_cfg_t b) {
    return a.cls == b.cls && a.hi == b.hi;
}

// A class this image accepts: exactly the bits of PL_UC_MODES_SUPPORTED.
static inline bool pl_uc_class_valid(uint8_t c) {
    return c >= 1u && c <= 7u && ((PL_UC_MODES_SUPPORTED >> c) & 1u) != 0u;
}

// A class value a newer (or older, Hi-res) firmware may have written. Not valid
// here and not nonsense either: it must never be rewritten or acted on.
static inline bool pl_uc_class_unknown(uint8_t c) {
    return c >= PL_UC_CLASS_UNKNOWN_MIN && !pl_uc_class_valid(c);
}

// A record that passed its CRC can still hold nonsense: all of these must hold
// or the record is treated as invalid.
static inline bool pl_uc_state_valid(const pl_uc_state_t *s) {
    return pl_uc_class_valid(s->committed) && (s->trial == 0 || pl_uc_class_valid(s->trial)) &&
           s->trial_attempts <= PL_UC_MAX_ATTEMPTS && s->last_result <= PL_UC_RESULT_REVERTED;
}

static inline bool pl_uh_state_valid(const pl_uh_state_t *s) {
    return s->on <= 1u && s->pending <= PL_UH_PENDING_ON;
}

typedef enum {
    PL_UC_REC_ABSENT,  // no PL:S:12 tag
    PL_UC_REC_VALID,   // CRC, version and fields all good
    PL_UC_REC_INVALID, // present but corrupt: bad CRC, truncated, or bad fields
    PL_UC_REC_FOREIGN, // a layout this build does not know (newer version or longer): never rewritten
} pl_uc_rec_kind_t;

// Classify the raw PL:S:12 / PL:S:15 read. `len` is the stored length as reported
// by a read into a buffer larger than the record (so a longer record shows as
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

// The committed configuration and the candidate (what a trial boot enumerates as).
static inline pl_uc_cfg_t pl_uc_committed_cfg(const pl_uc_state_t *s, const pl_uh_state_t *h) {
    return (pl_uc_cfg_t){.cls = s->committed, .hi = h->on != 0u};
}

static inline pl_uc_cfg_t pl_uc_candidate_cfg(const pl_uc_state_t *s, const pl_uh_state_t *h) {
    if (s->trial == 0) {
        return pl_uc_committed_cfg(s, h);
    }
    return (pl_uc_cfg_t){.cls = s->trial, .hi = h->pending != PL_UH_PENDING_NONE ? h->pending == PL_UH_PENDING_ON : h->on != 0u};
}

#if PL_HIRES_USB
// --- Migration of the v0.19/v0.20 Hi-res class (design sec 5.1) ---
static inline bool pl_uc_legacy_class_ok(uint8_t c) {
    return pl_uc_class_valid(c) || c == PL_UC_CLASS_LEGACY_HIRES;
}

// A PL:S:12 that is sane once 3 is allowed and actually holds a 3.
static inline bool pl_uc_state_needs_migration(const pl_uc_state_t *s) {
    return pl_uc_legacy_class_ok(s->committed) && (s->trial == 0 || pl_uc_legacy_class_ok(s->trial)) &&
           s->trial_attempts <= PL_UC_MAX_ATTEMPTS && s->last_result <= PL_UC_RESULT_REVERTED &&
           (s->committed == PL_UC_CLASS_LEGACY_HIRES || s->trial == PL_UC_CLASS_LEGACY_HIRES);
}

// A pure function of the stored PL:S:12 (and the stored toggle), so a power cut
// before the PL:S:12 write simply reruns it. Attempts and last_result carry.
//   committed 3, no trial        -> committed 2, on 1
//   committed 3, trial 1 or 2    -> committed 2, on 1, trial kept, rider OFF
//   committed 3, trial 3         -> as committed 3 (such a record is never created)
//   committed 1/2, trial 3       -> trial 2, rider ON (dropped later if equal to committed)
static inline void pl_uc_migrate_legacy(pl_uc_state_t *s, pl_uh_state_t *h) {
    if (s->committed == PL_UC_CLASS_LEGACY_HIRES) {
        s->committed = PL_UC_CLASS_UAC2;
        h->on = 1u;
        if (s->trial == PL_UC_CLASS_LEGACY_HIRES || s->trial == 0) {
            s->trial = 0;
            s->trial_attempts = 0;
            h->pending = PL_UH_PENDING_NONE;
        } else {
            h->pending = PL_UH_PENDING_OFF;
        }
    } else {
        s->trial = PL_UC_CLASS_UAC2;
        h->pending = PL_UH_PENDING_ON;
    }
}
#endif

typedef struct {
    uint8_t use_class;       // the class this boot enumerates as
    bool use_hi;             // the 96 kHz toggle this boot enumerates with
    pl_uc_state_t next;      // the PL:S:12 state after this boot's decision
    pl_uh_state_t next15;    // the PL:S:15 state after this boot's decision
    pl_uc_state_t base;      // the state before this boot's attempt was counted
    pl_uh_state_t base15;
    bool write12;            // next differs from what is stored: write it (AFTER write15)
    bool write15;
    bool trial_boot;         // this boot is a trial: a commit is still owed
} pl_uc_boot_t;

static inline void pl_uc_boot_finish(pl_uc_boot_t *out, pl_uc_cfg_t use, const pl_uc_state_t *s, const pl_uh_state_t *h) {
    out->use_class = use.cls;
    out->use_hi = use.hi;
    out->next = *s;
    out->next15 = *h;
    out->base = *s;
    out->base15 = *h;
}

// Boot decision (design sec 4.2 and 5). `store_existing` = the store shows a
// prior install (any PL:M/PL:D/PL:P record or PL:S:0..11). `default_class` is
// PL_USB_UAC_DEFAULT, used for a virgin store only (UAC1 or UAC2).
// `crash_revert`: boot_health saw PL_UC_CRASH_LIMIT early crashes with 96 kHz
// offered (design sec 5.2).
//
// - PL:S:15 absent/foreign: toggle off. Invalid: toggle off and the record is
//   repaired. Foreign (and every record in an image without PL_HIRES_USB): never
//   written.
// - PL:S:12 absent or invalid: an existing install is pinned to UAC2 (a corrupt
//   record never moves a working install to a new class); a virgin store gets the
//   build default. The toggle is kept.
// - Valid but holding a class value from other firmware (3..255, after migration
//   took the v0.20 3): see pl_uc_state_foreign_class; run a known class, never write.
// - Valid, no trial: obey committed (+ toggle). An orphan rider is dropped.
//   With `crash_revert` and the toggle on: toggle off, class kept, REVERTED.
// - Valid, trial pending: candidate == committed -> dropped without an attempt;
//   below PL_UC_MAX_ATTEMPTS count the attempt and use the candidate; at the limit
//   clear trial and rider, record "reverted", use committed.
static inline pl_uc_boot_t pl_uc_boot_decide(pl_uc_rec_kind_t kind12, const pl_uc_state_t *stored12, pl_uc_rec_kind_t kind15,
                                             const pl_uh_state_t *stored15, bool store_existing, uint8_t default_class,
                                             bool crash_revert) {
    pl_uc_boot_t out = {0};
    // The effective stored toggle.
    pl_uh_state_t h = {0};
    bool h_locked = true; // never written
    bool h_repair = false;
#if PL_HIRES_USB
    h_locked = kind15 == PL_UC_REC_FOREIGN;
    if (kind15 == PL_UC_REC_VALID && stored15 != 0 && pl_uh_state_valid(stored15)) {
        h = *stored15;
    } else if (kind15 == PL_UC_REC_INVALID || kind15 == PL_UC_REC_VALID) {
        h_repair = true; // corrupt (or nonsense fields): toggle off, rewritten
    }
#else
    (void)kind15;
    (void)stored15;
#endif
    if (kind12 == PL_UC_REC_FOREIGN) {
        // Newer firmware wrote this: leave it alone and run the safe class.
        pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
        pl_uh_state_t z = {0};
        pl_uc_boot_finish(&out, (pl_uc_cfg_t){PL_UC_CLASS_UAC2, false}, &s, &z);
        return out;
    }
    pl_uc_state_t s = {0};
    bool w12 = false;
    bool w15 = false;
    bool have_state = false;
    if (kind12 == PL_UC_REC_VALID && stored12 != 0) {
        s = *stored12;
#if PL_HIRES_USB
        if (!h_locked && pl_uc_state_needs_migration(&s)) {
            pl_uc_migrate_legacy(&s, &h);
            w12 = true;
            w15 = true;
        }
#endif
        if (pl_uc_state_foreign_class(&s)) {
            // Unknown class value: never rewritten (the other firmware's intent
            // stays on flash). An unknown committed class runs the safe UAC2; a
            // known committed class with an unknown trial pending keeps running
            // committed. The toggle is not applied.
            uint8_t c = pl_uc_class_valid(s.committed) ? s.committed : PL_UC_CLASS_UAC2;
            pl_uc_state_t n = {.committed = c};
            pl_uh_state_t z = {0};
            pl_uc_boot_finish(&out, (pl_uc_cfg_t){c, false}, &n, &z);
            return out;
        }
        have_state = pl_uc_state_valid(&s);
    }
    if (!have_state) {
        uint8_t c = store_existing ? PL_UC_CLASS_UAC2 : (pl_uc_class_valid(default_class) ? default_class : PL_UC_CLASS_UAC2);
        s = (pl_uc_state_t){.committed = c};
        if (h.pending != PL_UH_PENDING_NONE) {
            h.pending = PL_UH_PENDING_NONE; // an orphan rider
            w15 = true;
        }
        pl_uc_boot_finish(&out, (pl_uc_cfg_t){c, h.on != 0u}, &s, &h);
        out.write12 = true;
        out.write15 = (w15 || h_repair) && !h_locked;
        return out;
    }
    if (crash_revert && s.trial == 0 && h.on != 0u && !h_locked) {
        // The previous boots crashed early with 96 kHz offered: toggle off, class
        // kept. A pending trial is left to the trial machine (its own counter).
        h.on = 0;
        h.pending = PL_UH_PENDING_NONE;
        s.trial_attempts = 0;
        s.last_result = PL_UC_RESULT_REVERTED;
        s.last_trial = s.committed;
        s.last_hi = true;
        pl_uc_boot_finish(&out, (pl_uc_cfg_t){s.committed, false}, &s, &h);
        out.write12 = true;
        out.write15 = true;
        return out;
    }
    const pl_uc_cfg_t com = pl_uc_committed_cfg(&s, &h);
    if (s.trial == 0) {
        if (h.pending != PL_UH_PENDING_NONE) {
            h.pending = PL_UH_PENDING_NONE; // orphan rider
            w15 = true;
        }
        pl_uc_boot_finish(&out, com, &s, &h);
        out.write12 = w12;
        out.write15 = (w15 || h_repair) && !h_locked;
        return out;
    }
    const pl_uc_cfg_t cand = pl_uc_candidate_cfg(&s, &h);
    if (pl_uc_cfg_eq(cand, com)) {
        // Never created by a request (or already applied by the PL:S:15 write of an
        // interrupted commit); drop it without spending an attempt.
        s.trial = 0;
        s.trial_attempts = 0;
        if (h.pending != PL_UH_PENDING_NONE) {
            h.pending = PL_UH_PENDING_NONE;
            w15 = true;
        }
        pl_uc_boot_finish(&out, com, &s, &h);
        out.write12 = true;
        out.write15 = (w15 || h_repair) && !h_locked;
        return out;
    }
    if (s.trial_attempts >= PL_UC_MAX_ATTEMPTS) {
        s.trial = 0;
        s.trial_attempts = 0;
        s.last_result = PL_UC_RESULT_REVERTED;
        s.last_trial = cand.cls != com.cls ? cand.cls : com.cls;
        s.last_hi = cand.hi != com.hi;
        if (h.pending != PL_UH_PENDING_NONE) {
            h.pending = PL_UH_PENDING_NONE;
            w15 = true;
        }
        pl_uc_boot_finish(&out, com, &s, &h);
        out.write12 = true;
        out.write15 = (w15 || h_repair) && !h_locked;
        return out;
    }
    pl_uc_boot_finish(&out, cand, &s, &h); // base = before the attempt is counted
    out.next.trial_attempts = (uint8_t)(s.trial_attempts + 1u);
    out.write12 = true;
    out.write15 = (w15 || h_repair) && !h_locked;
    out.trial_boot = true;
    return out;
}

// --- Crash-revert of the committed 96 kHz toggle (beads pico-link-f1rf.10, f1rf.16.8,
// design 2026-12-17-hires-as-setting sec 5.2) ---
//
// A toggle that is on and panics/hardfaults/trips the watchdog soon after boot
// must not leave the user in a crash loop. boot_health.c keeps a small RAM
// record across watchdog resets (never across a power cycle: its magic is then
// garbage and the record reads as invalid, so a power cycle never counts). The
// panic record itself carries no uptime and is read after the class decision,
// so this record supplies it. Rule: the previous boot ran with 96 kHz offered,
// ended with a panic record pending, and lived under PL_UC_CRASH_EARLY_S -> one
// early crash; PL_UC_CRASH_LIMIT in a row turn the toggle off and keep the class.
// Anything else (clean reboot, trial reboot, update, a crash after the threshold,
// an unreadable record) resets the streak to 0.
#define PL_UC_CRASH_EARLY_S 60u
#define PL_UC_CRASH_LIMIT 2u

// boot_health's class_run byte: the class in the low bits, bit 7 = 96 kHz offered.
// A v0.19/v0.20 RAM record that says 3 (Hi-res) reads as "96 kHz offered" too.
#define PL_UC_RUN_HIRES_BIT 0x80u
static inline uint8_t pl_uc_run_byte(uint8_t cls, bool hi_offered) {
    return (uint8_t)(cls | (hi_offered ? PL_UC_RUN_HIRES_BIT : 0u));
}
static inline bool pl_uc_run_hires_offered(uint8_t class_run) {
    return (class_run & PL_UC_RUN_HIRES_BIT) != 0u || class_run == PL_UC_CLASS_LEGACY_HIRES;
}

typedef struct {
    bool valid;            // the RAM record's magic/check held (not a power cycle)
    uint8_t class_run;     // pl_uc_run_byte of the previous boot, 0 = not yet known
    uint8_t early_crashes; // streak up to and including the previous boot's start
    uint32_t uptime_s;     // last uptime the previous boot recorded, whole seconds
} pl_uc_prev_boot_t;

typedef struct {
    uint8_t early_crashes; // streak after this boot's evaluation
    bool revert;           // the streak reached the limit
} pl_uc_crash_t;

static inline pl_uc_crash_t pl_uc_crash_eval(const pl_uc_prev_boot_t *prev, bool panic_pending) {
    pl_uc_crash_t out = {0};
    if (prev != 0 && prev->valid && panic_pending && pl_uc_run_hires_offered(prev->class_run) && prev->uptime_s < PL_UC_CRASH_EARLY_S) {
        unsigned n = (unsigned)prev->early_crashes + 1u;
        out.early_crashes = (uint8_t)(n > 255u ? 255u : n);
        out.revert = out.early_crashes >= PL_UC_CRASH_LIMIT;
    }
    return out;
}

// The record write the decision asked for did not land (store_tag != 0: bank
// full or write failed). A trial boot whose attempt could not be counted must
// not run: with nothing recorded a crash loop would repeat "attempt 1" forever.
// Fall back to the committed configuration with no trial this boot; RAM mirrors
// the state before the attempt so a later flush cannot invent state. Other writes
// (the migration pin, a clean-up, a revert record) need no fallback: the
// configuration chosen is already the committed/safe one and the next boot
// decides again. Either record failing triggers the fallback.
static inline void pl_uc_boot_write_failed(pl_uc_boot_t *b) {
    if (b->trial_boot) {
        b->use_class = b->base.committed;
        b->use_hi = b->base15.on != 0u;
        b->next = b->base;
        b->next15 = b->base15;
        b->trial_boot = false;
    }
}

// The host's audio driver bound during a trial boot: the candidate becomes the
// committed configuration. Returns false (state untouched) when no trial is
// pending. The caller writes PL:S:15 (when `*h` changed) BEFORE PL:S:12.
static inline bool pl_uc_commit(pl_uc_state_t *s, pl_uh_state_t *h) {
    if (s->trial == 0 || !pl_uc_class_valid(s->trial)) {
        return false;
    }
    const pl_uc_cfg_t cand = pl_uc_candidate_cfg(s, h);
    h->on = cand.hi ? 1u : 0u;
    h->pending = PL_UH_PENDING_NONE;
    s->committed = cand.cls;
    s->trial = 0;
    s->trial_attempts = 0;
    s->last_result = PL_UC_RESULT_COMMITTED;
    s->last_trial = 0;
    s->last_hi = false;
    return true;
}

// A switch request (web op, Settings, or a restore from backup: all start a
// TRIAL, never a direct commit) for the configuration `want`. Returns true when
// the state changed and a reboot is needed; false when `want` is already the
// committed configuration with no trial pending. `want` equal to the committed
// configuration while a trial is pending cancels the trial.
static inline bool pl_uc_request_cfg(pl_uc_state_t *s, pl_uh_state_t *h, pl_uc_cfg_t want) {
    if (!pl_uc_class_valid(want.cls)) {
        return false;
    }
    if (want.hi && !PL_HIRES_USB) {
        return false;
    }
    if (pl_uc_cfg_eq(want, pl_uc_committed_cfg(s, h))) {
        if (s->trial == 0) {
            return false;
        }
        // Switching back while a trial is pending: cancel it.
        s->trial = 0;
        s->trial_attempts = 0;
        h->pending = PL_UH_PENDING_NONE;
        return true;
    }
    s->trial = want.cls;
    s->trial_attempts = 0;
    h->pending = want.hi == (h->on != 0u) ? PL_UH_PENDING_NONE : (want.hi ? PL_UH_PENDING_ON : PL_UH_PENDING_OFF);
    return true;
}

// Op 27 / the class picker: change the class, keep the candidate's toggle.
static inline bool pl_uc_request_switch(pl_uc_state_t *s, pl_uh_state_t *h, uint8_t cls) {
    pl_uc_cfg_t want = pl_uc_candidate_cfg(s, h);
    want.cls = cls;
    return pl_uc_request_cfg(s, h, want);
}

// Op 32 / the 96 kHz toggle: change the toggle, keep the candidate's class.
static inline bool pl_uc_request_hires(pl_uc_state_t *s, pl_uh_state_t *h, bool on) {
    pl_uc_cfg_t want = pl_uc_candidate_cfg(s, h);
    want.hi = on;
    return pl_uc_request_cfg(s, h, want);
}

// The web read the one-shot result: clear it. True if it was set.
static inline bool pl_uc_ack_result(pl_uc_state_t *s) {
    if (s->last_result == PL_UC_RESULT_NONE) {
        return false;
    }
    s->last_result = PL_UC_RESULT_NONE;
    s->last_trial = 0;
    s->last_hi = false;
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

// GET_INFO v12 usb_hires byte (bead pico-link-f1rf.16.8, design sec 5.3).
#define PL_UC_HIRES_SUPPORTED 0x01u  // this image was built with PL_HIRES_USB
#define PL_UC_HIRES_ON 0x02u         // the committed toggle
#define PL_UC_HIRES_OFFERED 0x04u    // this boot enumerates with 96 kHz offered
#define PL_UC_HIRES_PENDING 0x08u    // a toggle change rides the pending trial
#define PL_UC_HIRES_LAST_REVERT 0x10u // the last revert's candidate differed in the 96 kHz axis

static inline uint8_t pl_uc_hires_info_byte(const pl_uc_state_t *s, const pl_uh_state_t *h, bool offered) {
    uint8_t v = 0;
    if (PL_HIRES_USB) {
        v |= PL_UC_HIRES_SUPPORTED;
        v |= h->on != 0u ? PL_UC_HIRES_ON : 0u;
        v |= offered ? PL_UC_HIRES_OFFERED : 0u;
        v |= (h->pending != PL_UH_PENDING_NONE && s->trial != 0) ? PL_UC_HIRES_PENDING : 0u;
        v |= (s->last_result == PL_UC_RESULT_REVERTED && s->last_hi) ? PL_UC_HIRES_LAST_REVERT : 0u;
    }
    return v;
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
// Op 27 and op 32 (SET_USB_HIRES) are allowed over BLE (a dongle plugged into a console is switched from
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
