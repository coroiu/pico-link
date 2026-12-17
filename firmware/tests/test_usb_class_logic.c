// Host test for src/usb_class_logic.h (bead pico-link-53wk.2).
// Build + run, once per image flavour (bead pico-link-f1rf.4):
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_usb_class_logic.c \
//      -o /tmp/test_usb_class_logic && /tmp/test_usb_class_logic            # PL_HIRES_USB=0 (opt-out build)
//   cc -std=c11 -Wall -Wextra -DPL_HIRES_USB=1 -I firmware/src firmware/tests/test_usb_class_logic.c \
//      -o /tmp/test_usb_class_logic_hires && /tmp/test_usb_class_logic_hires  # Hi-res class built in (shipped default since v0.19.0)
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "usb_class_logic.h"

// A class value this flavour does not know: 3 and 4 are both unknown now (3 only
// migrates, see test_legacy_migration).
#define FUTURE_CLASS 4u

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

// A tiny "flash": the PL:S:12 and PL:S:15 records, applied the way persist.c
// applies a boot: PL:S:15 first, then PL:S:12. `limited` simulates a power cut:
// `budget` writes succeed, every later one is lost.
typedef struct {
    bool present;
    pl_uc_rec_kind_t kind; // VALID unless the test corrupts it
    pl_uc_state_t rec;
    bool present15;
    pl_uc_rec_kind_t kind15;
    pl_uh_state_t h;
    bool existing;         // store shows a prior install
    int writes;
    int writes15;
    bool limited;          // simulate a power cut: only `budget` more writes land
    int budget;
} flash_t;

// Flash after a write sequence: 15 then 12, honouring a power cut.
static bool flash_may_write(flash_t *f) {
    if (f->limited) {
        if (f->budget <= 0) {
            return false;
        }
        f->budget--;
    }
    return true;
}

static void flash_apply(flash_t *f, const pl_uc_boot_t *b) {
    if (b->write15) {
        if (!flash_may_write(f)) {
            return; // cut before PL:S:15: PL:S:12 is not written either
        }
        f->present15 = true;
        f->kind15 = PL_UC_REC_VALID;
        f->h = b->next15;
        f->writes15++;
    }
    if (b->write12 && flash_may_write(f)) {
        f->present = true;
        f->kind = PL_UC_REC_VALID;
        f->rec = b->next;
        f->writes++;
    }
}

static pl_uc_boot_t boot_c(flash_t *f, uint8_t dflt, bool crash) {
    pl_uc_rec_kind_t k = !f->present ? PL_UC_REC_ABSENT : f->kind;
    pl_uc_rec_kind_t k15 = !f->present15 ? PL_UC_REC_ABSENT : f->kind15;
    pl_uc_boot_t b = pl_uc_boot_decide(k, &f->rec, k15, &f->h, f->existing, dflt, crash);
    flash_apply(f, &b);
    return b;
}

// Standalone PL:S:12 states with no toggle history (class-only requests keep it off).
static pl_uh_state_t hz;

static pl_uc_boot_t decide(pl_uc_rec_kind_t k, const pl_uc_state_t *s, bool existing, uint8_t dflt) {
    return pl_uc_boot_decide(k, s, PL_UC_REC_ABSENT, NULL, existing, dflt, false);
}

static pl_uc_boot_t boot(flash_t *f, uint8_t dflt) {
    return boot_c(f, dflt, false);
}

static void test_migration(void) {
    // Existing install, no record: pinned to UAC2 whatever the default is.
    for (uint8_t d = 0; d < 4; d++) {
        flash_t f = {.existing = true};
        pl_uc_boot_t b = boot(&f, d);
        CHECK(b.use_class == PL_UC_CLASS_UAC2 && b.write12 && !b.trial_boot);
        CHECK(f.rec.committed == PL_UC_CLASS_UAC2 && f.rec.trial == 0);
        // The pin is written once; the next boot reads it without a write.
        b = boot(&f, PL_UC_CLASS_UAC1);
        CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write12 && f.writes == 1);
    }
    // Virgin store: the build default (UAC2 today, UAC1 after the D8 flip).
    flash_t v2 = {0};
    CHECK(boot(&v2, PL_UC_CLASS_UAC2).use_class == PL_UC_CLASS_UAC2 && v2.rec.committed == PL_UC_CLASS_UAC2);
    flash_t v1 = {0};
    CHECK(boot(&v1, PL_UC_CLASS_UAC1).use_class == PL_UC_CLASS_UAC1 && v1.rec.committed == PL_UC_CLASS_UAC1);
    // Garbage default falls back to UAC2.
    flash_t vg = {0};
    CHECK(boot(&vg, 0).use_class == PL_UC_CLASS_UAC2);
    // The pin survives a later default flip.
    flash_t pin = {.existing = true};
    boot(&pin, PL_UC_CLASS_UAC2);
    CHECK(boot(&pin, PL_UC_CLASS_UAC1).use_class == PL_UC_CLASS_UAC2);
}

static void test_corrupt_record(void) {
    // A corrupt record never moves a working install: UAC2, and rewritten clean.
    flash_t f = {.present = true, .kind = PL_UC_REC_INVALID, .existing = true};
    f.rec = (pl_uc_state_t){.committed = PL_UC_CLASS_UAC1};
    pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC1);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && b.write12 && f.kind == PL_UC_REC_VALID);
    // Same bytes under VALID but with out-of-range fields are rejected too.
    pl_uc_state_t bad[] = {
        {.committed = 0}, {.committed = 1, .trial = 0, .trial_attempts = 0, .last_result = 9},
        {.committed = 1, .trial = 2, .trial_attempts = 3}, {.committed = 1, .last_result = 3},
    };
    for (unsigned i = 0; i < sizeof bad / sizeof bad[0]; i++) {
        CHECK(!pl_uc_state_valid(&bad[i]));
        pl_uc_boot_t r = decide(PL_UC_REC_VALID, &bad[i], true, PL_UC_CLASS_UAC1);
        CHECK(r.use_class == PL_UC_CLASS_UAC2 && r.write12 && r.next.trial == 0);
    }
    CHECK(decide(PL_UC_REC_VALID, NULL, true, PL_UC_CLASS_UAC1).use_class == PL_UC_CLASS_UAC2);
}

