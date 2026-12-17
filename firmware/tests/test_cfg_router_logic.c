// Bead pico-link-l838.8: the transport-neutral iface-6 router's pure logic --
// the request decision table and the atomic mailbox claim.
//
// Build + run:
//   cc -std=c11 -pthread -I firmware/src firmware/tests/test_cfg_router_logic.c \
//      -o /tmp/test_cfg_router_logic && /tmp/test_cfg_router_logic
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sched.h>
#include <stdio.h>
#include <string.h>

#include "cfg_router_logic.h"

#define ESP_W 0x4553u
#define T0 1000ull

// The "interrupt disable": a global mutex stands in for it on the host, and
// counts balanced use.
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static atomic_int g_depth;

uint32_t pl_cfg_irq_save(void) {
    pthread_mutex_lock(&g_lock);
    atomic_fetch_add(&g_depth, 1);
    return 0;
}
void pl_cfg_irq_restore(uint32_t s) {
    (void)s;
    atomic_fetch_sub(&g_depth, 1);
    pthread_mutex_unlock(&g_lock);
}

static pl_cfg_action_t dec(uint8_t r, pl_cfg_dir_t d, uint16_t v, uint16_t l, bool esp) {
    return pl_cfg_decide(r, d, v, l, esp, ESP_W);
}

static void test_decide(void) {
    // IN requests: served IN, stalled OUT.
    struct { uint8_t r; pl_cfg_action_t a; } in[] = {
        {PL_CFG_REQ_GET_STATUS, PL_CFG_ACT_GET_STATUS},   {PL_CFG_REQ_GET_INFO, PL_CFG_ACT_GET_INFO},
        {PL_CFG_REQ_GET_LIBRARY, PL_CFG_ACT_GET_LIBRARY}, {PL_CFG_REQ_GET_RADIO, PL_CFG_ACT_GET_RADIO},
        {PL_CFG_REQ_GET_BACKUP, PL_CFG_ACT_GET_BACKUP},   {PL_CFG_REQ_GET_OP_STATUS, PL_CFG_ACT_GET_OP_STATUS},
        {PL_CFG_REQ_GET_TELEMETRY, PL_CFG_ACT_GET_TELEMETRY},
    };
    // l838.22.17: the BLE-local APPROVAL request is never a router request, over any transport.
    for (int d = 0; d < 2; d++) {
        for (int e = 0; e < 2; e++) {
            assert(dec(PL_CFG_REQ_BLE_APPROVAL, d ? PL_CFG_DIR_IN : PL_CFG_DIR_OUT, 0, 8, e) == PL_CFG_ACT_STALL);
            assert(dec(PL_CFG_REQ_BLE_APPROVAL, d ? PL_CFG_DIR_IN : PL_CFG_DIR_OUT, 1, 0, e) == PL_CFG_ACT_STALL);
        }
    }
    for (unsigned i = 0; i < sizeof(in) / sizeof(in[0]); i++) {
        assert(dec(in[i].r, PL_CFG_DIR_IN, PL_TELEMETRY_PAGE_HOME, 64, true) == in[i].a);
        assert(dec(in[i].r, PL_CFG_DIR_OUT, PL_TELEMETRY_PAGE_HOME, 64, true) == PL_CFG_ACT_STALL);
    }
    // Telemetry: only page 0 (low byte of wValue).
    assert(dec(PL_CFG_REQ_GET_TELEMETRY, PL_CFG_DIR_IN, 1, 64, true) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_GET_TELEMETRY, PL_CFG_DIR_IN, 0x0100, 64, true) == PL_CFG_ACT_GET_TELEMETRY);
    // Mailbox OUT: wLength 1..1024, OUT only.
    assert(dec(PL_CFG_REQ_IMPORT_PRESET, PL_CFG_DIR_OUT, 0, 1, true) == PL_CFG_ACT_OUT_IMPORT);
    assert(dec(PL_CFG_REQ_IMPORT_PRESET, PL_CFG_DIR_OUT, 0, PL_CONFIG_MAILBOX_LEN, true) == PL_CFG_ACT_OUT_IMPORT);
    assert(dec(PL_CFG_REQ_IMPORT_PRESET, PL_CFG_DIR_OUT, 0, 0, true) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_IMPORT_PRESET, PL_CFG_DIR_OUT, 0, PL_CONFIG_MAILBOX_LEN + 1, true) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_IMPORT_PRESET, PL_CFG_DIR_IN, 0, 8, true) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_HOST_OP, PL_CFG_DIR_OUT, 0, 5, true) == PL_CFG_ACT_OUT_HOST_OP);
    assert(dec(PL_CFG_REQ_HOST_OP, PL_CFG_DIR_OUT, 0, 0, true) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_HOST_OP, PL_CFG_DIR_IN, 0, 5, true) == PL_CFG_ACT_STALL);
    // ENTER_ESP_UPDATER: allowed flag, wLength 0, magic wValue, OUT.
    assert(dec(PL_CFG_REQ_ENTER_ESP_UPDATER, PL_CFG_DIR_OUT, ESP_W, 0, true) == PL_CFG_ACT_ENTER_ESP_UPDATER);
    assert(dec(PL_CFG_REQ_ENTER_ESP_UPDATER, PL_CFG_DIR_OUT, ESP_W, 0, false) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_ENTER_ESP_UPDATER, PL_CFG_DIR_OUT, ESP_W + 1, 0, true) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_ENTER_ESP_UPDATER, PL_CFG_DIR_OUT, ESP_W, 1, true) == PL_CFG_ACT_STALL);
    assert(dec(PL_CFG_REQ_ENTER_ESP_UPDATER, PL_CFG_DIR_IN, ESP_W, 0, true) == PL_CFG_ACT_STALL);
    // Everything else stalls, both directions.
    for (int r = 0; r < 256; r++) {
        if (r >= 1 && r <= 0x0A) {
            continue;
        }
        assert(dec((uint8_t)r, PL_CFG_DIR_IN, 0, 8, true) == PL_CFG_ACT_STALL);
        assert(dec((uint8_t)r, PL_CFG_DIR_OUT, 0, 8, true) == PL_CFG_ACT_STALL);
    }
}

