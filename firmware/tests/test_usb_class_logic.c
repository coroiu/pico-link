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

// A class value this flavour does not know: 3 without Hi-res, 4 with it.
#define FUTURE_CLASS (PL_HIRES_USB ? 4u : 3u)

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
    CHECK(!pl_uc_request_switch(&s, FUTURE_CLASS));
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
    CHECK(PL_UC_MODES_SUPPORTED == (PL_HIRES_USB ? 0x0Eu : 0x06u));
    CHECK(pl_uc_class_valid(3) == (PL_HIRES_USB != 0) && pl_uc_class_unknown(3) == (PL_HIRES_USB == 0) && !pl_uc_class_valid(FUTURE_CLASS) && pl_uc_class_unknown(FUTURE_CLASS) && pl_uc_class_unknown(255) && !pl_uc_class_unknown(2) && !pl_uc_class_unknown(0));
    // Downgrade: committed=3 -> UAC2, nothing written, any number of boots.
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = FUTURE_CLASS}, .existing = true};
    for (int i = 0; i < 4; i++) {
        pl_uc_boot_t b = boot(&f, PL_UC_CLASS_UAC1);
        CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write && !b.trial_boot);
    }
    CHECK(f.writes == 0 && f.rec.committed == FUTURE_CLASS);
    // committed=3 with a pending trial of UAC1: still UAC2, no attempt spent.
    f.rec = (pl_uc_state_t){.committed = FUTURE_CLASS, .trial = PL_UC_CLASS_UAC1, .trial_attempts = 1};
    pl_uc_boot_t b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && !b.write && !b.trial_boot && f.writes == 0);
    // committed=UAC1, trial=3 pending: keeps the known committed class, never writes.
    f.rec = (pl_uc_state_t){.committed = PL_UC_CLASS_UAC1, .trial = FUTURE_CLASS, .trial_attempts = 0};
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && !b.write && !b.trial_boot && f.writes == 0);
    CHECK(f.rec.trial == FUTURE_CLASS);
    // Unknown class plus nonsense elsewhere is still corruption (pinned and rewritten).
    f.rec = (pl_uc_state_t){.committed = FUTURE_CLASS, .trial_attempts = PL_UC_MAX_ATTEMPTS + 1};
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC2 && b.write);
    // committed=0 is nonsense, not a future class.
    f = (flash_t){.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = 0}, .existing = true};
    b = boot(&f, 0);
    CHECK(b.write && f.rec.committed == PL_UC_CLASS_UAC2);
    // A switch request for an unknown class changes nothing.
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    CHECK(!pl_uc_request_switch(&s, FUTURE_CLASS) && !pl_uc_request_switch(&s, 255) && s.trial == 0);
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
        if (pl_uc_ble_switch_refusal(uptime) == PL_UC_BLE_OK && pl_uc_request_switch(&a, cls)) {
            accepted++;
            uptime = 0; // reboot
        } else {
            uptime += 1000; // phone retries a second later
        }
    }
    CHECK(accepted == 1); // 20 s of retries after the reboot: all refused
    // Asking for the committed class during a pending trial cancels it.
    CHECK(a.trial == PL_UC_CLASS_UAC1 && pl_uc_request_switch(&a, PL_UC_CLASS_UAC2) && a.trial == 0);
}


