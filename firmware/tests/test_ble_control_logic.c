// Bead pico-link-l838.3: pure logic of the BLE control transport -- frame
// reassembly/fragmentation, hello, the security gate, the advertising decision,
// the connection-parameter plan, and the router's per-transport allow list.
//
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_ble_control_logic.c \
//      -o /tmp/test_ble_control_logic && /tmp/test_ble_control_logic
#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "ble_control_logic.h"

// cfg_router_logic.h wants the critical section; single-threaded here.
uint32_t pl_cfg_irq_save(void) { return 0; }
void pl_cfg_irq_restore(uint32_t s) { (void)s; }

#define T0 1000ull

static uint16_t mk_first(uint8_t *f, uint8_t flags, uint8_t tag, uint8_t req, uint8_t dir, uint16_t wv, uint16_t len,
                         const uint8_t *pl, uint16_t n) {
    f[0] = flags | PL_BLE_F_FIRST; f[1] = tag; f[2] = req; f[3] = dir;
    f[4] = (uint8_t)wv; f[5] = (uint8_t)(wv >> 8); f[6] = (uint8_t)len; f[7] = (uint8_t)(len >> 8);
    if (n) memcpy(f + 8, pl, n);
    return (uint16_t)(8 + n);
}

static void test_rx_in(void) {
    pl_ble_rx_t rx; pl_ble_rx_reset(&rx);
    uint8_t f[32];
    uint16_t n = mk_first(f, PL_BLE_F_LAST, 7, PL_CFG_REQ_GET_TELEMETRY, 1, 0, 300, NULL, 0);
    pl_ble_rx_step_t s = pl_ble_rx_feed(&rx, f, n, T0);
    assert(s.kind == PL_BLE_RX_START && s.dir == PL_CFG_DIR_IN && s.tag == 7 && s.length == 300 && s.last);
    assert(!rx.active);
    // IN with payload, or without LAST, is malformed.
    n = mk_first(f, PL_BLE_F_LAST, 7, 3, 1, 0, 300, (uint8_t[]){1}, 1);
    assert(pl_ble_rx_feed(&rx, f, n, T0).kind == PL_BLE_RX_ERROR);
    n = mk_first(f, 0, 7, 3, 1, 0, 300, NULL, 0);
    assert(pl_ble_rx_feed(&rx, f, n, T0).status == PL_BLE_ST_BAD_FRAME);
    // Short frames, unknown flag bits, bad dir.
    assert(pl_ble_rx_feed(&rx, f, 1, T0).kind == PL_BLE_RX_ERROR);
    assert(pl_ble_rx_feed(&rx, f, 5, T0).kind == PL_BLE_RX_ERROR); // FIRST needs 8
    f[0] = 0x80 | PL_BLE_F_FIRST; assert(pl_ble_rx_feed(&rx, f, 8, T0).kind == PL_BLE_RX_ERROR);
    n = mk_first(f, PL_BLE_F_LAST, 7, 3, 2, 0, 0, NULL, 0);
    assert(pl_ble_rx_feed(&rx, f, n, T0).kind == PL_BLE_RX_ERROR);
}

static void test_rx_out_fragments(void) {
    pl_ble_rx_t rx; pl_ble_rx_reset(&rx);
    uint8_t pl[10]; for (int i = 0; i < 10; i++) pl[i] = (uint8_t)(0x40 + i);
    uint8_t f[40];
    uint16_t n = mk_first(f, 0, 9, PL_CFG_REQ_HOST_OP, 0, 0, 10, pl, 4);
    pl_ble_rx_step_t s = pl_ble_rx_feed(&rx, f, n, T0);
    assert(s.kind == PL_BLE_RX_START && !s.last && s.data_len == 4 && s.data_off == 0 && rx.active);
    // middle
    f[0] = 0; f[1] = 9; memcpy(f + 2, pl + 4, 3);
    s = pl_ble_rx_feed(&rx, f, 5, T0 + 10);
    assert(s.kind == PL_BLE_RX_MORE && !s.last && s.data_off == 4 && s.data_len == 3);
    // wrong tag
    f[0] = PL_BLE_F_LAST; f[1] = 8; memcpy(f + 2, pl + 7, 3);
    s = pl_ble_rx_feed(&rx, f, 5, T0 + 20);
    assert(s.kind == PL_BLE_RX_ERROR && s.abort_claim);
    assert(!rx.active);
    // redo, finish
    n = mk_first(f, 0, 9, PL_CFG_REQ_HOST_OP, 0, 0, 10, pl, 7);
    pl_ble_rx_feed(&rx, f, n, T0);
    f[0] = PL_BLE_F_LAST; f[1] = 9; memcpy(f + 2, pl + 7, 3);
    s = pl_ble_rx_feed(&rx, f, 5, T0 + 5);
    assert(s.kind == PL_BLE_RX_MORE && s.last && s.data_off == 7 && !rx.active);
    // continuation with nothing active
    assert(pl_ble_rx_feed(&rx, f, 5, T0).kind == PL_BLE_RX_ERROR);
    // overrun: LAST flagged but bytes missing, and too many bytes
    n = mk_first(f, 0, 1, 6, 0, 0, 10, pl, 4);
    pl_ble_rx_feed(&rx, f, n, T0);
    f[0] = PL_BLE_F_LAST; f[1] = 1;
    assert(pl_ble_rx_feed(&rx, f, 5, T0).kind == PL_BLE_RX_ERROR); // 4+3 != 10
    n = mk_first(f, 0, 1, 6, 0, 0, 10, pl, 4);
    pl_ble_rx_feed(&rx, f, n, T0);
    f[0] = 0; f[1] = 1;
    assert(pl_ble_rx_feed(&rx, f, 2 + 8, T0).kind == PL_BLE_RX_ERROR); // 4+8 > 10
    // single-fragment OUT
    n = mk_first(f, PL_BLE_F_LAST, 2, 6, 0, 0, 3, pl, 3);
    s = pl_ble_rx_feed(&rx, f, n, T0);
    assert(s.kind == PL_BLE_RX_START && s.last && !rx.active);
    // FIRST announcing more than it holds but flagged LAST
    n = mk_first(f, PL_BLE_F_LAST, 2, 6, 0, 0, 5, pl, 3);
    assert(pl_ble_rx_feed(&rx, f, n, T0).kind == PL_BLE_RX_ERROR);
}