static void test_clamp(void) {
    assert(pl_cfg_clamp_reply(100, 64, 1536) == 64);
    assert(pl_cfg_clamp_reply(10, 64, 1536) == 10);
    assert(pl_cfg_clamp_reply(2000, 4096, 1536) == 1536);
    assert(pl_cfg_clamp_reply(0, 64, 1536) == 0);
}

static void test_mailbox_states(void) {
    pl_mbx_t m;
    pl_mbx_init(&m);
    assert(!pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP));
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0));
    // Claimed: nobody else gets in, and the superloop sees nothing yet.
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_IMPORT_PRESET, T0));
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_IMPORT_PRESET, T0));
    assert(!pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP));
    // Wrong owner cannot commit or abort it.
    assert(!pl_mbx_commit(&m, PL_CFG_XPORT_BLE, 3));
    assert(!pl_mbx_abort_owner(&m, PL_CFG_XPORT_BLE));
    assert(pl_mbx_commit(&m, PL_CFG_XPORT_USB, 3));
    assert(pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP) && !pl_mbx_pending_is(&m, PL_CFG_REQ_IMPORT_PRESET));
    uint16_t plen = 0;
    uint32_t gen = 0;
    assert(!pl_mbx_pending_begin(&m, PL_CFG_REQ_IMPORT_PRESET, &plen, &gen));
    assert(pl_mbx_pending_begin(&m, PL_CFG_REQ_HOST_OP, &plen, &gen));
    assert(plen == 3);
    // Pending: still held; abort_owner never touches it, drop_owner (reset) does.
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0));
    assert(!pl_mbx_abort_owner(&m, PL_CFG_XPORT_USB));
    assert(!pl_mbx_drop_owner(&m, PL_CFG_XPORT_BLE));
    assert(pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP));
    assert(pl_mbx_release(&m, gen));
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_IMPORT_PRESET, T0));
    // An aborted claim frees the mailbox; a late commit then fails.
    assert(pl_mbx_abort_owner(&m, PL_CFG_XPORT_BLE));
    assert(!pl_mbx_commit(&m, PL_CFG_XPORT_BLE, 1));
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0));
    assert(pl_mbx_drop_owner(&m, PL_CFG_XPORT_USB)); // bus reset mid-fill
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0));
    assert(pl_mbx_commit(&m, PL_CFG_XPORT_USB, 9));
    assert(pl_mbx_drop_owner(&m, PL_CFG_XPORT_USB)); // bus reset drops a pending one (old behaviour)
    assert(!pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP));
    assert(atomic_load(&g_depth) == 0);
}