#if PL_HIRES_USB
// Hi-res (bead pico-link-f1rf.4): class 3 runs the whole trial machine.
static void test_hires(void) {
    CHECK(pl_uc_class_valid(PL_UC_CLASS_HIRES) && !pl_uc_class_unknown(PL_UC_CLASS_HIRES));
    CHECK((PL_UC_MODES_SUPPORTED & (1u << 3)) != 0 && (PL_UC_MODES_SUPPORTED & 0x06u) == 0x06u);
    // A virgin store never starts in Hi-res, whatever the default asks for.
    flash_t v = {0};
    CHECK(boot(&v, PL_UC_CLASS_HIRES).use_class == PL_UC_CLASS_UAC2);
    // Request from UAC2: a trial, not a commit.
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2};
    CHECK(pl_uc_request_switch(&s, PL_UC_CLASS_HIRES) && s.trial == PL_UC_CLASS_HIRES && s.committed == PL_UC_CLASS_UAC2);
    // Trial boot, then the host's audio-class request commits it.
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = s, .existing = true};
    pl_uc_boot_t b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_HIRES && b.trial_boot && b.write && f.rec.trial_attempts == 1);
    CHECK(pl_uc_commit(&f.rec) && f.rec.committed == PL_UC_CLASS_HIRES && f.rec.trial == 0 && f.rec.last_result == PL_UC_RESULT_COMMITTED);
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_HIRES && !b.trial_boot && !b.write); // committed Hi-res boots Hi-res
    // Committed Hi-res: asking for it again is a no-op; asking for UAC2 is a trial back.
    CHECK(!pl_uc_request_switch(&f.rec, PL_UC_CLASS_HIRES));
    CHECK(pl_uc_request_switch(&f.rec, PL_UC_CLASS_UAC2) && f.rec.trial == PL_UC_CLASS_UAC2);
    CHECK(pl_uc_request_switch(&f.rec, PL_UC_CLASS_HIRES) && f.rec.trial == 0); // asking for the committed class cancels

    // Two failed tries revert to the previous class (the host never bound the 96 kHz set).
    f = (flash_t){.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_UAC1, .trial = PL_UC_CLASS_HIRES}, .existing = true};
    for (unsigned i = 1; i <= PL_UC_MAX_ATTEMPTS; i++) {
        b = boot(&f, 0);
        CHECK(b.use_class == PL_UC_CLASS_HIRES && b.trial_boot && f.rec.trial_attempts == i);
    }
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_UAC1 && !b.trial_boot && f.rec.trial == 0 && f.rec.last_result == PL_UC_RESULT_REVERTED);
    CHECK(f.rec.committed == PL_UC_CLASS_UAC1);
    // Write failure on the counting write: a trial boot is not run uncounted.
    pl_uc_state_t stored = {.committed = PL_UC_CLASS_UAC2, .trial = PL_UC_CLASS_HIRES};
    b = pl_uc_boot_decide(PL_UC_REC_VALID, &stored, true, 0);
    CHECK(b.trial_boot);
    pl_uc_boot_write_failed(&b, &stored, true);
    CHECK(!b.trial_boot && b.use_class == PL_UC_CLASS_UAC2);

    // Schema preserve: a class beyond Hi-res (4) is never rewritten and never run.
    f = (flash_t){.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_HIRES, .trial = 4}, .existing = true};
    b = boot(&f, 0);
    CHECK(b.use_class == PL_UC_CLASS_HIRES && !b.write && f.writes == 0 && f.rec.trial == 4);
    CHECK(!pl_uc_request_switch(&s, 4) && !pl_uc_request_switch(&s, 255));
    // GET_INFO fields carry 3 as-is.
    uint8_t out[4];
    pl_uc_state_t h = {.committed = PL_UC_CLASS_HIRES, .trial = PL_UC_CLASS_UAC2};
    pl_uc_info_fields(&h, PL_UC_CLASS_HIRES, out);
    CHECK(out[0] == 3 && out[1] == 3 && out[2] == 2);
}
#else
// Without PL_HIRES_USB the image is an "older firmware" for a record that holds 3:
// runs UAC2, never rewrites it, never accepts a request for it (test_unknown_class
// covers committed=3, trial=3 and the request; this adds the mask bit).
static void test_hires(void) {
    CHECK((PL_UC_MODES_SUPPORTED & (1u << 3)) == 0);
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .rec = {.committed = PL_UC_CLASS_UAC1, .trial = PL_UC_CLASS_HIRES}, .existing = true};
    for (int i = 0; i < 5; i++) {
        pl_uc_boot_t b = boot(&f, 0);
        CHECK(b.use_class == PL_UC_CLASS_UAC1 && !b.write && !b.trial_boot);
    }
    CHECK(f.writes == 0 && f.rec.trial == PL_UC_CLASS_HIRES);
}
#endif