static void test_rx_cancel_and_timeout(void) {
    pl_ble_rx_t rx; pl_ble_rx_reset(&rx);
    uint8_t pl[10] = {0}, f[40];
    uint16_t n = mk_first(f, 0, 1, 6, 0, 0, 10, pl, 4);
    pl_ble_rx_feed(&rx, f, n, T0);
    // A new FIRST while one is unfinished cancels it and says so.
    n = mk_first(f, PL_BLE_F_LAST, 2, 3, 1, 0, 50, NULL, 0);
    pl_ble_rx_step_t s = pl_ble_rx_feed(&rx, f, n, T0 + 1);
    assert(s.kind == PL_BLE_RX_START && s.abort_claim && !rx.active);
    // Timeout: a continuation after PL_BLE_RX_TIMEOUT_US is refused (BUSY) and the
    // reassembly dropped -- the router may have given the mailbox away by 5 s.
    n = mk_first(f, 0, 1, 6, 0, 0, 10, pl, 4);
    pl_ble_rx_feed(&rx, f, n, T0);
    f[0] = 0; f[1] = 1;
    s = pl_ble_rx_feed(&rx, f, 5, T0 + PL_BLE_RX_TIMEOUT_US + 1);
    assert(s.kind == PL_BLE_RX_ERROR && s.status == PL_BLE_ST_BUSY && s.abort_claim && !rx.active);
    assert(PL_BLE_RX_TIMEOUT_US < PL_MBX_CLAIM_TIMEOUT_US);
}

// I2: every fragment inside the per-fragment timeout, but the total from the first
// fragment past PL_BLE_RX_TOTAL_US: refused (the router may have given the mailbox
// away at 5 s from claim).
static void test_rx_total_time(void) {
    // br0j.1: the total is progress-based (the router claim is refreshed per
    // fragment), so it may exceed the claim timeout; the per-fragment bound may not.
    assert(PL_BLE_RX_TIMEOUT_US < PL_MBX_CLAIM_TIMEOUT_US);
    assert(PL_BLE_RX_TOTAL_US > PL_BLE_RX_TIMEOUT_US);
    pl_ble_rx_t rx; pl_ble_rx_reset(&rx);
    uint8_t pl[40] = {0}, f[40];
    uint16_t n = mk_first(f, 0, 1, 6, 0, 0, 20, pl, 4);
    pl_ble_rx_feed(&rx, f, n, T0);
    f[0] = 0; f[1] = 1;
    // A slow link: a 4-byte fragment every 3 s (700 B over 1.9 s round trips) --
    // 12 s total is fine, every fragment inside the per-fragment bound.
    pl_ble_rx_step_t s;
    for (int i = 1; i <= 3; i++) {
        s = pl_ble_rx_feed(&rx, f, 6, T0 + (uint64_t)i * 3000000ull);
        assert(s.kind == PL_BLE_RX_MORE);
    }
    // Past the hard cap, with the last fragment only 3 s old: per-fragment check
    // passes, the total must not.
    s = pl_ble_rx_feed(&rx, f, 6, T0 + PL_BLE_RX_TOTAL_US + 1);
    assert(s.kind == PL_BLE_RX_ERROR && s.status == PL_BLE_ST_BUSY && s.abort_claim && !rx.active);
    // A phone that trickles past the cap in 3 s steps is cut off.
    pl_ble_rx_reset(&rx);
    n = mk_first(f, 0, 2, 6, 0, 0, 40, pl, 4);
    pl_ble_rx_feed(&rx, f, n, T0);
    f[0] = 0; f[1] = 2;
    uint64_t t = T0;
    int accepted = 0;
    for (;;) {
        t += 3000000ull;
        s = pl_ble_rx_feed(&rx, f, 3, t); // 1-byte fragments
        if (s.kind != PL_BLE_RX_MORE) break;
        accepted++;
    }
    assert(accepted == 10 && s.status == PL_BLE_ST_BUSY); // 30 s accepted, 33 s not (> cap)
}

