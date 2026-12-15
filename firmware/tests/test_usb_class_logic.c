// Host test for src/usb_class_logic.h (bead pico-link-53wk.2).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_usb_class_logic.c \
//      -o /tmp/test_usb_class_logic && /tmp/test_usb_class_logic
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "usb_class_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

// A tiny "flash": one optional record, applied the way persist.c applies a boot.
typedef struct {
    bool present;
    pl_uc_rec_kind_t kind; // VALID unless the test corrupts it
    pl_uc_state_t rec;
    bool existing;         // store shows a prior install
    int writes;
} flash_t;

static pl_uc_boot_t boot(flash_t *f, uint8_t dflt) {
    pl_uc_rec_kind_t k = !f->present ? PL_UC_REC_ABSENT : f->kind;
    pl_uc_boot_t b = pl_uc_boot_decide(k, &f->rec, f->existing, dflt);
    if (b.write) {
        f->present = true;
        f->kind = PL_UC_REC_VALID;
        f->rec = b.next;
        f->writes++;
    }
    return b;
}

static void test_migration(void) {
    // Existing install, no record: pinned to UAC2 whatever the default is.
    for (uint8_t d = 0; d < 4; d++) {
        flash_t f = {.existing = true};
        pl_uc_boot_t b = boot(&f, d);
        CHECK(b.use_class == PL_UC_CLASS_UAC2 && b.write && !b.trial_boot);
        CHECK(f.rec.committed == PL_UC_CLASS_UAC2 && f.rec.trial == 0);
        // The pin is written once; the next boot reads it without a write.
        b = boot(&f, PL_UC_CLASS_UAC1);
        CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write && f.writes == 1);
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
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && b.write && f.kind == PL_UC_REC_VALID);
    // Same bytes under VALID but with out-of-range fields are rejected too.
    pl_uc_state_t bad[] = {
        {.committed = 0}, {.committed = 1, .trial = 0, .trial_attempts = 0, .last_result = 9},
        {.committed = 1, .trial = 2, .trial_attempts = 3}, {.committed = 1, .last_result = 3},
    };
    for (unsigned i = 0; i < sizeof bad / sizeof bad[0]; i++) {
        CHECK(!pl_uc_state_valid(&bad[i]));
        pl_uc_boot_t r = pl_uc_boot_decide(PL_UC_REC_VALID, &bad[i], true, PL_UC_CLASS_UAC1);
        CHECK(r.use_class == PL_UC_CLASS_UAC2 && r.write && r.next.trial == 0);
    }
    CHECK(pl_uc_boot_decide(PL_UC_REC_VALID, NULL, true, PL_UC_CLASS_UAC1).use_class == PL_UC_CLASS_UAC2);
}

static void test_trial_commit(void) {
    flash_t f = {.existing = true};
    boot(&f, PL_UC_CLASS_UAC2); // pinned UAC2
    // Switch to UAC1 (web op / Settings / debug remote).
    CHECK(pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC1));
    CHECK(f.rec.trial == PL_UC_CLASS_UAC1 && f.rec.trial_attempts == 0 && f.rec.committed == PL_UC_CLASS_UAC2);
    // Trial boot 1.
    pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && b.trial_boot && f.rec.trial_attempts == 1);
    // The host's audio driver binds: commit.
    CHECK(pl_uc_commit(&f.rec));
    CHECK(f.rec.committed == PL_UC_CLASS_UAC1 && f.rec.trial == 0 && f.rec.trial_attempts == 0 &&
          f.rec.last_result == PL_UC_RESULT_COMMITTED);
    CHECK(!pl_uc_commit(&f.rec)); // nothing left to commit
    // The next boot is a plain UAC1 boot.
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && !b.trial_boot && !b.write);
    // The web reads the result once.
    CHECK(pl_uc_ack_result(&f.rec) && f.rec.last_result == PL_UC_RESULT_NONE && !pl_uc_ack_result(&f.rec));
}

static void test_trial_revert(void) {
    flash_t f = {.existing = true};
    boot(&f, PL_UC_CLASS_UAC2);
    pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC1);
    // Two failed trial boots...
    pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && b.trial_boot && f.rec.trial_attempts == 1);
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && b.trial_boot && f.rec.trial_attempts == 2);
    // ...the third boot reverts, and says so once.
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.trial_boot && b.write);
    CHECK(f.rec.committed == PL_UC_CLASS_UAC2 && f.rec.trial == 0 && f.rec.trial_attempts == 0 &&
          f.rec.last_result == PL_UC_RESULT_REVERTED);
    // And it stays reverted.
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write);

    // UAC1 -> UAC2 reverts the same way (committed UAC1).
    flash_t g = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_UAC1}};
    pl_uc_request_switch(&g.rec, PL_UC_CLASS_UAC2);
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
    pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC1);
    CHECK(boot(&f, 0).trial_boot);
    CHECK(boot(&f, 0).trial_boot);
    CHECK(boot(&f, 0).use_class == PL_UC_CLASS_UAC2);
}