// Bead pico-link-f1rf.6: the revert names the failed class (RAM only); an ack or a
// commit clears it; the stored record has no field for it.
static void test_last_trial(void) {
    pl_uc_state_t s = {.committed = PL_UC_CLASS_UAC2, .trial = PL_UC_CLASS_UAC1, .trial_attempts = PL_UC_MAX_ATTEMPTS};
    pl_uc_boot_t b = pl_uc_boot_decide(PL_UC_REC_VALID, &s, true, PL_UC_CLASS_UAC2);
    CHECK(b.next.last_result == PL_UC_RESULT_REVERTED && b.next.last_trial == PL_UC_CLASS_UAC1);
    CHECK(pl_uc_ack_result(&b.next) && b.next.last_trial == 0 && b.next.last_result == PL_UC_RESULT_NONE);
    // A normal boot (no revert) reports no failed trial.
    pl_uc_state_t ok = {.committed = PL_UC_CLASS_UAC2};
    b = pl_uc_boot_decide(PL_UC_REC_VALID, &ok, true, PL_UC_CLASS_UAC2);
    CHECK(b.next.last_trial == 0);
    pl_uc_state_t t = {.committed = PL_UC_CLASS_UAC2, .trial = PL_UC_CLASS_UAC1, .last_trial = 2};
    CHECK(pl_uc_commit(&t) && t.last_trial == 0);
}

// Crash-revert (bead pico-link-f1rf.10). Models boot_health.c's RAM record.
typedef struct { pl_uc_prev_boot_t ram; } ram_t;

// One boot: evaluate the previous record, decide the class, start a new record.
// `panic` = a panic record was pending at boot. Returns the decision.
#if PL_HIRES_USB
static pl_uc_boot_t crash_boot(ram_t *r, flash_t *f, bool panic, bool *revert_out) {
    pl_uc_crash_t c = pl_uc_crash_eval(&r->ram, panic);
    pl_uc_rec_kind_t k = !f->present ? PL_UC_REC_ABSENT : f->kind;
    pl_uc_boot_t b = pl_uc_boot_decide_crash(k, &f->rec, f->existing, PL_UC_CLASS_UAC2, c.revert);
    if (b.write) {
        f->present = true;
        f->kind = PL_UC_REC_VALID;
        f->rec = b.next;
        f->writes++;
    }
    r->ram.valid = true;
    r->ram.class_run = b.use_class;
    r->ram.early_crashes = c.revert ? 0 : c.early_crashes;
    r->ram.uptime_s = 0;
    if (revert_out) {
        *revert_out = c.revert;
    }
    return b;
}
#endif

static void test_crash_eval(void) {
    pl_uc_prev_boot_t p = {.valid = true, .class_run = PL_UC_CLASS_HIRES, .early_crashes = 0, .uptime_s = 5};
    pl_uc_crash_t c = pl_uc_crash_eval(&p, true);
    CHECK(c.early_crashes == 1 && !c.revert);
    p.early_crashes = 1;
    c = pl_uc_crash_eval(&p, true);
    CHECK(c.early_crashes == 2 && c.revert);
    // threshold: 59 s is early, 60 s is not
    p.uptime_s = PL_UC_CRASH_EARLY_S - 1u;
    CHECK(pl_uc_crash_eval(&p, true).revert);
    p.uptime_s = PL_UC_CRASH_EARLY_S;
    c = pl_uc_crash_eval(&p, true);
    CHECK(c.early_crashes == 0 && !c.revert);
    // clean reboot (no panic record): streak resets
    p.uptime_s = 5;
    c = pl_uc_crash_eval(&p, false);
    CHECK(c.early_crashes == 0 && !c.revert);
    // power cycle / unreadable RAM record: never counts, even with a panic scratch
    p.valid = false;
    c = pl_uc_crash_eval(&p, true);
    CHECK(c.early_crashes == 0 && !c.revert);
    p.valid = true;
    // previous boot was not Hi-res (or its class was never recorded)
    p.class_run = PL_UC_CLASS_UAC2;
    CHECK(!pl_uc_crash_eval(&p, true).revert && pl_uc_crash_eval(&p, true).early_crashes == 0);
    p.class_run = 0;
    CHECK(pl_uc_crash_eval(&p, true).early_crashes == 0);
    CHECK(pl_uc_crash_eval(0, true).early_crashes == 0);
    // saturates, never wraps
    p.class_run = PL_UC_CLASS_HIRES;
    p.early_crashes = 255;
    CHECK(pl_uc_crash_eval(&p, true).early_crashes == 255);
}