static void test_tx(void) {
    uint8_t payload[600];
    for (int i = 0; i < 600; i++) payload[i] = (uint8_t)i;
    pl_ble_tx_t tx; pl_ble_tx_cancel(&tx);
    uint8_t out[PL_BLE_MAX_FRAG];
    // Single fragment.
    pl_ble_tx_start(&tx, 5, PL_BLE_ST_OK, payload, 100, T0);
    uint16_t n = pl_ble_tx_build(&tx, out, 244);
    assert(n == 105 && out[0] == (PL_BLE_F_FIRST | PL_BLE_F_LAST) && out[1] == 5 && out[2] == 0);
    assert(out[3] == 100 && out[4] == 0 && out[5] == 0);
    assert(pl_ble_tx_ack(&tx) && !tx.active);
    assert(pl_ble_tx_build(&tx, out, 244) == 0);
    // Multi fragment: 600 bytes at 244 = 239 + 242 + 119.
    pl_ble_tx_start(&tx, 6, PL_BLE_ST_OK, payload, 600, T0);
    n = pl_ble_tx_build(&tx, out, 244);
    assert(n == 244 && out[0] == PL_BLE_F_FIRST && out[3] == (600 & 0xFF) && out[4] == (600 >> 8));
    assert(memcmp(out + 5, payload, 239) == 0);
    // A failed send rebuilds the same fragment.
    uint8_t again[PL_BLE_MAX_FRAG];
    assert(pl_ble_tx_build(&tx, again, 244) == 244 && memcmp(again, out, 244) == 0);
    assert(!pl_ble_tx_ack(&tx));
    n = pl_ble_tx_build(&tx, out, 244);
    assert(n == 244 && out[0] == 0 && out[1] == 6 && memcmp(out + 2, payload + 239, 242) == 0);
    assert(!pl_ble_tx_ack(&tx));
    n = pl_ble_tx_build(&tx, out, 244);
    assert(n == 2 + 119 && out[0] == PL_BLE_F_LAST && memcmp(out + 2, payload + 481, 119) == 0);
    assert(pl_ble_tx_ack(&tx));
    // Status-only response (OUT ack / error).
    pl_ble_tx_start(&tx, 1, PL_BLE_ST_USB_ONLY, NULL, 0, T0);
    n = pl_ble_tx_build(&tx, out, 244);
    assert(n == 5 && out[0] == (PL_BLE_F_FIRST | PL_BLE_F_LAST) && out[2] == PL_BLE_ST_USB_ONLY && out[3] == 0);
    assert(pl_ble_tx_ack(&tx));
    // Small MTU: 20-byte fragments, 1035 B library = reassembles exactly.
    static uint8_t lib[1035]; for (int i = 0; i < 1035; i++) lib[i] = (uint8_t)(i * 7);
    static uint8_t got[1035]; uint16_t gl = 0, frags = 0;
    pl_ble_tx_start(&tx, 2, PL_BLE_ST_OK, lib, 1035, T0);
    while (tx.active) {
        n = pl_ble_tx_build(&tx, out, pl_ble_max_frag(23));
        assert(n <= 20);
        uint16_t hdr = frags == 0 ? 5 : 2;
        memcpy(got + gl, out + hdr, n - hdr); gl = (uint16_t)(gl + n - hdr);
        frags++;
        pl_ble_tx_ack(&tx);
    }
    assert(gl == 1035 && memcmp(got, lib, 1035) == 0 && frags == 1 + (1035 - 15 + 17) / 18);
    // Expiry.
    pl_ble_tx_start(&tx, 3, PL_BLE_ST_OK, payload, 600, T0);
    assert(!pl_ble_tx_expired(&tx, T0 + PL_BLE_TX_TIMEOUT_US));
    assert(pl_ble_tx_expired(&tx, T0 + PL_BLE_TX_TIMEOUT_US + 1));
}