static void test_switch_requests(void) {
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    CHECK(!pl_uc_request_switch(&s, PL_UC_CLASS_UAC2)); // already there
    CHECK(!pl_uc_request_switch(&s, 0));
    CHECK(!pl_uc_request_switch(&s, 3));
    CHECK(s.trial == 0);
    CHECK(pl_uc_request_switch(&s, PL_UC_CLASS_UAC1));
    s.trial_attempts = 1; // mid-trial
    // Asking for the committed class again cancels the trial (needs a reboot).
    CHECK(pl_uc_request_switch(&s, PL_UC_CLASS_UAC2) && s.trial == 0 && s.trial_attempts == 0);
    // A new request mid-trial restarts the attempts.
    pl_uc_request_switch(&s, PL_UC_CLASS_UAC1);
    s.trial_attempts = 2;
    CHECK(pl_uc_request_switch(&s, PL_UC_CLASS_UAC1) && s.trial_attempts == 0);
}

static void test_factory_reset(void) {
    // Deleting PL:S:12 (and the rest of the store) leaves a virgin store: the
    // build default again, even for a board that was on the other class.
    flash_t f = {.existing = true};
    boot(&f, PL_UC_CLASS_UAC2);
    pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC1);
    boot(&f, PL_UC_CLASS_UAC2);
    pl_uc_commit(&f.rec);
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
    CHECK(pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC1)); // backup said UAC1
    CHECK(f.rec.committed == PL_UC_CLASS_UAC2 && f.rec.trial == PL_UC_CLASS_UAC1);
    pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.trial_boot && b.use_class == PL_UC_CLASS_UAC1);
    // The new host never binds: two attempts, back on UAC2.
    boot(&f, PL_UC_CLASS_UAC2);
    b = boot(&f, PL_UC_CLASS_UAC2);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && f.rec.last_result == PL_UC_RESULT_REVERTED);
    // A backup naming the class already committed changes nothing.
    CHECK(!pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC2));
    // A backup from an old image has no key: caller passes nothing (class 0).
    CHECK(!pl_uc_request_switch(&f.rec, 0));
}

static void test_trial_equal_committed(void) {
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = 1, .trial = 1, .trial_attempts = 1}};
    pl_uc_boot_t b = boot(&f, 2);
    CHECK(b.use_class == 1 && !b.trial_boot && b.write && f.rec.trial == 0 && f.rec.last_result == 0);
}