static void test_trial_commit(void) {
    flash_t f = {.existing = true};
    boot(&f, PL_UC_CLASS_UAC2); // pinned UAC2
    // Switch to UAC1 (web op / Settings / debug remote).
    CHECK(pl_uc_request_switch(&f.rec, &f.h, PL_UC_CLASS_UAC1));
    CHECK(f.rec.trial == PL_UC_CLASS_UAC1 && f.rec.trial_attempts == 0 && f.rec.committed == PL_UC_CLASS_UAC2);
    // Trial boot 1.
    pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && b.trial_boot && f.rec.trial_attempts == 1);
    // The host's audio driver binds: commit.
    CHECK(pl_uc_commit(&f.rec, &f.h));
    CHECK(f.rec.committed == PL_UC_CLASS_UAC1 && f.rec.trial == 0 && f.rec.trial_attempts == 0 &&
          f.rec.last_result == PL_UC_RESULT_COMMITTED);
    CHECK(!pl_uc_commit(&f.rec, &f.h)); // nothing left to commit
    // The next boot is a plain UAC1 boot.
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && !b.trial_boot && !b.write12);
    // The web reads the result once.
    CHECK(pl_uc_ack_result(&f.rec) && f.rec.last_result == PL_UC_RESULT_NONE && !pl_uc_ack_result(&f.rec));
}

static void test_trial_revert(void) {
    flash_t f = {.existing = true};
    boot(&f, PL_UC_CLASS_UAC2);
    pl_uc_request_switch(&f.rec, &f.h, PL_UC_CLASS_UAC1);
    // Two failed trial boots...
    pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && b.trial_boot && f.rec.trial_attempts == 1);
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && b.trial_boot && f.rec.trial_attempts == 2);
    // ...the third boot reverts, and says so once.
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.trial_boot && b.write12);
    CHECK(f.rec.committed == PL_UC_CLASS_UAC2 && f.rec.trial == 0 && f.rec.trial_attempts == 0 &&
          f.rec.last_result == PL_UC_RESULT_REVERTED);
    // And it stays reverted.
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write12);

    // UAC1 -> UAC2 reverts the same way (committed UAC1).
    flash_t g = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_UAC1}};
    pl_uc_request_switch(&g.rec, &g.h, PL_UC_CLASS_UAC2);
    boot(&g, 0);
    boot(&g, 0);
    b = boot(&g, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && g.rec.last_result == PL_UC_RESULT_REVERTED);
}

static void test_no_host(void) {
    // No SOFs (charger): the timer never runs, however long it waits.
    pl_uc_timer_t t = {.trial_boot = true, .sof_seen = false, .now_ms = 1000000};
    CHECK(!pl_uc_trial_timed_out(&t));
    t.mounted = true;
    CHECK(!pl_uc_trial_timed_out(&t));
    // Host present, mounted at 2000 ms: fires at 17000, not before.
    t = (pl_uc_timer_t){.trial_boot = true, .sof_seen = true, .mounted = true, .mount_ms = 2000, .first_sof_ms = 500};
    t.now_ms = 16999;
    CHECK(!pl_uc_trial_timed_out(&t));
    t.now_ms = 17000;
    CHECK(pl_uc_trial_timed_out(&t));
    // Never mounted: counted from the first SOF (effectively unreachable in the
    // firmware, where SOFs are armed in tud_mount_cb; kept correct regardless).
    t = (pl_uc_timer_t){.trial_boot = true, .sof_seen = true, .first_sof_ms = 500, .now_ms = 15499};
    CHECK(!pl_uc_trial_timed_out(&t));
    t.now_ms = 15500;
    CHECK(pl_uc_trial_timed_out(&t));
    // Committed or not a trial boot: never.
    t.committed = true;
    CHECK(!pl_uc_trial_timed_out(&t));
    t.committed = false;
    t.trial_boot = false;
    CHECK(!pl_uc_trial_timed_out(&t));
    // millis wrap.
    t = (pl_uc_timer_t){.trial_boot = true, .sof_seen = true, .mounted = true, .mount_ms = 0xFFFFFF00u, .now_ms = 15000u - 0x100u};
    CHECK(pl_uc_trial_timed_out(&t));
    t.now_ms = 14000u - 0x100u;
    CHECK(!pl_uc_trial_timed_out(&t));
}

static void test_no_host_burns_attempts(void) {
    // Documented behaviour (design sec 4.2 step 5): power-cycling a trial with no
    // host at all still spends attempts, and ends reverted -- a wasted attempt
    // costs nothing.
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_UAC2}};
    pl_uc_request_switch(&f.rec, &f.h, PL_UC_CLASS_UAC1);
    CHECK(boot(&f, 0).trial_boot);
    CHECK(boot(&f, 0).trial_boot);
    CHECK(boot(&f, 0).use_class == PL_UC_CLASS_UAC2);
}

static void test_switch_requests(void) {
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    CHECK(!pl_uc_request_switch(&s, &hz, PL_UC_CLASS_UAC2)); // already there
    CHECK(!pl_uc_request_switch(&s, &hz, 0));
    CHECK(!pl_uc_request_switch(&s, &hz, FUTURE_CLASS));
    CHECK(s.trial == 0);
    CHECK(pl_uc_request_switch(&s, &hz, PL_UC_CLASS_UAC1));
    s.trial_attempts = 1; // mid-trial
    // Asking for the committed class again cancels the trial (needs a reboot).
    CHECK(pl_uc_request_switch(&s, &hz, PL_UC_CLASS_UAC2) && s.trial == 0 && s.trial_attempts == 0);
    // A new request mid-trial restarts the attempts.
    pl_uc_request_switch(&s, &hz, PL_UC_CLASS_UAC1);
    s.trial_attempts = 2;
    CHECK(pl_uc_request_switch(&s, &hz, PL_UC_CLASS_UAC1) && s.trial_attempts == 0);
}

static void test_factory_reset(void) {
    // Deleting PL:S:12 (and the rest of the store) leaves a virgin store: the
    // build default again, even for a board that was on the other class.
    flash_t f = {.existing = true};
    boot(&f, PL_UC_CLASS_UAC2);
    pl_uc_request_switch(&f.rec, &f.h, PL_UC_CLASS_UAC1);
    boot(&f, PL_UC_CLASS_UAC2);
    pl_uc_commit(&f.rec, &f.h);
    f = (flash_t){0}; // wiped
    CHECK(boot(&f, PL_UC_CLASS_UAC1).use_class == PL_UC_CLASS_UAC1);
    f = (flash_t){0};
    CHECK(boot(&f, PL_UC_CLASS_UAC2).use_class == PL_UC_CLASS_UAC2);
}

static void test_restore_is_a_trial(void) {
    // Restore from backup carries a class: it enters through request_switch, so
    // the new host has to confirm it. Never a direct commit.
    flash_t f = {.existing = true};
    boot(&f, PL_UC_CLASS_UAC2);
    CHECK(pl_uc_request_switch(&f.rec, &f.h, PL_UC_CLASS_UAC1)); // backup said UAC1
    CHECK(f.rec.committed == PL_UC_CLASS_UAC2 && f.rec.trial == PL_UC_CLASS_UAC1);
    pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.trial_boot && b.use_class == PL_UC_CLASS_UAC1);
    // The new host never binds: two attempts, back on UAC2.
    boot(&f, PL_UC_CLASS_UAC2);
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && f.rec.last_result == PL_UC_RESULT_REVERTED);
    // A backup naming the class already committed changes nothing.
    CHECK(!pl_uc_request_switch(&f.rec, &f.h, PL_UC_CLASS_UAC2));
    // A backup from an old image has no key: caller passes nothing (class 0).
    CHECK(!pl_uc_request_switch(&f.rec, &f.h, 0));
}