static void test_hello_gate_adv(void) {
    uint8_t h[PL_BLE_HELLO_LEN];
    pl_ble_hello_encode(h, 517, PL_BLE_HELLO_BONDED | PL_BLE_HELLO_SLOTS_FULL, 300, 4);
    assert(h[0] == 1 && h[1] == 244 && h[2] == 0 && h[3] == 5 && h[4] == (300 & 0xFF) && h[5] == (300 >> 8) && h[6] == 4 && h[7] == 0);
    pl_ble_hello_encode(h, 23, 0, 0, 0);
    assert(h[1] == 20);
    pl_ble_hello_encode(h, 100, 0, 0, 0);
    assert(h[1] == 97);
    // Security gate: encrypted AND bonded, or dev flag.
    assert(!pl_ble_link_authorised(false, false, false));
    assert(!pl_ble_link_authorised(true, false, false)); // encrypted but not bonded
    assert(!pl_ble_link_authorised(false, true, false));
    assert(pl_ble_link_authorised(true, true, false));
    assert(pl_ble_link_authorised(false, false, true));
    // Advertising.
    assert(pl_ble_adv_decide(0, false, false, false) == PL_BLE_ADV_OFF);  // nobody bonded: no airtime
    assert(pl_ble_adv_decide(1, false, false, false) == PL_BLE_ADV_SLOW);
    assert(pl_ble_adv_decide(0, true, false, false) == PL_BLE_ADV_FAST);
    assert(pl_ble_adv_decide(2, true, false, false) == PL_BLE_ADV_FAST);
    assert(pl_ble_adv_decide(2, true, true, false) == PL_BLE_ADV_OFF);    // connected
    assert(pl_ble_adv_decide(2, true, false, true) == PL_BLE_ADV_OFF);    // inquiry
    // The advertised UUID is the .gatt service UUID, byte-reversed.
    const uint8_t le[16] = PL_BLE_SERVICE_UUID_LE;
    const uint8_t be[16] = {0x64,0x2d,0x02,0x1e,0x28,0xdb,0x47,0xd5,0xa8,0x28,0x64,0xfb,0xf7,0x02,0xca,0x54};
    for (int i = 0; i < 16; i++) assert(le[i] == be[15 - i]);
}

#define S 1000000ull // 1 s in us

// Fresh link at the phone's own interval, authorised, not streaming.
static void fresh(pl_ble_params_t *p, uint16_t itv) {
    memset(p, 0xA5, sizeof(*p)); // on_connect must reset everything
    pl_ble_params_on_connect(p, T0, itv);
}