// A trial boot whose attempt write fails must not run the trial (crash-loop guard).
static void test_write_failed(void) {
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_UAC2}};
    pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC1);
    pl_uc_state_t stored = f.rec;
    pl_uc_boot_t b = pl_uc_boot_decide(PL_UC_REC_VALID, &stored, true, 0);
    CHECK(b.trial_boot && b.use_class == PL_UC_CLASS_UAC1 && b.write && b.next.trial_attempts == 1);
    pl_uc_boot_write_failed(&b, &stored, true);
    CHECK(!b.trial_boot && b.use_class == PL_UC_CLASS_UAC2);
    CHECK(b.next.trial == PL_UC_CLASS_UAC1 && b.next.trial_attempts == 0); // mirrors flash
    // Every boot with a dead store is the same safe boot: never trial, never UAC1.
    for (int i = 0; i < 5; i++) {
        b = pl_uc_boot_decide(PL_UC_REC_VALID, &stored, true, 0);
        pl_uc_boot_write_failed(&b, &stored, true);
        CHECK(!b.trial_boot && b.use_class == PL_UC_CLASS_UAC2);
    }
    // Migration pin / revert write failing: class is already the safe one, unchanged.
    b = pl_uc_boot_decide(PL_UC_REC_ABSENT, NULL, true, PL_UC_CLASS_UAC1);
    pl_uc_boot_write_failed(&b, &stored, false);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.trial_boot);
    stored.trial_attempts = PL_UC_MAX_ATTEMPTS;
    b = pl_uc_boot_decide(PL_UC_REC_VALID, &stored, true, 0);
    pl_uc_boot_write_failed(&b, &stored, true);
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
    pl_uc_boot_t b = pl_uc_boot_decide(PL_UC_REC_FOREIGN, NULL, false, PL_UC_CLASS_UAC1);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write && !b.trial_boot);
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
    CHECK(pl_uc_commit(&s));
    CHECK(pl_uc_info_fields(&s, PL_UC_CLASS_UAC1, f));
    CHECK(f[0] == 1 && f[1] == 1 && f[2] == 0 && f[3] == PL_UC_RESULT_COMMITTED);
    CHECK(pl_uc_ack_result(&s));
    CHECK(!pl_uc_info_fields(&s, PL_UC_CLASS_UAC1, f) && f[3] == 0);
    CHECK(!pl_uc_ack_result(&s));
    // Reverted after two failed attempts: back on UAC2, result 2 reported once.
    pl_uc_state_t r = {.committed = PL_UC_CLASS_UAC2, .trial = PL_UC_CLASS_UAC1, .trial_attempts = PL_UC_MAX_ATTEMPTS};
    pl_uc_boot_t b = pl_uc_boot_decide(PL_UC_REC_VALID, &r, true, 0);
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
// firmware (3 = Hi-res) is "no change": run UAC2, never rewrite, never trial.
static void test_unknown_class(void) {
    CHECK(PL_UC_MODES_SUPPORTED == 0x06u);
    CHECK(!pl_uc_class_valid(3) && pl_uc_class_unknown(3) && pl_uc_class_unknown(255) && !pl_uc_class_unknown(2) && !pl_uc_class_unknown(0));
    // Downgrade: committed=3 -> UAC2, nothing written, any number of boots.
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = 3}, .existing = true};
    for (int i = 0; i < 4; i++) {
        pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC1);
        CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write && !b.trial_boot);
    }
    CHECK(f.writes == 0 && f.rec.committed == 3);
    // committed=3 with a pending trial of UAC1: still UAC2, no attempt spent.
    f.rec = (pl_uc_state_t){.committed = 3, .trial = PL_UC_CLASS_UAC1, .trial_attempts = 1};
    pl_uc_boot_t b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write && !b.trial_boot && f.writes == 0);
    // committed=UAC1, trial=3 pending: keeps the known committed class, never writes.
    f.rec = (pl_uc_state_t){.committed = PL_UC_CLASS_UAC1, .trial = 3, .trial_attempts = 0};
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && !b.write && !b.trial_boot && f.writes == 0);
    CHECK(f.rec.trial == 3);
    // Unknown class plus nonsense elsewhere is still corruption (pinned and rewritten).
    f.rec = (pl_uc_state_t){.committed = 3, .trial_attempts = PL_UC_MAX_ATTEMPTS + 1};
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && b.write);
    // committed=0 is nonsense, not a future class.
    f = (flash_t){.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = 0}, .existing = true};
    b = boot(&f, 0);
    CHECK(b.write && f.rec.committed == PL_UC_CLASS_UAC2);
    // A switch request for an unknown class changes nothing.
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    CHECK(!pl_uc_request_switch(&s, 3) && !pl_uc_request_switch(&s, 255) && s.trial == 0);
}

// l838.11: BLE op 27 guard, and a phone alternating requests cannot reboot-loop.
static void test_ble_switch_guard(void) {
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    uint32_t ok = PL_UC_BLE_MIN_UPTIME_MS;
    CHECK(pl_uc_ble_switch_refusal(&s, false, ok, false) == PL_UC_BLE_OK);
    CHECK(pl_uc_ble_switch_refusal(&s, false, ok - 1, false) == PL_UC_BLE_REFUSE_UPTIME);
    CHECK(pl_uc_ble_switch_refusal(&s, false, 0, false) == PL_UC_BLE_REFUSE_UPTIME);
    CHECK(pl_uc_ble_switch_refusal(&s, false, ok, true) == PL_UC_BLE_REFUSE_STREAMING);
    CHECK(pl_uc_ble_switch_refusal(&s, true, ok, false) == PL_UC_BLE_REFUSE_TRIAL);
    s.trial = PL_UC_CLASS_UAC1;
    CHECK(pl_uc_ble_switch_refusal(&s, false, ok, false) == PL_UC_BLE_REFUSE_TRIAL);
    // Alternating requests: each accepted switch reboots (uptime back to 0) and
    // leaves a trial, so back-to-back requests are always refused.
    pl_uc_state_t a = {.committed = PL_UC_CLASS_UAC2};
    uint32_t uptime = ok;
    int accepted = 0;
    for (int i = 0; i < 20; i++) {
        uint8_t cls = (i & 1) ? PL_UC_CLASS_UAC2 : PL_UC_CLASS_UAC1;
        if (pl_uc_ble_switch_refusal(&a, false, uptime, false) == PL_UC_BLE_OK && pl_uc_request_switch(&a, cls)) {
            accepted++;
            uptime = 0; // reboot
        } else {
            uptime += 1000; // phone retries a second later
        }
    }
    CHECK(accepted >= 1);
    CHECK(accepted <= 1 + 20 * 1000 / (int)PL_UC_BLE_MIN_UPTIME_MS);
    CHECK(accepted == 1); // the trial stays pending in this model, nothing else gets in
}

int main(void) {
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