// Release is conditional: a stale release (reset dropped the request, then a
// new claimant took the mailbox) must not free the new claimant's request.
static void test_release_conditional(void) {
    pl_mbx_t m;
    pl_mbx_init(&m);
    uint16_t len;
    uint32_t gen;
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0));
    assert(pl_mbx_commit(&m, PL_CFG_XPORT_USB, 4));
    assert(pl_mbx_pending_begin(&m, PL_CFG_REQ_HOST_OP, &len, &gen));
    assert(pl_mbx_drop_owner(&m, PL_CFG_XPORT_USB)); // bus reset while superloop is mid-op
    // Release against FREE is a no-op.
    assert(!pl_mbx_release(&m, gen) && m.state == PL_MBX_FREE);
    // BLE claims; stale release must not free the CLAIMED mailbox.
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0));
    assert(!pl_mbx_release(&m, gen) && m.state == PL_MBX_CLAIMED && m.owner == PL_CFG_XPORT_BLE);
    // ... nor the PENDING one (different generation).
    assert(pl_mbx_commit(&m, PL_CFG_XPORT_BLE, 7));
    assert(!pl_mbx_release(&m, gen) && m.state == PL_MBX_PENDING && m.len == 7);
    uint32_t gen2;
    assert(pl_mbx_pending_begin(&m, PL_CFG_REQ_HOST_OP, &len, &gen2) && gen2 != gen);
    assert(pl_mbx_release(&m, gen2) && m.state == PL_MBX_FREE);
    assert(atomic_load(&g_depth) == 0);
}

// An abandoned OUT (CLAIMED, never committed) is taken over after the timeout,
// but never before, and a PENDING mailbox is never stolen.
// br0j.1: progress refresh keeps a slowly filled claim alive, only for its owner.
static void test_claim_refresh(void) {
    pl_mbx_t m;
    pl_mbx_init(&m);
    assert(!pl_mbx_refresh(&m, PL_CFG_XPORT_BLE, T0)); // FREE: nothing to refresh
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0));
    assert(!pl_mbx_refresh(&m, PL_CFG_XPORT_USB, T0 + 1000)); // not the owner
    assert(pl_mbx_refresh(&m, PL_CFG_XPORT_BLE, T0 + 4000000ull));
    // 4 s after the refresh, 8 s after the claim: still not takeable.
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0 + 8000000ull));
    assert(pl_mbx_refresh(&m, PL_CFG_XPORT_BLE, T0 + 100)); // a stale clock never moves it back
    assert(m.claim_us == T0 + 4000000ull);
    // Without further progress it is taken over PL_MBX_CLAIM_TIMEOUT_US after the last refresh.
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0 + 4000000ull + PL_MBX_CLAIM_TIMEOUT_US + 1));
}

static void test_claim_timeout(void) {
    pl_mbx_t m;
    pl_mbx_init(&m);
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_IMPORT_PRESET, T0));
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0 + PL_MBX_CLAIM_TIMEOUT_US));
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0 + PL_MBX_CLAIM_TIMEOUT_US + 1));
    assert(m.owner == PL_CFG_XPORT_BLE && m.kind == PL_CFG_REQ_HOST_OP);
    assert(!pl_mbx_commit(&m, PL_CFG_XPORT_USB, 1)); // the abandoned owner lost it
    assert(pl_mbx_commit(&m, PL_CFG_XPORT_BLE, 1));
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0 + 100 * PL_MBX_CLAIM_TIMEOUT_US));
    // A caller that sampled the clock before a newer claim must not steal it (unsigned wrap).
    pl_mbx_init(&m);
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_IMPORT_PRESET, T0 + 200));
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0 + 100));
    assert(m.owner == PL_CFG_XPORT_USB);
}