static void test_trial_equal_committed(void) {
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = 1, .trial = 1, .trial_attempts = 1}};
    pl_uc_boot_t b = boot(&f, 2);
    CHECK(b.use_class == 1 && !b.trial_boot && b.write12 && f.rec.trial == 0 && f.rec.last_result == 0);
}

// A trial boot whose attempt write fails must not run the trial (crash-loop guard).
static void test_write_failed(void) {
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_UAC2}};
    pl_uc_request_switch(&f.rec, &f.h, PL_UC_CLASS_UAC1);
    pl_uc_state_t stored = f.rec;
    pl_uc_boot_t b = decide(PL_UC_REC_VALID, &stored, true, 0);
    CHECK(b.trial_boot && b.use_class == PL_UC_CLASS_UAC1 && b.write12 && b.next.trial_attempts == 1);
    pl_uc_boot_write_failed(&b);
    CHECK(!b.trial_boot && b.use_class == PL_UC_CLASS_UAC2);
    CHECK(b.next.trial == PL_UC_CLASS_UAC1 && b.next.trial_attempts == 0); // mirrors flash
    // Every boot with a dead store is the same safe boot: never trial, never UAC1.
    for (int i = 0; i < 5; i++) {
        b = decide(PL_UC_REC_VALID, &stored, true, 0);
        pl_uc_boot_write_failed(&b);
        CHECK(!b.trial_boot && b.use_class == PL_UC_CLASS_UAC2);
    }
    // Migration pin / revert write failing: class is already the safe one, unchanged.
    b = decide(PL_UC_REC_ABSENT, NULL, true, PL_UC_CLASS_UAC1);
    pl_uc_boot_write_failed(&b);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.trial_boot);
    stored.trial_attempts = PL_UC_MAX_ATTEMPTS;
    b = decide(PL_UC_REC_VALID, &stored, true, 0);
    pl_uc_boot_write_failed(&b);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.trial_boot);
}

static void test_classify(void) {
    const int N = 7;
    CHECK(pl_uc_classify(0, 0, false, N, 1) == PL_UC_REC_ABSENT);
    CHECK(pl_uc_classify(N, 1, true, N, 1) == PL_UC_REC_VALID);
    CHECK(pl_uc_classify(N, 1, false, N, 1) == PL_UC_REC_INVALID);  // CRC corruption
    CHECK(pl_uc_classify(N - 1, 1, true, N, 1) == PL_UC_REC_INVALID); // truncated
    CHECK(pl_uc_classify(N, 0, true, N, 1) == PL_UC_REC_INVALID);   // older/zero version
    CHECK(pl_uc_classify(N, 2, false, N, 1) == PL_UC_REC_FOREIGN);  // newer version
    CHECK(pl_uc_classify(N + 3, 1, false, N, 1) == PL_UC_REC_FOREIGN); // longer
    // Foreign: UAC2, nothing written, trial never started.
    pl_uc_boot_t b = decide(PL_UC_REC_FOREIGN, NULL, false, PL_UC_CLASS_UAC1);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write12 && !b.trial_boot);
}

// GET_INFO v6 fields: wire order, and only a carried result owes an ack.
static void test_info_fields(void) {
    uint8_t f[4];
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    CHECK(!pl_uc_info_fields(&s, PL_UC_CLASS_UAC2, f));
    CHECK(f[0] == 2 && f[1] == 2 && f[2] == 0 && f[3] == 0);
    // A trial of UAC1 in flight, running as UAC1.
    s.trial = PL_UC_CLASS_UAC1;
    s.trial_attempts = 1;
    CHECK(!pl_uc_info_fields(&s, PL_UC_CLASS_UAC1, f));
    CHECK(f[0] == 1 && f[1] == 2 && f[2] == 1 && f[3] == 0);
    // Committed: result is reported once, then the ack clears it.
    CHECK(pl_uc_commit(&s, &hz));
    CHECK(pl_uc_info_fields(&s, PL_UC_CLASS_UAC1, f));
    CHECK(f[0] == 1 && f[1] == 1 && f[2] == 0 && f[3] == PL_UC_RESULT_COMMITTED);
    CHECK(pl_uc_ack_result(&s));
    CHECK(!pl_uc_info_fields(&s, PL_UC_CLASS_UAC1, f) && f[3] == 0);
    CHECK(!pl_uc_ack_result(&s));
    // Reverted after two failed attempts: back on UAC2, result 2 reported once.
    pl_uc_state_t r = {.committed = PL_UC_CLASS_UAC2, .trial = PL_UC_CLASS_UAC1, .trial_attempts = PL_UC_MAX_ATTEMPTS};
    pl_uc_boot_t b = decide(PL_UC_REC_VALID, &r, true, 0);
    CHECK(pl_uc_info_fields(&b.next, b.use_class, f));
    CHECK(f[0] == 2 && f[1] == 2 && f[2] == 0 && f[3] == PL_UC_RESULT_REVERTED);
}

static void test_info_reply_length(void) {
    // result_end = offsetof(last_result) + 1 = 61: appends beyond it (v8 is 99 B)
    // must not change when the one-shot is consumed.
    CHECK(pl_uc_info_reply_carries_result(61, 61));
    CHECK(pl_uc_info_reply_carries_result(62, 61));
    CHECK(pl_uc_info_reply_carries_result(99, 61));
    CHECK(!pl_uc_info_reply_carries_result(60, 61));
    CHECK(!pl_uc_info_reply_carries_result(8, 61));
    CHECK(!pl_uc_info_reply_carries_result(0, 61));
}