static void test_params(void) {
    pl_ble_params_t p;
    pl_ble_params_t z; memset(&z, 0, sizeof(z));
    assert(pl_ble_params_tick(&z, T0, true, false) == PL_BLE_PARAMS_NONE); // no link
    // P0: not authorised -> nothing, state untouched, target stays NONE.
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, false, false) == PL_BLE_PARAMS_NONE);
    assert(pl_ble_params_tick(&p, T0 + 20 * S, false, true) == PL_BLE_PARAMS_NONE);
    assert(p.target == PL_BLE_TGT_NONE && p.state == PL_BLE_PARAMS_NEED_L2CAP);

    // P1: authorised, idle, phone at a slow interval -> ask for fast at once.
    fresh(&p, 300);
    assert(pl_ble_params_tick(&p, T0, true, false) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(p.target == PL_BLE_TGT_FAST);
    pl_ble_conn_params_t c = pl_ble_params_current(&p);
    assert(c.itv_min == 24 && c.itv_max == 40 && c.latency == 0 && c.timeout == 400);
    assert(!pl_ble_params_slowed(&p));
    assert(pl_ble_params_tick(&p, T0 + 1000, true, false) == PL_BLE_PARAMS_NONE);
    pl_ble_params_on_interval(&p, 36, T0 + S);
    assert(p.state == PL_BLE_PARAMS_SETTLED && p.n_upd_us == 1 && p.n_upd_phone == 0);
    assert(pl_ble_params_tick(&p, T0 + 20 * S, true, false) == PL_BLE_PARAMS_NONE);

    // Fresh link already fast (Android's own 7.5 ms / 30 ms): nothing to ask.
    fresh(&p, 24);
    assert(pl_ble_params_tick(&p, T0, true, false) == PL_BLE_PARAMS_NONE);
    assert(p.target == PL_BLE_TGT_FAST && p.state == PL_BLE_PARAMS_SETTLED && p.n_l2cap == 0);
    // Idle: the phone moves the link slower than P1: accept, never fight.
    pl_ble_params_on_interval(&p, 100, T0 + 10 * S);
    assert(pl_ble_params_tick(&p, T0 + 11 * S, true, false) == PL_BLE_PARAMS_NONE);
    pl_ble_params_on_interval(&p, 300, T0 + 12 * S);
    assert(pl_ble_params_tick(&p, T0 + 13 * S, true, false) == PL_BLE_PARAMS_NONE && p.n_upd_phone == 2);

    // P2: streaming (priming counts) goes to the audio interval at the first tick.
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(p.target == PL_BLE_TGT_STREAM && pl_ble_params_slowed(&p));
    c = pl_ble_params_current(&p);
    assert(c.itv_min == 240 && c.itv_max == 300 && c.latency == 0 && c.timeout == 600);
    pl_ble_params_on_interval(&p, 288, T0 + S);
    assert(p.state == PL_BLE_PARAMS_SETTLED);
    // Fresh link already slow while streaming: nothing to ask.
    fresh(&p, 288);
    assert(pl_ble_params_tick(&p, T0, true, true) == PL_BLE_PARAMS_NONE && p.state == PL_BLE_PARAMS_SETTLED);

    // Hysteresis: leave P2 only after 3 s of not streaming; a flap restarts the clock.
    uint64_t t = T0;
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, t, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    pl_ble_params_on_interval(&p, 300, t + 1);
    t += 5 * S;
    assert(pl_ble_params_tick(&p, t, true, false) == PL_BLE_PARAMS_NONE); // idle clock starts
    t += 2 * S;
    assert(pl_ble_params_tick(&p, t, true, false) == PL_BLE_PARAMS_NONE && p.target == PL_BLE_TGT_STREAM);
    assert(pl_ble_params_tick(&p, t + 100000, true, true) == PL_BLE_PARAMS_NONE); // streaming again
    t += 3 * S;
    assert(pl_ble_params_tick(&p, t, true, false) == PL_BLE_PARAMS_NONE && p.target == PL_BLE_TGT_STREAM); // clock restarted
    t += PL_BLE_FAST_HOLD_US - 1;
    assert(pl_ble_params_tick(&p, t, true, false) == PL_BLE_PARAMS_NONE && p.target == PL_BLE_TGT_STREAM);
    t += 1;
    assert(pl_ble_params_tick(&p, t, true, false) == PL_BLE_PARAMS_SEND_L2CAP && p.target == PL_BLE_TGT_FAST);
    assert(!pl_ble_params_slowed(&p));
    pl_ble_params_on_interval(&p, 36, t + S);
    // Streaming starts again: P2 at once, but not within 2 s of the last request.
    assert(pl_ble_params_tick(&p, t + S + 100, true, true) == PL_BLE_PARAMS_NONE); // gap
    assert(pl_ble_params_tick(&p, t + 2 * S, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(p.target == PL_BLE_TGT_STREAM);

    // A change during an outstanding request waits ...
    fresh(&p, 300);
    assert(pl_ble_params_tick(&p, T0, true, false) == PL_BLE_PARAMS_SEND_L2CAP); // P1 outstanding
    // ... for P2 it does not: streaming pre-empts once the 2 s gap is up.
    assert(pl_ble_params_tick(&p, T0 + S, true, true) == PL_BLE_PARAMS_NONE); // gap not ok
    assert(p.target == PL_BLE_TGT_FAST);
    // The link is still slow, so P2 is already satisfied; the in-flight P1 request
    // landing is then a phone speed-up and is re-asked (counted).
    assert(pl_ble_params_tick(&p, T0 + 2 * S, true, true) == PL_BLE_PARAMS_NONE);
    assert(p.target == PL_BLE_TGT_STREAM && p.state == PL_BLE_PARAMS_SETTLED);
    pl_ble_params_on_interval(&p, 36, T0 + 3 * S);
    assert(p.state == PL_BLE_PARAMS_NEED_L2CAP && p.reasks == 1);
    assert(pl_ble_params_tick(&p, T0 + 3 * S, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    // The reverse (P2 -> P1 while a P2 request is outstanding) waits for it.
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(pl_ble_params_tick(&p, T0 + 2 * S, true, false) == PL_BLE_PARAMS_NONE);
    assert(pl_ble_params_tick(&p, T0 + 2 * S + 50, true, false) == PL_BLE_PARAMS_NONE);
    assert(p.target == PL_BLE_TGT_STREAM && p.state == PL_BLE_PARAMS_WAIT_L2CAP);

    // Ladder: silence -> LL after 3 s -> give up at 10 s.
    fresh(&p, 300);
    assert(pl_ble_params_tick(&p, T0, true, false) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(pl_ble_params_tick(&p, T0 + PL_BLE_PARAM_LL_AFTER_US, true, false) == PL_BLE_PARAMS_NONE);
    assert(pl_ble_params_tick(&p, T0 + PL_BLE_PARAM_LL_AFTER_US + 1, true, false) == PL_BLE_PARAMS_SEND_LL);
    assert(pl_ble_params_tick(&p, T0 + 5 * S, true, false) == PL_BLE_PARAMS_NONE && p.state == PL_BLE_PARAMS_WAIT_LL);
    assert(pl_ble_params_tick(&p, T0 + PL_BLE_PARAM_GIVEUP_US + 5 * S, true, false) == PL_BLE_PARAMS_NONE);
    assert(p.state == PL_BLE_PARAMS_GAVE_UP && !p.guard); // idle give-up is not the audio guard
    assert(pl_ble_params_tick(&p, T0 + 99 * S, true, false) == PL_BLE_PARAMS_NONE);
    // L2CAP refusal falls through to LL (still honouring the 2 s request gap).
    fresh(&p, 300);
    assert(pl_ble_params_tick(&p, T0, true, false) == PL_BLE_PARAMS_SEND_L2CAP);
    pl_ble_params_on_l2cap_result(&p, false);
    assert(pl_ble_params_tick(&p, T0 + 100, true, false) == PL_BLE_PARAMS_NONE);
    assert(pl_ble_params_tick(&p, T0 + 2 * S, true, false) == PL_BLE_PARAMS_SEND_LL);
    assert(p.n_l2cap == 1 && p.n_ll == 1);

    // Phone speeds a P2 link up: re-ask twice per 30 s, then hold off + guard.
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    pl_ble_params_on_interval(&p, 300, T0 + S);
    t = T0 + 10 * S;
    pl_ble_params_on_interval(&p, 6, t);                 // phone goes fast (GATT work)
    assert(p.state == PL_BLE_PARAMS_NEED_L2CAP && p.reasks == 1);
    assert(pl_ble_params_tick(&p, t, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    pl_ble_params_on_interval(&p, 300, t + S);
    t += 5 * S;
    pl_ble_params_on_interval(&p, 6, t);
    assert(p.state == PL_BLE_PARAMS_NEED_L2CAP && p.reasks == 2);
    assert(pl_ble_params_tick(&p, t, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    pl_ble_params_on_interval(&p, 300, t + S);
    t += 5 * S;
    pl_ble_params_on_interval(&p, 6, t);                 // third time inside 30 s: cap
    assert(p.state == PL_BLE_PARAMS_HOLDOFF && p.guard && p.n_reask == 2);
    uint64_t g = t;
    assert(pl_ble_params_tick(&p, g + 4 * S, true, true) == PL_BLE_PARAMS_NONE);
    // Still fast and streaming > 5 s after the cap: drop the link, once.
    assert(pl_ble_params_tick(&p, g + PL_BLE_REFUSE_DROP_US + 1, true, true) == PL_BLE_PARAMS_DROP_LINK);
    assert(pl_ble_params_tick(&p, g + PL_BLE_REFUSE_DROP_US + 300000, true, true) == PL_BLE_PARAMS_NONE);
    assert(p.n_guard_drop == 1);
    // After the hold-off it asks again, with a fresh re-ask budget.
    assert(pl_ble_params_tick(&p, g + PL_BLE_HOLDOFF_US, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(p.reasks == 0);
    // The re-ask window also resets after 30 s of calm.
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    pl_ble_params_on_interval(&p, 300, T0 + S);
    for (int i = 0; i < 4; i++) {                        // one speed-up every 31 s never hits the cap
        t = T0 + (uint64_t)(i + 1) * 31 * S;
        pl_ble_params_on_interval(&p, 6, t);
        assert(p.state == PL_BLE_PARAMS_NEED_L2CAP);
        assert(pl_ble_params_tick(&p, t, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
        pl_ble_params_on_interval(&p, 300, t + S);
    }
    assert(!p.guard);
    // Phone never accepts P2 (ladder gave up while streaming): guard drops the link.
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(pl_ble_params_tick(&p, T0 + 4 * S, true, true) == PL_BLE_PARAMS_SEND_LL);
    assert(pl_ble_params_tick(&p, T0 + 12 * S, true, true) == PL_BLE_PARAMS_NONE && p.state == PL_BLE_PARAMS_GAVE_UP && p.guard);
    assert(pl_ble_params_tick(&p, T0 + 12 * S + PL_BLE_REFUSE_DROP_US + 1, true, true) == PL_BLE_PARAMS_DROP_LINK);
    // ... but not once streaming stopped (the guard only protects audio).
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(pl_ble_params_tick(&p, T0 + 4 * S, true, true) == PL_BLE_PARAMS_SEND_LL);
    assert(pl_ble_params_tick(&p, T0 + 12 * S, true, true) == PL_BLE_PARAMS_NONE && p.guard);
    assert(pl_ble_params_tick(&p, T0 + 30 * S, true, false) == PL_BLE_PARAMS_NONE); // not streaming 18 s
    assert(pl_ble_params_tick(&p, T0 + 31 * S, true, false) == PL_BLE_PARAMS_NONE);

    // BLEPRM override pins the request; any answer settles it; clear re-adopts policy.
    fresh(&p, 36);
    assert(pl_ble_params_tick(&p, T0, true, false) == PL_BLE_PARAMS_NONE); // fast already
    pl_ble_conn_params_t o = {160, 160, 4, 600};
    pl_ble_params_set_override(&p, o);
    c = pl_ble_params_current(&p);
    assert(c.itv_min == 160 && c.latency == 4);
    assert(pl_ble_params_tick(&p, T0 + 100, true, true) == PL_BLE_PARAMS_SEND_L2CAP); // at once, streaming ignored
    pl_ble_params_on_interval(&p, 160, T0 + S);
    assert(p.state == PL_BLE_PARAMS_SETTLED);
    pl_ble_params_on_interval(&p, 6, T0 + 2 * S);                    // phone fights: not re-asked
    assert(pl_ble_params_tick(&p, T0 + 9 * S, true, true) == PL_BLE_PARAMS_NONE && p.n_reask == 0);
    pl_ble_params_clear_override(&p);
    assert(pl_ble_params_tick(&p, T0 + 20 * S, true, true) == PL_BLE_PARAMS_SEND_L2CAP);
    assert(p.target == PL_BLE_TGT_STREAM && pl_ble_params_current(&p).itv_min == 240);

    // Disconnect resets (and drops the override).
    pl_ble_params_on_disconnect(&p);
    assert(pl_ble_params_tick(&p, T0 + 99 * S, true, true) == PL_BLE_PARAMS_NONE && !p.ovr);

    // Constants: P2 is the soak-validated regime, P1 is Android's balanced range.
    assert(PL_BLE_STREAM_ITV_MIN >= PL_BLE_SLOW_ITV_UNITS && PL_BLE_STREAM_ITV_MAX == 300);
    assert(PL_BLE_STREAM_LATENCY == 0 && PL_BLE_FAST_LATENCY == 0);
    assert(PL_BLE_FAST_ITV_MAX < PL_BLE_SLOW_ITV_UNITS);
    // Supervision timeout (10 ms units) > 2 * itv_max (1.25 ms) * (lat + 1), per spec.
    assert(PL_BLE_STREAM_TIMEOUT * 10 > 2 * PL_BLE_STREAM_ITV_MAX * 5 / 4 * (PL_BLE_STREAM_LATENCY + 1));
    assert(PL_BLE_FAST_TIMEOUT * 10 > 2 * PL_BLE_FAST_ITV_MAX * 5 / 4 * (PL_BLE_FAST_LATENCY + 1));
    // Request fragments (<= 6) fit the OUT cap at the audio interval's worst round trip.
    assert(PL_BLE_RX_TIMEOUT_US > 2 * 375000ull * 2);
}

static void test_rtt(void) {
    pl_ble_rtt_t r; memset(&r, 0, sizeof(r));
    assert(pl_ble_rtt_pct(&r, 50) == 0 && pl_ble_rtt_pct(&r, 95) == 0);
    for (uint32_t i = 1; i <= 100; i++) pl_ble_rtt_add(&r, i * 10); // ring keeps the last 32: 690..1000
    assert(r.count == PL_BLE_RTT_N);
    assert(pl_ble_rtt_pct(&r, 50) == 840 && pl_ble_rtt_pct(&r, 95) == 990 && pl_ble_rtt_pct(&r, 100) == 1000);
    pl_ble_rtt_t one; memset(&one, 0, sizeof(one));
    pl_ble_rtt_add(&one, 7);
    assert(pl_ble_rtt_pct(&one, 50) == 7 && pl_ble_rtt_pct(&one, 95) == 7);
}

static void test_hello_slowed(void) {
    uint8_t h[PL_BLE_HELLO_LEN];
    pl_ble_params_t p; fresh(&p, 36);
    (void)pl_ble_params_tick(&p, T0, true, true);
    uint8_t st = PL_BLE_HELLO_BONDED | (pl_ble_params_slowed(&p) ? PL_BLE_HELLO_SLOWED : 0);
    pl_ble_hello_encode(h, 247, st, 300, 0);
    assert(h[3] == 0x09 && PL_BLE_HELLO_SLOWED == 8 && h[6] == 0);
}

static void test_allow_list(void) {
    // USB serves everything.
    for (int r = 1; r <= 10; r++) for (int op = 0; op < 40; op++) assert(pl_cfg_xport_allows(PL_CFG_XPORT_USB, (uint8_t)r, (uint8_t)op));
    // BLE: no backup read, no ESP updater entry.
    assert(!pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_GET_BACKUP, 0));
    assert(!pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_ENTER_ESP_UPDATER, 0));
    for (int r = 1; r <= 8; r++) assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, (uint8_t)r, 0));
    // BLE HOST_OPs: effects 1-6, pairing 7-13, settings 21-26 allowed; 14-20 refused, 27 allowed (guarded in C, l838.11).
    for (int op = 1; op <= 13; op++) assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, (uint8_t)op));
    for (int op = 14; op <= 20; op++) assert(!pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, (uint8_t)op));
    for (int op = 21; op <= 26; op++) assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, (uint8_t)op));
    assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, 27));
    assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, 28)); // l838.4's ops
    // dag6.6: op 30 (SET_USB_HIDE) is allowed over BLE, unguarded, and stays in the BLE op_mask.
    assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, PL_CFG_HOST_OP_SET_USB_HIDE));
    assert((pl_cfg_xport_op_mask(PL_CFG_XPORT_BLE, 1u << PL_CFG_HOST_OP_SET_USB_HIDE) >> PL_CFG_HOST_OP_SET_USB_HIDE) & 1u);
    assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, 200));
    // op_mask filtering.
    uint32_t all = 0x0FFFFFFEu; // ops 1..27
    uint32_t ble = pl_cfg_xport_op_mask(PL_CFG_XPORT_BLE, all);
    for (int op = 0; op < 32; op++) {
        bool in_ble = (ble >> op) & 1u;
        bool in_all = (all >> op) & 1u;
        bool denied = (op >= 14 && op <= 20);
        assert(in_ble == (in_all && !denied));
    }
    assert(pl_cfg_xport_op_mask(PL_CFG_XPORT_USB, all) == all);
    // Mask and allow list agree for every op.
    for (int op = 1; op < 32; op++)
        assert(((ble >> op) & 1u) == (((all >> op) & 1u) && pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, (uint8_t)op)));
}