// Two "IRQ" threads race the claim, released together by a barrier. The winner
// holds the claim across a spin so the loser's attempt lands inside it; any
// non-atomic claim lets both in and `overlaps` goes non-zero. Overlap is
// detected by an independent atomic occupancy counter, not by mbx state.
//
// Mutation check: compile with -DPL_TEST_BROKEN_CLAIM to replace the atomic
// claim with an unlocked check-then-set (with a yield between check and set);
// this test MUST then fail. See the run notes in the bead.
#ifdef PL_TEST_BROKEN_CLAIM
static bool claim(pl_mbx_t *m, pl_cfg_transport_t o) {
    if (m->state == PL_MBX_FREE) {
        sched_yield();
        m->owner = (uint8_t)o;
        m->state = PL_MBX_CLAIMED;
        return true;
    }
    return false;
}
#else
static bool claim(pl_mbx_t *m, pl_cfg_transport_t o) { return pl_mbx_try_claim(m, o, PL_CFG_REQ_HOST_OP, T0); }
#endif

#define ROUNDS 20000
static pl_mbx_t g_m;
// macOS has no pthread_barrier: a spinning sense barrier (spinning, not
// condvar-waking, so both threads leave it within nanoseconds of each other).
typedef struct {
    atomic_int count;
    atomic_int sense;
} spin_barrier_t;
static spin_barrier_t g_bar;
static void barrier_wait(spin_barrier_t *b) {
    int my = atomic_load(&b->sense);
    if (atomic_fetch_add(&b->count, 1) == 1) {
        atomic_store(&b->count, 0);
        atomic_store(&b->sense, !my);
    } else {
        while (atomic_load(&b->sense) == my) {
        }
    }
}
static atomic_int g_occupants;
static atomic_int g_overlaps;
static atomic_int g_wins[2];
static atomic_int g_both_tried; // rounds where the loser was refused while the winner held it

static void *racer(void *arg) {
    pl_cfg_transport_t me = (pl_cfg_transport_t)(intptr_t)arg;
    for (int r = 0; r < ROUNDS; r++) {
        barrier_wait(&g_bar); // both start the round together
        if (claim(&g_m, me)) {
            if (atomic_fetch_add(&g_occupants, 1) != 0) {
                atomic_fetch_add(&g_overlaps, 1);
            }
            atomic_fetch_add(&g_wins[me], 1);
            for (volatile int s = 0; s < 2000; s++) { // hold the claim across a spin
            }
            atomic_fetch_sub(&g_occupants, 1);
            if (r & 1) {
                (void)pl_mbx_commit(&g_m, me, 1);
                uint16_t len;
                uint32_t gen;
                if (pl_mbx_pending_begin(&g_m, PL_CFG_REQ_HOST_OP, &len, &gen)) {
                    (void)pl_mbx_release(&g_m, gen);
                }
            } else {
                (void)pl_mbx_abort_owner(&g_m, me);
            }
        } else {
            atomic_fetch_add(&g_both_tried, 1);
        }
        barrier_wait(&g_bar); // round over; mailbox is FREE again
        if (me == PL_CFG_XPORT_USB) {
            g_m.state = PL_MBX_FREE; // broken variant may leave it wedged; reset between rounds
        }
        barrier_wait(&g_bar);
    }
    return NULL;
}

static void test_claim_race(void) {
    pl_mbx_init(&g_m);
    pthread_t t[2];
    pthread_create(&t[0], NULL, racer, (void *)(intptr_t)PL_CFG_XPORT_USB);
    pthread_create(&t[1], NULL, racer, (void *)(intptr_t)PL_CFG_XPORT_BLE);
    pthread_join(t[0], NULL);
    pthread_join(t[1], NULL);
    int w0 = atomic_load(&g_wins[0]), w1 = atomic_load(&g_wins[1]);
    int refused = atomic_load(&g_both_tried);
    printf("claim race: usb wins=%d ble wins=%d refused=%d overlaps=%d\n", w0, w1, refused, atomic_load(&g_overlaps));
    // The test actually raced: every round had a winner, and in a healthy
    // run exactly one loser (refused == ROUNDS means every round contended).
    assert(w0 + w1 >= ROUNDS);
    assert(refused > ROUNDS / 2); // contention happened in most rounds
    // Both threads must win some rounds, or the barrier degenerated into one
    // thread running ahead (the failure mode of the previous version).
    assert(w0 > ROUNDS / 20 && w1 > ROUNDS / 20);
    assert(atomic_load(&g_overlaps) == 0);
    assert(atomic_load(&g_depth) == 0);
}