// Forward compatibility (bead pico-link-f1rf.2): a class value from newer
// firmware (4) is "no change": run UAC2, never rewrite, never trial.
static void test_unknown_class(void) {
    CHECK(PL_UC_MODES_SUPPORTED == 0x06u);
    CHECK(!pl_uc_class_valid(3) && pl_uc_class_unknown(3) && !pl_uc_class_valid(FUTURE_CLASS) && pl_uc_class_unknown(FUTURE_CLASS) && pl_uc_class_unknown(255) && !pl_uc_class_unknown(2) && !pl_uc_class_unknown(0));
    // Downgrade: committed=3 -> UAC2, nothing written, any number of boots.
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = FUTURE_CLASS}, .existing = true};
    for (int i = 0; i < 4; i++) {
        pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC1);
        CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write12 && !b.trial_boot);
    }
    CHECK(f.writes == 0 && f.rec.committed == FUTURE_CLASS);
    // committed=3 with a pending trial of UAC1: still UAC2, no attempt spent.
    f.rec = (pl_uc_state_t){.committed = FUTURE_CLASS, .trial = PL_UC_CLASS_UAC1, .trial_attempts = 1};
    pl_uc_boot_t b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write12 && !b.trial_boot && f.writes == 0);
    // committed=UAC1, trial=3 pending: keeps the known committed class, never writes.
    f.rec = (pl_uc_state_t){.committed = PL_UC_CLASS_UAC1, .trial = FUTURE_CLASS, .trial_attempts = 0};
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && !b.write12 && !b.trial_boot && f.writes == 0);
    CHECK(f.rec.trial == FUTURE_CLASS);
    // Unknown class plus nonsense elsewhere is still corruption (pinned and rewritten).
    f.rec = (pl_uc_state_t){.committed = FUTURE_CLASS, .trial_attempts = PL_UC_MAX_ATTEMPTS + 1};
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && b.write12);
    // committed=0 is nonsense, not a future class.
    f = (flash_t){.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = 0}, .existing = true};
    b = boot(&f, 0);
    CHECK(b.write12 && f.rec.committed == PL_UC_CLASS_UAC2);
    // A switch request for an unknown class changes nothing.
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    CHECK(!pl_uc_request_switch(&s, &hz, FUTURE_CLASS) && !pl_uc_request_switch(&s, &hz, 255) && s.trial == 0);
}

// l838.11/l838.16: BLE op 27 guard is the uptime rate limit only; a phone
// alternating requests cannot reboot-loop.
static void test_ble_switch_guard(void) {
    uint32_t ok = PL_UC_BLE_MIN_UPTIME_MS;
    CHECK(pl_uc_ble_switch_refusal(ok) == PL_UC_BLE_OK);
    CHECK(pl_uc_ble_switch_refusal(ok - 1) == PL_UC_BLE_REFUSE_UPTIME);
    CHECK(pl_uc_ble_switch_refusal(0) == PL_UC_BLE_REFUSE_UPTIME);
    // Alternating requests with a trial left pending (no USB host to commit it):
    // a switch is accepted again once the uptime passes, never faster.
    pl_uc_state_t a = {.committed = PL_UC_CLASS_UAC2};
    uint32_t uptime = ok;
    int accepted = 0;
    for (int i = 0; i < 20; i++) {
        uint8_t cls = (i & 1) ? PL_UC_CLASS_UAC2 : PL_UC_CLASS_UAC1;
        if (pl_uc_ble_switch_refusal(uptime) == PL_UC_BLE_OK && pl_uc_request_switch(&a, &hz, cls)) {
            accepted++;
            uptime = 0; // reboot
        } else {
            uptime += 1000; // phone retries a second later
        }
    }
    CHECK(accepted == 1); // 20 s of retries after the reboot: all refused
    // Asking for the committed class during a pending trial cancels it.
    CHECK(a.trial == PL_UC_CLASS_UAC1 && pl_uc_request_switch(&a, &hz, PL_UC_CLASS_UAC2) && a.trial == 0);
}


#define S12(c, t, a) ((pl_uc_state_t){.committed = (c), .trial = (t), .trial_attempts = (a)})

static flash_t flash_with(pl_uc_state_t s, bool have15, pl_uh_state_t h) {
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = s, .existing = true};
    if (have15) {
        f.present15 = true;
        f.kind15 = PL_UC_REC_VALID;
        f.h = h;
    }
    return f;
}

// Persist's commit path: stage the committed state, then write PL:S:15 BEFORE
// PL:S:12 (`order15_first`), or the wrong way round to show why.
__attribute__((unused)) static bool commit_and_write(flash_t *f, bool order15_first) {
    pl_uc_state_t s = f->rec;
    pl_uh_state_t h = f->h;
    if (!pl_uc_commit(&s, &h)) {
        return false;
    }
    pl_uc_boot_t b = {.next = s, .next15 = h, .write12 = true, .write15 = h.on != f->h.on || h.pending != f->h.pending};
    if (order15_first) {
        flash_apply(f, &b);
    } else {
        // Reverse order for the negative test: PL:S:12 first, then PL:S:15.
        pl_uc_boot_t first = b;
        first.write15 = false;
        flash_apply(f, &first);
        pl_uc_boot_t second = b;
        second.write12 = false;
        flash_apply(f, &second);
    }
    return true;
}

#if PL_HIRES_USB
static void test_toggle_requests(void) {
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    pl_uh_state_t h = {0};
    CHECK(!pl_uc_request_hires(&s, &h, false)); // already off, nothing pending
    // Toggle on: a toggle-only trial (trial == committed, rider ON).
    CHECK(pl_uc_request_hires(&s, &h, true));
    CHECK(s.trial == PL_UC_CLASS_UAC2 && h.pending == PL_UH_PENDING_ON && h.on == 0 && s.committed == PL_UC_CLASS_UAC2);
    pl_uc_cfg_t c = pl_uc_candidate_cfg(&s, &h);
    CHECK(c.cls == 2 && c.hi);
    // A class request composes onto the pending candidate: keeps the rider.
    CHECK(pl_uc_request_switch(&s, &h, PL_UC_CLASS_UAC1));
    CHECK(s.trial == PL_UC_CLASS_UAC1 && h.pending == PL_UH_PENDING_ON);
    c = pl_uc_candidate_cfg(&s, &h);
    CHECK(c.cls == 1 && c.hi);
    // Toggle back off while the class trial is pending: class-only trial, rider gone.
    CHECK(pl_uc_request_hires(&s, &h, false));
    CHECK(s.trial == PL_UC_CLASS_UAC1 && h.pending == PL_UH_PENDING_NONE);
    // Everything back to the committed configuration cancels the trial.
    CHECK(pl_uc_request_switch(&s, &h, PL_UC_CLASS_UAC2) && s.trial == 0 && h.pending == PL_UH_PENDING_NONE && s.trial_attempts == 0);
    CHECK(!pl_uc_request_hires(&s, &h, false));
    // Toggle on then off again: cancel.
    CHECK(pl_uc_request_hires(&s, &h, true));
    s.trial_attempts = 1;
    CHECK(pl_uc_request_hires(&s, &h, false) && s.trial == 0 && h.pending == 0 && s.trial_attempts == 0);
    // Committed ON: asking for OFF is a trial with rider OFF; ON again cancels.
    h.on = 1;
    CHECK(!pl_uc_request_hires(&s, &h, true));
    CHECK(pl_uc_request_hires(&s, &h, false) && h.pending == PL_UH_PENDING_OFF && s.trial == PL_UC_CLASS_UAC2);
    CHECK(pl_uc_request_hires(&s, &h, true) && s.trial == 0 && h.pending == 0);
    // Unknown classes never enter, 3 included.
    CHECK(!pl_uc_request_switch(&s, &h, 3) && !pl_uc_request_switch(&s, &h, 4) && !pl_uc_request_switch(&s, &h, 0) && s.trial == 0);
}