// The claim race at the frame level: a BLE OUT that lost the mailbox answers BUSY
// and a later FIRST can claim it again (the shell resets rx on a lost claim).
static void test_claim_interplay(void) {
    pl_mbx_t m; pl_mbx_init(&m);
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_USB, PL_CFG_REQ_HOST_OP, T0));
    assert(!pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0 + 1)); // BUSY for BLE
    assert(pl_mbx_abort_owner(&m, PL_CFG_XPORT_USB));
    assert(pl_mbx_try_claim(&m, PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, T0 + 2));
    // BLE's own abort frees it, USB's abort does not touch BLE's claim.
    assert(!pl_mbx_abort_owner(&m, PL_CFG_XPORT_USB));
    assert(pl_mbx_abort_owner(&m, PL_CFG_XPORT_BLE));
}

// l838.4: the allow window, the pairing decision, the link watchdog.
static void test_window_and_policy(void) {
    pl_ble_window_t w = {0};
    assert(!w.open);
    pl_ble_window_open(&w, T0);
    assert(w.open && w.deadline_us == T0 + PL_BLE_WINDOW_US);
    assert(!pl_ble_window_tick(&w, T0 + PL_BLE_WINDOW_US - 1) && w.open);
    assert(pl_ble_window_tick(&w, T0 + PL_BLE_WINDOW_US) && !w.open);
    assert(!pl_ble_window_tick(&w, T0 + PL_BLE_WINDOW_US + 1)); // already closed: no second report
    // Re-pressing the button restarts the 60 s.
    pl_ble_window_open(&w, T0);
    pl_ble_window_open(&w, T0 + 30000000ull);
    assert(w.deadline_us == T0 + 30000000ull + PL_BLE_WINDOW_US);
    pl_ble_window_close(&w);
    assert(!w.open);

    assert(pl_ble_pair_decide(false, 0) == PL_BLE_PAIR_DECLINE_CLOSED);
    assert(pl_ble_pair_decide(false, 4) == PL_BLE_PAIR_DECLINE_CLOSED);
    for (uint8_t n = 0; n < PL_BLE_PHONE_MAX; n++) assert(pl_ble_pair_decide(true, n) == PL_BLE_PAIR_ACCEPT);
    assert(pl_ble_pair_decide(true, PL_BLE_PHONE_MAX) == PL_BLE_PAIR_DECLINE_FULL);
    assert(pl_ble_pair_decide_link(true, true, 0) == PL_BLE_PAIR_ACCEPT);
    assert(pl_ble_pair_decide_link(false, true, 0) == PL_BLE_PAIR_DECLINE_OTHER_LINK);
    assert(pl_ble_pair_decide_link(false, false, 4) == PL_BLE_PAIR_DECLINE_OTHER_LINK);
    assert(pl_ble_mtu_applies(true) && !pl_ble_mtu_applies(false));
    assert(pl_ble_can_open_window(3) && !pl_ble_can_open_window(4));
}