static void test_info_esp_fields(void) {
    uint8_t st = 99, len = 99, out[32];
    char ver[32];
    memset(ver, 'x', sizeof(ver)); // junk must never leak where state != OK
    pl_cfg_info_esp_fields(false, PL_CFG_ESP_VER_OK, ver, &st, &len, out);
    assert(st == 0 && len == 0);
    for (int i = 0; i < 32; i++) assert(out[i] == 0);
    memset(out, 0xAA, sizeof(out));
    pl_cfg_info_esp_fields(true, PL_CFG_ESP_VER_UNKNOWN, ver, &st, &len, out);
    assert(st == 1 && len == 0);
    for (int i = 0; i < 32; i++) assert(out[i] == 0);
    memset(out, 0xAA, sizeof(out));
    pl_cfg_info_esp_fields(true, PL_CFG_ESP_VER_NO_BANNER, ver, &st, &len, out);
    assert(st == 3 && len == 0);
    for (int i = 0; i < 32; i++) assert(out[i] == 0);
    // unknown state value reads as "not reported"
    pl_cfg_info_esp_fields(true, 7, ver, &st, &len, out);
    assert(st == 3 && len == 0);
    // OK: exact length, zero padded, nothing after the NUL copied
    memset(ver, 'z', sizeof(ver));
    memcpy(ver, "pl-ctrl 1.1.0 b3000000 sco1", 28); // includes the NUL (len 27)
    memset(out, 0xAA, sizeof(out));
    pl_cfg_info_esp_fields(true, PL_CFG_ESP_VER_OK, ver, &st, &len, out);
    assert(st == 2 && len == 27);
    assert(memcmp(out, "pl-ctrl 1.1.0 b3000000 sco1", 27) == 0);
    for (int i = 27; i < 32; i++) assert(out[i] == 0);
    // 31 chars copied whole; byte 31 stays 0 even if the source is unterminated
    memset(ver, 'q', sizeof(ver));
    pl_cfg_info_esp_fields(true, PL_CFG_ESP_VER_OK, ver, &st, &len, out);
    assert(st == 2 && len == 31);
    for (int i = 0; i < 31; i++) assert(out[i] == 'q');
    assert(out[31] == 0);
}

// l838.22.4: a phone can only turn Phone control Off. The guard looks at transport, op and
// body only, so On over BLE is refused in every state: enabled, and inside the Off drop
// window (setting already Off, link still up).
static void test_ble_phone_control_guard(void) {
    const uint8_t on[5] = {1, PL_CFG_HOST_OP_SET_PHONE_CONTROL, 7, 0, 1};
    const uint8_t off[5] = {1, PL_CFG_HOST_OP_SET_PHONE_CONTROL, 7, 0, 0};
    const uint8_t bad[5] = {1, PL_CFG_HOST_OP_SET_PHONE_CONTROL, 7, 0, 2};
    const uint8_t other[5] = {1, PL_CFG_HOST_OP_SET_USB_HIDE, 7, 0, 1};
    for (int state = 0; state < 2; state++) { // 0 = enabled, 1 = Off drop pending: same answer
        assert(pl_cfg_ble_phone_control_refused(PL_CFG_XPORT_BLE, on, 5));
        assert(pl_cfg_ble_phone_control_refused(PL_CFG_XPORT_BLE, bad, 5));
        assert(pl_cfg_ble_phone_control_refused(PL_CFG_XPORT_BLE, on, 4)); // no body: refused
        assert(!pl_cfg_ble_phone_control_refused(PL_CFG_XPORT_BLE, off, 5));
        assert(!pl_cfg_ble_phone_control_refused(PL_CFG_XPORT_USB, on, 5));
        assert(!pl_cfg_ble_phone_control_refused(PL_CFG_XPORT_BLE, other, 5));
        assert(!pl_cfg_ble_phone_control_refused(PL_CFG_XPORT_BLE, on, 1));
    }
}

int main(void) {
    test_ble_phone_control_guard();
    test_decide();
    test_clamp();
    test_mailbox_states();
    test_release_conditional();
    test_claim_timeout();
    test_claim_refresh();
    test_claim_race();
    test_info_esp_fields();
    puts("test_cfg_router_logic: ok");
    return 0;
}
