// Bead pico-link-l838.8: the transport-neutral iface-6 router's pure logic --
// the request decision table and the atomic mailbox claim.
//
// Build + run:
//   cc -std=c11 -pthread -I firmware/src firmware/tests/test_cfg_router_logic.c \
//      -o /tmp/test_cfg_router_logic && /tmp/test_cfg_router_logic
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>

#include "cfg_router_logic.h"

#define ESP_W 0x4553u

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
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP));
    // Claimed: nobody else gets in, and the superloop sees nothing yet.
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_IMPORT_PRESET));
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_IMPORT_PRESET));
    assert(!pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP));
    // Wrong owner cannot commit or abort it.
    assert(!pl_mbx_commit(&m, PL_CFG_XPORT_BLE, 3));
    assert(!pl_mbx_abort_owner(&m, PL_CFG_XPORT_BLE));
    assert(pl_mbx_commit(&m, PL_CFG_XPORT_USB, 3));
    assert(pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP) && !pl_mbx_pending_is(&m, PL_CFG_REQ_IMPORT_PRESET));
    assert(m.len == 3);
    // Pending: still held; abort_owner never touches it, drop_owner (reset) does.
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP));
    assert(!pl_mbx_abort_owner(&m, PL_CFG_XPORT_USB));
    assert(!pl_mbx_drop_owner(&m, PL_CFG_XPORT_BLE));
    assert(pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP));
    pl_mbx_release(&m);
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_IMPORT_PRESET));
    // An aborted claim frees the mailbox; a late commit then fails.
    assert(pl_mbx_abort_owner(&m, PL_CFG_XPORT_BLE));
    assert(!pl_mbx_commit(&m, PL_CFG_XPORT_BLE, 1));
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP));
    assert(pl_mbx_drop_owner(&m, PL_CFG_XPORT_USB)); // bus reset mid-fill
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP));
    assert(pl_mbx_commit(&m, PL_CFG_XPORT_USB, 9));
    assert(pl_mbx_drop_owner(&m, PL_CFG_XPORT_USB)); // bus reset drops a pending one (old behaviour)
    assert(!pl_mbx_pending_is(&m, PL_CFG_REQ_HOST_OP));
    assert(atomic_load(&g_depth) == 0);
}

// Two "IRQ" threads race the claim. A winner holds the buffer for a while;
// no two may ever hold it at once.
static pl_mbx_t g_m;
static atomic_int g_holders;
static atomic_int g_max_holders;
static atomic_int g_wins[2];

static void *hammer(void *arg) {
    pl_cfg_transport_t me = (pl_cfg_transport_t)(intptr_t)arg;
    for (int i = 0; i < 200000; i++) {
        if (pl_mbx_try_claim(&g_m, me, PL_CFG_REQ_HOST_OP)) {
            int h = atomic_fetch_add(&g_holders, 1) + 1;
            int mx = atomic_load(&g_max_holders);
            while (h > mx && !atomic_compare_exchange_weak(&g_max_holders, &mx, h)) {
            }
            atomic_fetch_add(&g_wins[me], 1);
            atomic_fetch_sub(&g_holders, 1);
            if (i & 1) {
                assert(pl_mbx_commit(&g_m, me, 1));
                pl_mbx_release(&g_m);
            } else {
                assert(pl_mbx_abort_owner(&g_m, me));
            }
        }
    }
    return NULL;
}

static void test_claim_race(void) {
    pl_mbx_init(&g_m);
    pthread_t t[2];
    pthread_create(&t[0], NULL, hammer, (void *)(intptr_t)PL_CFG_XPORT_USB);
    pthread_create(&t[1], NULL, hammer, (void *)(intptr_t)PL_CFG_XPORT_BLE);
    pthread_join(t[0], NULL);
    pthread_join(t[1], NULL);
    // Ran, and claims actually happened (a zero here is "never ran").
    assert(atomic_load(&g_wins[0]) + atomic_load(&g_wins[1]) > 1000);
    assert(atomic_load(&g_max_holders) == 1);
    assert(g_m.state == PL_MBX_FREE);
    assert(atomic_load(&g_depth) == 0);
    printf("claim race: usb wins=%d ble wins=%d max holders=%d\n", atomic_load(&g_wins[0]), atomic_load(&g_wins[1]),
           atomic_load(&g_max_holders));
}

int main(void) {
    test_decide();
    test_clamp();
    test_mailbox_states();
    test_claim_race();
    puts("test_cfg_router_logic: ok");
    return 0;
}