// A toggle-only trial through boot, commit and revert.
static void test_toggle_trial_lifecycle(void) {
    flash_t f = flash_with(S12(2, 2, 0), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    pl_uc_boot_t b = boot(&f, 2);
    CHECK(b.trial_boot && b.use_class == 2 && b.use_hi && f.rec.trial_attempts == 1 && b.write12 && !b.write15);
    // Commit: toggle on, trial cleared, class unchanged.
    CHECK(commit_and_write(&f, true));
    CHECK(f.h.on == 1 && f.h.pending == 0 && f.rec.committed == 2 && f.rec.trial == 0 && f.rec.last_result == PL_UC_RESULT_COMMITTED);
    b = boot(&f, 2);
    CHECK(!b.trial_boot && b.use_hi && b.use_class == 2 && !b.write12 && !b.write15);

    // Never commits: two attempts, then reverted with the toggle still off.
    f = flash_with(S12(2, 2, 0), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    for (unsigned i = 1; i <= PL_UC_MAX_ATTEMPTS; i++) {
        b = boot(&f, 2);
        CHECK(b.trial_boot && b.use_hi && f.rec.trial_attempts == i);
    }
    b = boot(&f, 2);
    CHECK(!b.trial_boot && !b.use_hi && b.use_class == 2 && b.write12 && b.write15);
    CHECK(f.rec.trial == 0 && f.h.on == 0 && f.h.pending == 0 && f.rec.last_result == PL_UC_RESULT_REVERTED);
    CHECK(b.next.last_trial == 2 && b.next.last_hi); // the notice names the 96 kHz change, not a class
    uint8_t info = pl_uc_hires_info_byte(&b.next, &b.next15, b.use_hi);
    CHECK((info & PL_UC_HIRES_LAST_REVERT) && (info & PL_UC_HIRES_SUPPORTED) && !(info & PL_UC_HIRES_ON) && !(info & PL_UC_HIRES_PENDING));
    CHECK(pl_uc_ack_result(&b.next) && !b.next.last_hi && b.next.last_trial == 0);
    // Stays reverted.
    b = boot(&f, 2);
    CHECK(!b.write12 && !b.write15 && !b.use_hi);

    // A failed OFF trial (committed ON) keeps the toggle ON.
    f = flash_with(S12(1, 1, PL_UC_MAX_ATTEMPTS), true, (pl_uh_state_t){.on = 1, .pending = PL_UH_PENDING_OFF});
    b = boot(&f, 2);
    CHECK(!b.trial_boot && b.use_hi && b.use_class == 1 && f.h.on == 1 && f.h.pending == 0 && b.next.last_hi);

    // Class AND toggle in one trial: the class names the failure, the bit says 96 kHz also differed.
    f = flash_with(S12(2, 1, PL_UC_MAX_ATTEMPTS), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    b = boot(&f, 2);
    CHECK(!b.use_hi && b.use_class == 2 && b.next.last_trial == 1 && b.next.last_hi);
    // A class-only revert does not set the 96 kHz bit.
    f = flash_with(S12(2, 1, PL_UC_MAX_ATTEMPTS), true, (pl_uh_state_t){.on = 1});
    b = boot(&f, 2);
    CHECK(b.use_hi && b.next.last_trial == 1 && !b.next.last_hi);
    // Commit of a class+toggle trial applies both.
    f = flash_with(S12(2, 1, 0), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    b = boot(&f, 2);
    CHECK(b.trial_boot && b.use_class == 1 && b.use_hi);
    CHECK(commit_and_write(&f, true) && f.rec.committed == 1 && f.h.on == 1 && f.h.pending == 0);
}

// Orphan riders and trials equal to committed.
static void test_rider_cleanup(void) {
    // Orphan rider: PL:S:15 pending with no PL:S:12 trial: dropped, PL:S:15 rewritten, no attempt.
    flash_t f = flash_with(S12(2, 0, 0), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    pl_uc_boot_t b = boot(&f, 2);
    CHECK(!b.trial_boot && !b.use_hi && b.write15 && !b.write12 && f.h.pending == 0 && f.h.on == 0);
    // Rider equal to `on` with trial == committed: dropped like a never-created trial.
    f = flash_with(S12(2, 2, 1), true, (pl_uh_state_t){.on = 1, .pending = PL_UH_PENDING_ON});
    b = boot(&f, 2);
    CHECK(!b.trial_boot && b.use_hi && b.write12 && b.write15 && f.rec.trial == 0 && f.h.pending == 0 && f.rec.last_result == 0);
    // No rider, trial == committed, no change in toggle (v0.19-style record).
    f = flash_with(S12(2, 2, 1), true, (pl_uh_state_t){.on = 0});
    b = boot(&f, 2);
    CHECK(!b.trial_boot && !b.use_hi && b.write12 && !b.write15 && f.rec.trial == 0);
    // No PL:S:15 at all is OFF and is not created by a boot.
    f = flash_with(S12(2, 0, 0), false, (pl_uh_state_t){0});
    b = boot(&f, 2);
    CHECK(!b.use_hi && !b.write12 && !b.write15 && !f.present15);
}

// PL:S:15 record states: invalid is repaired, foreign is never touched.
static void test_s15_kinds(void) {
    flash_t f = flash_with(S12(2, 0, 0), true, (pl_uh_state_t){.on = 1});
    f.kind15 = PL_UC_REC_INVALID;
    pl_uc_boot_t b = boot(&f, 2);
    CHECK(!b.use_hi && b.write15 && !b.write12 && f.kind15 == PL_UC_REC_VALID && f.h.on == 0);
    f = flash_with(S12(2, 0, 0), true, (pl_uh_state_t){.on = 1});
    f.kind15 = PL_UC_REC_FOREIGN;
    for (int i = 0; i < 3; i++) {
        b = boot(&f, 2);
        CHECK(!b.use_hi && !b.write15 && !b.write12 && f.writes15 == 0);
    }
    // Valid CRC but nonsense fields: treated as corrupt.
    f = flash_with(S12(2, 0, 0), true, (pl_uh_state_t){.on = 7});
    b = boot(&f, 2);
    CHECK(!b.use_hi && b.write15 && f.h.on == 0);
    f = flash_with(S12(2, 0, 0), true, (pl_uh_state_t){.on = 1, .pending = 9});
    b = boot(&f, 2);
    CHECK(!b.use_hi && b.write15);
    // A corrupt PL:S:12 pins UAC2 but keeps the committed toggle.
    f = flash_with(S12(1, 0, 0), true, (pl_uh_state_t){.on = 1});
    f.kind = PL_UC_REC_INVALID;
    b = boot(&f, 2);
    CHECK(b.use_class == 2 && b.use_hi && b.write12 && !b.write15);
    // A virgin store never creates PL:S:15.
    flash_t v = {0};
    b = boot(&v, 2);
    CHECK(b.use_class == 2 && !b.use_hi && b.write12 && !b.write15);
}

// Migration of v0.19/v0.20 class 3 (design sec 5.1), every table row.
static void test_legacy_migration(void) {
    CHECK(PL_UC_CLASS_LEGACY_HIRES == 3);
    // committed 3, no trial -> committed 2, on 1; no trial started.
    flash_t f = flash_with(S12(3, 0, 0), false, (pl_uh_state_t){0});
    pl_uc_boot_t b = boot(&f, 1);
    CHECK(b.use_class == 2 && b.use_hi && !b.trial_boot && b.write12 && b.write15);
    CHECK(f.rec.committed == 2 && f.rec.trial == 0 && f.h.on == 1 && f.h.pending == 0);
    // Idempotent: the next boot writes nothing.
    int w12 = f.writes, w15 = f.writes15;
    b = boot(&f, 1);
    CHECK(b.use_class == 2 && b.use_hi && !b.write12 && !b.write15 && f.writes == w12 && f.writes15 == w15);
    // committed 3, result carried.
    f = flash_with((pl_uc_state_t){.committed = 3, .last_result = PL_UC_RESULT_COMMITTED}, false, (pl_uh_state_t){0});
    boot(&f, 1);
    CHECK(f.rec.last_result == PL_UC_RESULT_COMMITTED && f.rec.committed == 2);
    // committed 3, trial 1 or 2 -> committed 2, on 1, trial kept with rider OFF.
    for (uint8_t t = 1; t <= 2; t++) {
        f = flash_with(S12(3, t, 1), false, (pl_uh_state_t){0});
        b = boot(&f, 1);
        CHECK(b.trial_boot && b.use_class == t && !b.use_hi); // that class at 48 kHz, as v0.19 meant
        CHECK(f.rec.committed == 2 && f.rec.trial == t && f.rec.trial_attempts == 2 && f.h.on == 1 && f.h.pending == PL_UH_PENDING_OFF);
        pl_uc_cfg_t c = pl_uc_candidate_cfg(&f.rec, &f.h);
        CHECK(c.cls == t && !c.hi);
    }
    // committed 3, trial 3 -> as committed 3.
    f = flash_with(S12(3, 3, 1), false, (pl_uh_state_t){0});
    b = boot(&f, 1);
    CHECK(!b.trial_boot && b.use_hi && f.rec.committed == 2 && f.rec.trial == 0 && f.rec.trial_attempts == 0 && f.h.on == 1);
    // committed 1, trial 3 -> trial 2, rider ON.
    f = flash_with(S12(1, 3, 0), false, (pl_uh_state_t){0});
    b = boot(&f, 1);
    CHECK(b.trial_boot && b.use_class == 2 && b.use_hi && f.rec.committed == 1 && f.rec.trial == 2 && f.h.pending == PL_UH_PENDING_ON && f.h.on == 0);
    // committed 2 (toggle already on), trial 3 -> candidate equals committed: dropped, no attempt.
    f = flash_with(S12(2, 3, 1), true, (pl_uh_state_t){.on = 1});
    b = boot(&f, 1);
    CHECK(!b.trial_boot && b.use_class == 2 && b.use_hi && f.rec.trial == 0 && f.h.pending == 0);
    // committed 2 (toggle off), trial 3 -> toggle-only trial 2 + rider ON.
    f = flash_with(S12(2, 3, 0), false, (pl_uh_state_t){0});
    b = boot(&f, 1);
    CHECK(b.trial_boot && b.use_class == 2 && b.use_hi && f.rec.trial == 2 && f.h.pending == PL_UH_PENDING_ON);
    // A legacy trial 3 that fails twice reverts like any other: toggle stays off.
    f = flash_with(S12(1, 3, 0), false, (pl_uh_state_t){0});
    boot(&f, 1);
    boot(&f, 1);
    b = boot(&f, 1);
    CHECK(!b.trial_boot && b.use_class == 1 && !b.use_hi && f.rec.last_result == PL_UC_RESULT_REVERTED && f.h.on == 0);
    // 3 with a class beyond it, or nonsense fields, is NOT migrated (foreign / pinned).
    f = flash_with(S12(3, 4, 0), false, (pl_uh_state_t){0});
    b = boot(&f, 1);
    CHECK(b.use_class == 2 && !b.write12 && !b.write15 && f.rec.committed == 3 && f.rec.trial == 4);
    f = flash_with((pl_uc_state_t){.committed = 3, .trial_attempts = PL_UC_MAX_ATTEMPTS + 1}, false, (pl_uh_state_t){0});
    b = boot(&f, 1);
    CHECK(b.use_class == 2 && b.write12 && !b.use_hi);
    // A foreign PL:S:15 locks the migration out too: nothing is rewritten.
    f = flash_with(S12(3, 0, 0), true, (pl_uh_state_t){.on = 1});
    f.kind15 = PL_UC_REC_FOREIGN;
    b = boot(&f, 1);
    CHECK(b.use_class == 2 && !b.use_hi && !b.write12 && !b.write15 && f.rec.committed == 3);
    // Op 27 with 3, in every state: nothing.
    pl_uc_state_t s = {.committed = 2};
    pl_uh_state_t h = {0};
    CHECK(!pl_uc_request_switch(&s, &h, 3) && s.trial == 0);
}

// Power cuts in the migration: the write order is PL:S:15 then PL:S:12, and the
// migration is a pure function of the stored PL:S:12, so a cut anywhere reruns it.
static void test_migration_power_cuts(void) {
    for (int cut = 0; cut <= 2; cut++) { // 0 = cut before PL:S:15, 1 = between, 2 = nothing lost
        flash_t f = flash_with(S12(3, 0, 0), false, (pl_uh_state_t){0});
        f.limited = true;
        f.budget = cut;
        pl_uc_boot_t b = boot(&f, 1);
        CHECK(b.use_class == 2 && b.use_hi); // this boot is right regardless
        CHECK(cut == 2 || f.rec.committed == 3);
        f.limited = false;
        b = boot(&f, 1); // next boot after the power cycle
        CHECK(b.use_class == 2 && b.use_hi && !b.trial_boot);
        CHECK(f.rec.committed == 2 && f.h.on == 1 && f.h.pending == 0);
        b = boot(&f, 1);
        CHECK(!b.write12 && !b.write15);
    }
    // Same for a trial-3 migration.
    for (int cut = 0; cut <= 1; cut++) {
        flash_t f = flash_with(S12(1, 3, 0), false, (pl_uh_state_t){0});
        f.limited = true;
        f.budget = cut;
        boot(&f, 1);
        f.limited = false;
        pl_uc_boot_t b = boot(&f, 1);
        CHECK(b.trial_boot && b.use_class == 2 && b.use_hi && f.h.pending == PL_UH_PENDING_ON && f.rec.trial == 2);
    }
}

// Commit write order (design sec 4.2): PL:S:15 before PL:S:12. Both orders host-tested.
static void test_commit_write_orders(void) {
    // Toggle-only trial, correct order, cut after PL:S:15: PL:S:12 still shows the trial.
    flash_t f = flash_with(S12(2, 2, 1), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    f.limited = true; f.budget = 1;
    CHECK(commit_and_write(&f, true));
    CHECK(f.h.on == 1 && f.h.pending == 0 && f.rec.trial == 2); // PL:S:12 not yet written
    f.limited = false;
    pl_uc_boot_t b = boot(&f, 2);
    CHECK(!b.trial_boot && b.use_hi && b.use_class == 2); // the commit is not lost, the step repeats harmlessly
    CHECK(f.rec.trial == 0 && f.h.on == 1);
    // Cut BEFORE PL:S:15: nothing written; the trial just repeats.
    f = flash_with(S12(2, 2, 1), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    f.limited = true; f.budget = 0;
    commit_and_write(&f, true);
    f.limited = false;
    b = boot(&f, 2);
    CHECK(b.trial_boot && b.use_hi && f.rec.trial_attempts == 2);
    // Class+toggle trial, correct order, cut after PL:S:15: the trial resumes and can commit again.
    f = flash_with(S12(2, 1, 1), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    f.limited = true; f.budget = 1;
    commit_and_write(&f, true);
    f.limited = false;
    b = boot(&f, 2);
    CHECK(b.trial_boot && b.use_class == 1 && b.use_hi);
    CHECK(commit_and_write(&f, true) && f.rec.committed == 1 && f.h.on == 1);
    // The WRONG order (PL:S:12 first) loses the toggle on a cut in between: why the order matters.
    f = flash_with(S12(2, 2, 1), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    f.limited = true; f.budget = 1;
    commit_and_write(&f, false); // PL:S:12 lands, PL:S:15 is cut
    CHECK(f.rec.trial == 0 && f.h.on == 0 && f.h.pending == PL_UH_PENDING_ON); // an orphan rider
    f.limited = false;
    b = boot(&f, 2);
    CHECK(!b.use_hi && f.h.pending == 0 && f.h.on == 0); // the committed toggle was silently lost
}

// Crash-revert (bead pico-link-f1rf.10, f1rf.16.8): toggle off, class kept.
static void test_crash_revert(void) {
    CHECK(pl_uc_run_byte(2, true) == 0x82 && pl_uc_run_byte(1, false) == 1);
    CHECK(pl_uc_run_hires_offered(0x82) && pl_uc_run_hires_offered(0x81) && !pl_uc_run_hires_offered(2) && !pl_uc_run_hires_offered(1) && !pl_uc_run_hires_offered(0));
    CHECK(pl_uc_run_hires_offered(3)); // a v0.19/v0.20 RAM record that says Hi-res
    pl_uc_prev_boot_t p = {.valid = true, .class_run = 0x82, .early_crashes = 1, .uptime_s = 5};
    CHECK(pl_uc_crash_eval(&p, true).revert);
    p.class_run = 3;
    CHECK(pl_uc_crash_eval(&p, true).revert);
    p.class_run = 2;
    CHECK(!pl_uc_crash_eval(&p, true).revert && pl_uc_crash_eval(&p, true).early_crashes == 0);
    p.class_run = 0x82;
    p.uptime_s = PL_UC_CRASH_EARLY_S;
    CHECK(!pl_uc_crash_eval(&p, true).revert);
    p.uptime_s = 5;
    p.valid = false;
    CHECK(!pl_uc_crash_eval(&p, true).revert);
    p.valid = true;
    CHECK(!pl_uc_crash_eval(&p, false).revert && pl_uc_crash_eval(&p, false).early_crashes == 0);
    CHECK(pl_uc_crash_eval(0, true).early_crashes == 0);
    p.early_crashes = 255;
    CHECK(pl_uc_crash_eval(&p, true).early_crashes == 255);

    // Revert flow: toggle on, class 1, two early crashes.
    flash_t f = flash_with(S12(1, 0, 0), true, (pl_uh_state_t){.on = 1});
    pl_uc_boot_t b = boot_c(&f, 2, false);
    CHECK(b.use_hi && b.use_class == 1 && !b.write12 && !b.write15);
    b = boot_c(&f, 2, true);
    CHECK(!b.use_hi && b.use_class == 1 && b.write12 && b.write15);
    CHECK(f.h.on == 0 && f.h.pending == 0 && f.rec.committed == 1 && f.rec.trial == 0 && f.rec.last_result == PL_UC_RESULT_REVERTED);
    CHECK(b.next.last_trial == 1 && b.next.last_hi);
    uint8_t info = pl_uc_hires_info_byte(&b.next, &b.next15, b.use_hi);
    CHECK((info & PL_UC_HIRES_LAST_REVERT) && !(info & PL_UC_HIRES_ON));
    // Stays reverted: a later crash request does nothing (toggle already off).
    b = boot_c(&f, 2, true);
    CHECK(!b.use_hi && !b.write12 && !b.write15);
    // Power cut between the two revert writes: next boot, class kept, toggle off.
    f = flash_with(S12(2, 0, 0), true, (pl_uh_state_t){.on = 1});
    f.limited = true; f.budget = 1; // PL:S:15 lands, PL:S:12 cut
    boot_c(&f, 2, true);
    f.limited = false;
    b = boot_c(&f, 2, false);
    CHECK(f.h.on == 0 && !b.use_hi && b.use_class == 2);
    // A pending trial is left to the trial machine, not the crash rule.
    f = flash_with(S12(2, 1, 0), true, (pl_uh_state_t){.on = 1});
    b = boot_c(&f, 2, true);
    CHECK(b.trial_boot && b.use_class == 1 && b.use_hi && f.h.on == 1);
    // Toggle off: the rule has nothing to revert.
    f = flash_with(S12(2, 0, 0), true, (pl_uh_state_t){.on = 0});
    b = boot_c(&f, 2, true);
    CHECK(!b.write12 && !b.write15 && b.next.last_result == 0);
    // A migrated v0.20 Hi-res user whose RAM record says 3 reverts to Standard, toggle off.
    f = flash_with(S12(3, 0, 0), false, (pl_uh_state_t){0});
    b = boot_c(&f, 2, true);
    CHECK(b.use_class == 2 && !b.use_hi && f.rec.committed == 2 && f.h.on == 0 && f.rec.last_result == PL_UC_RESULT_REVERTED);
}

// Either record failing on a trial boot's counting write falls back to committed.
static void test_write_failed_both(void) {
    flash_t f = flash_with(S12(2, 2, 0), true, (pl_uh_state_t){.on = 0, .pending = PL_UH_PENDING_ON});
    pl_uc_boot_t b = pl_uc_boot_decide(PL_UC_REC_VALID, &f.rec, PL_UC_REC_VALID, &f.h, true, 0, false);
    CHECK(b.trial_boot && b.use_hi && b.next.trial_attempts == 1);
    pl_uc_boot_write_failed(&b);
    CHECK(!b.trial_boot && !b.use_hi && b.use_class == 2);
    CHECK(b.next.trial == 2 && b.next.trial_attempts == 0 && b.next15.pending == PL_UH_PENDING_ON && b.next15.on == 0);
    // Migration trial boot: fallback is the migrated committed configuration.
    f = flash_with(S12(1, 3, 0), false, (pl_uh_state_t){0});
    b = pl_uc_boot_decide(PL_UC_REC_VALID, &f.rec, PL_UC_REC_ABSENT, NULL, true, 0, false);
    CHECK(b.trial_boot && b.write15 && b.write12);
    pl_uc_boot_write_failed(&b);
    CHECK(!b.trial_boot && b.use_class == 1 && !b.use_hi);
}

static void test_hires_info_byte(void) {
    pl_uc_state_t s = {.committed = 2};
    pl_uh_state_t h = {0};
    CHECK(pl_uc_hires_info_byte(&s, &h, false) == PL_UC_HIRES_SUPPORTED);
    h.on = 1;
    CHECK(pl_uc_hires_info_byte(&s, &h, true) == (PL_UC_HIRES_SUPPORTED | PL_UC_HIRES_ON | PL_UC_HIRES_OFFERED));
    CHECK(pl_uc_request_hires(&s, &h, false));
    CHECK(pl_uc_hires_info_byte(&s, &h, true) == (PL_UC_HIRES_SUPPORTED | PL_UC_HIRES_ON | PL_UC_HIRES_OFFERED | PL_UC_HIRES_PENDING));
    CHECK(PL_UC_HIRES_SUPPORTED == 1 && PL_UC_HIRES_ON == 2 && PL_UC_HIRES_OFFERED == 4 && PL_UC_HIRES_PENDING == 8 && PL_UC_HIRES_LAST_REVERT == 16);
}
#else
// Without PL_HIRES_USB the toggle does not exist: PL:S:15 is never read or written,
// op 32 is refused, a class 3 record is an unknown class (never migrated, never
// rewritten) and GET_INFO reports no support.
static void test_nohires(void) {
    flash_t f = flash_with(S12(3, 0, 0), true, (pl_uh_state_t){.on = 1});
    for (int i = 0; i < 3; i++) {
        pl_uc_boot_t b = boot(&f, 1);
        CHECK(b.use_class == 2 && !b.use_hi && !b.write12 && !b.write15 && !b.trial_boot);
    }
    CHECK(f.writes == 0 && f.writes15 == 0 && f.rec.committed == 3);
    f = flash_with(S12(1, 0, 0), true, (pl_uh_state_t){.on = 1, .pending = 2});
    pl_uc_boot_t b = boot(&f, 1);
    CHECK(b.use_class == 1 && !b.use_hi && !b.write15);
    // A trial equal to committed is still dropped; nothing else is touched.
    f = flash_with(S12(1, 1, 1), true, (pl_uh_state_t){.on = 1, .pending = 2});
    b = boot(&f, 1);
    CHECK(!b.use_hi && !b.write15 && b.write12 && f.h.on == 1 && f.h.pending == 2);
    pl_uc_state_t s = {.committed = 2};
    pl_uh_state_t h = {0};
    CHECK(!pl_uc_request_hires(&s, &h, true) && s.trial == 0);
    CHECK(!pl_uc_request_cfg(&s, &h, (pl_uc_cfg_t){2, true}));
    CHECK(pl_uc_hires_info_byte(&s, &h, false) == 0);
    // Crash revert never applies without the toggle.
    f = flash_with(S12(1, 0, 0), false, (pl_uh_state_t){0});
    b = boot_c(&f, 1, true);
    CHECK(!b.write12 && b.use_class == 1);
}
#endif

static void test_hires(void) {
    CHECK((PL_UC_MODES_SUPPORTED & (1u << 3)) == 0 && (PL_UC_MODES_SUPPORTED & 0x06u) == 0x06u);
    CHECK(!pl_uc_class_valid(PL_UC_CLASS_LEGACY_HIRES));
#if PL_HIRES_USB
    test_toggle_requests();
    test_toggle_trial_lifecycle();
    test_rider_cleanup();
    test_s15_kinds();
    test_legacy_migration();
    test_migration_power_cuts();
    test_commit_write_orders();
    test_crash_revert();
    test_write_failed_both();
    test_hires_info_byte();
#else
    test_nohires();
#endif
}

// Bead pico-link-f1rf.6: the revert names the failed class (RAM only); an ack or a
// commit clears it; the stored record has no field for it.
static void test_last_trial(void) {
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2, .trial = PL_UC_CLASS_UAC1, .trial_attempts = PL_UC_MAX_ATTEMPTS};
    pl_uc_boot_t b = decide(PL_UC_REC_VALID, &s, true, PL_UC_CLASS_UAC2);
    CHECK(b.next.last_result == PL_UC_RESULT_REVERTED && b.next.last_trial == PL_UC_CLASS_UAC1);
    CHECK(pl_uc_ack_result(&b.next) && b.next.last_trial == 0 && b.next.last_result == PL_UC_RESULT_NONE);
    // A normal boot (no revert) reports no failed trial.
    pl_uc_state_t ok = {.committed = PL_UC_CLASS_UAC2};
    b = decide(PL_UC_REC_VALID, &ok, true, PL_UC_CLASS_UAC2);
    CHECK(b.next.last_trial == 0);
    pl_uc_state_t t = {.committed = PL_UC_CLASS_UAC2, .trial = PL_UC_CLASS_UAC1, .last_trial = 2};
    CHECK(pl_uc_commit(&t, &hz) && t.last_trial == 0);
}


int main(void) {
    test_last_trial();
    test_hires();
    test_unknown_class();
    test_info_reply_length();
    test_info_fields();
    test_migration();
    test_corrupt_record();
    test_trial_commit();
    test_trial_revert();
    test_no_host();
    test_no_host_burns_attempts();
    test_switch_requests();
    test_factory_reset();
    test_restore_is_a_trial();
    test_trial_equal_committed();
    test_write_failed();
    test_classify();
    test_ble_switch_guard();
    printf("ok: %d checks\n", g_checks);
    return 0;
}