static void test_crash_revert_flow(void) {
#if PL_HIRES_USB
    flash_t f = {.present = true, .kind = PL_UC_REC_VALID, .existing = true, .rec = {.committed = PL_UC_CLASS_HIRES}};
    ram_t r = {0};
    bool rv = false;
    // First boot after flash/power-up: no RAM record, a panic scratch must not count.
    pl_uc_boot_t b = crash_boot(&r, &f, true, &rv);
    CHECK(!rv && b.use_class == PL_UC_CLASS_HIRES && !b.write);
    r.ram.uptime_s = 10; // crashed at 10 s
    b = crash_boot(&r, &f, true, &rv); // early crash 1
    CHECK(!rv && b.use_class == PL_UC_CLASS_HIRES && !b.write && r.ram.early_crashes == 1);
    r.ram.uptime_s = 20;
    b = crash_boot(&r, &f, true, &rv); // early crash 2 -> revert
    CHECK(rv && b.use_class == PL_UC_CLASS_UAC2 && b.write && f.writes == 1);
    CHECK(f.rec.committed == PL_UC_CLASS_UAC2 && f.rec.trial == 0 && f.rec.last_result == PL_UC_RESULT_REVERTED &&
          f.rec.last_trial == PL_UC_CLASS_HIRES && r.ram.early_crashes == 0);
    // And it stays reverted: the next crash cannot re-trigger it.
    r.ram.uptime_s = 5;
    b = crash_boot(&r, &f, true, &rv);
    CHECK(!rv && b.use_class == PL_UC_CLASS_UAC2 && f.writes == 1);

    // A crash after the threshold, a clean reboot in between, or a power cycle break the streak.
    f.rec = (pl_uc_state_t){.committed = PL_UC_CLASS_HIRES};
    f.writes = 0;
    memset(&r, 0, sizeof(r));
    crash_boot(&r, &f, false, &rv); // up as Hi-res
    r.ram.uptime_s = 10;
    crash_boot(&r, &f, true, &rv); // early 1
    r.ram.uptime_s = 600;
    crash_boot(&r, &f, true, &rv); // late crash: streak 0
    CHECK(r.ram.early_crashes == 0);
    r.ram.uptime_s = 10;
    crash_boot(&r, &f, true, &rv); // early 1 again
    r.ram.uptime_s = 10;
    crash_boot(&r, &f, false, &rv); // clean reboot (user/update): streak 0, no revert
    CHECK(!rv && r.ram.early_crashes == 0);
    r.ram.uptime_s = 10;
    crash_boot(&r, &f, true, &rv); // early 1
    memset(&r, 0, sizeof(r));      // power cycle: RAM record lost
    crash_boot(&r, &f, true, &rv);
    CHECK(!rv && f.rec.committed == PL_UC_CLASS_HIRES && f.writes == 0);

    // A pending trial is left to the trial machine, not the crash rule.
    pl_uc_state_t t = {.committed = PL_UC_CLASS_HIRES, .trial = PL_UC_CLASS_UAC1};
    b = pl_uc_boot_decide_crash(PL_UC_REC_VALID, &t, true, PL_UC_CLASS_UAC2, true);
    CHECK(b.trial_boot && b.use_class == PL_UC_CLASS_UAC1 && b.next.committed == PL_UC_CLASS_HIRES);
    // Committed UAC2 / UAC1 never reverted by the rule.
    pl_uc_state_t u = {.committed = PL_UC_CLASS_UAC2};
    b = pl_uc_boot_decide_crash(PL_UC_REC_VALID, &u, true, PL_UC_CLASS_UAC2, true);
    CHECK(!b.write && b.use_class == PL_UC_CLASS_UAC2 && b.next.last_result == 0);
#else
    // Without Hi-res a committed 3 is an unknown class: never rewritten, even when asked to revert.
    pl_uc_state_t s = {.committed = 3};
    pl_uc_boot_t b = pl_uc_boot_decide_crash(PL_UC_REC_VALID, &s, true, PL_UC_CLASS_UAC2, true);
    CHECK(!b.write && b.use_class == PL_UC_CLASS_UAC2);
#endif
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
    test_crash_eval();
    test_crash_revert_flow();
    printf("ok: %d checks\n", g_checks);
    return 0;
}