static void test_link_watchdog(void) {
    // Unauthorised: kept for the limit, dropped past it.
    assert(pl_ble_link_verdict(false, false, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(false, false, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US + 1) == PL_BLE_LINK_DROP_UNAUTH);
    // A pairing in progress gets the longer allowance, then is dropped too.
    assert(pl_ble_link_verdict(false, true, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US + 1) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(false, true, T0, T0, T0 + PL_BLE_PAIRING_LIMIT_US + 1) == PL_BLE_LINK_DROP_UNAUTH);
    // Activity does not rescue an unauthorised link.
    assert(pl_ble_link_verdict(false, false, T0, T0 + 9000000ull, T0 + PL_BLE_UNAUTH_LIMIT_US + 1) == PL_BLE_LINK_DROP_UNAUTH);
    // Authorised: the idle clock decides, the unauth clock is irrelevant.
    assert(pl_ble_link_verdict(true, false, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US * 5) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(true, false, T0, T0, T0 + PL_BLE_IDLE_LIMIT_US) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(true, false, T0, T0, T0 + PL_BLE_IDLE_LIMIT_US + 1) == PL_BLE_LINK_DROP_IDLE);
    assert(pl_ble_link_verdict(true, false, T0, T0 + 80000000ull, T0 + PL_BLE_IDLE_LIMIT_US + 1) == PL_BLE_LINK_KEEP);
    // A clock that reads earlier than the stamp never drops.
    assert(pl_ble_link_verdict(false, false, T0 + 5, T0, T0) == PL_BLE_LINK_KEEP);
    // Second connection.
    assert(pl_ble_accept_connection(false) && !pl_ble_accept_connection(true));
    // The security gate is unchanged: encrypted-but-unbonded is not enough.
    assert(!pl_ble_link_authorised(true, false, false) && pl_ble_link_authorised(true, true, false));
}

static void test_request_pairing(void) {
    assert(pl_ble_should_request_pairing(true, 0));
    assert(pl_ble_should_request_pairing(true, PL_BLE_PHONE_MAX - 1));
    assert(!pl_ble_should_request_pairing(true, PL_BLE_PHONE_MAX));
    assert(!pl_ble_should_request_pairing(false, 0));
}

int main(void) {
    test_rx_in();
    test_rx_out_fragments();
    test_rx_cancel_and_timeout();
    test_rx_total_time();
    test_tx();
    test_hello_gate_adv();
    test_params();
    test_rtt();
    test_hello_slowed();
    test_allow_list();
    test_claim_interplay();
    test_window_and_policy();
    test_link_watchdog();
    test_request_pairing();
    printf("test_ble_control_logic: all passed\n");
    return 0;
}
