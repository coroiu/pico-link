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
    pl_ble_hello_encode(h, 517, PL_BLE_HELLO_BONDED | PL_BLE_HELLO_SLOTS_FULL, 300, 4, 0);
    assert(h[0] == 1 && h[1] == 244 && h[2] == 0 && h[3] == 5 && h[4] == (300 & 0xFF) && h[5] == (300 >> 8) && h[6] == 4 && h[7] == 0);
    pl_ble_hello_encode(h, 23, 0, 0, 0, 0);
    assert(h[1] == 20);
    pl_ble_hello_encode(h, 100, 0, 0, 0, 0);
    assert(h[1] == 97);
    // l838.22.17: byte 7 carries the approval flags; the proto version is NOT bumped.
    pl_ble_hello_encode(h, 100, 0, 0, 0, PL_BLE_HELLO7_APPROVAL_GATE | PL_BLE_HELLO7_BONDED_UNAPPROVED);
    assert(h[7] == 3 && PL_BLE_HELLO7_APPROVAL_GATE == 1 && PL_BLE_HELLO7_BONDED_UNAPPROVED == 2 && h[0] == 1 && PL_BLE_PROTO == 1);
    // ATT gate (usable): encrypted AND bonded, or dev flag. Approval is not part of it.
    assert(!pl_ble_link_usable(false, false, false));
    assert(!pl_ble_link_usable(true, false, false)); // encrypted but not bonded
    assert(!pl_ble_link_usable(false, true, false));
    assert(pl_ble_link_usable(true, true, false));
    assert(pl_ble_link_usable(false, false, true));
    // RPC gate (authorised): usable AND approved, or dev flag.
    assert(!pl_ble_link_authorised(false, false, false, true));
    assert(!pl_ble_link_authorised(true, false, false, true));
    assert(!pl_ble_link_authorised(false, true, false, true));
    assert(!pl_ble_link_authorised(true, true, false, false)); // bonded, not approved
    assert(pl_ble_link_authorised(true, true, false, true));
    assert(pl_ble_link_authorised(false, false, true, false));
    // Advertising.
    // l838.22.3: advertise whenever Phone control is on, bonded or not.
    assert(pl_ble_adv_decide(true, false, false, false) == PL_BLE_ADV_SLOW);
    assert(pl_ble_adv_decide(true, true, false, false) == PL_BLE_ADV_FAST);
    assert(pl_ble_adv_decide(true, true, true, false) == PL_BLE_ADV_OFF);   // connected
    assert(pl_ble_adv_decide(true, true, false, true) == PL_BLE_ADV_OFF);   // inquiry
    assert(pl_ble_adv_decide(true, false, true, false) == PL_BLE_ADV_OFF);
    assert(pl_ble_adv_decide(true, false, false, true) == PL_BLE_ADV_OFF);
    assert(pl_ble_adv_decide(false, false, false, false) == PL_BLE_ADV_OFF); // Phone control off
    assert(pl_ble_adv_decide(false, true, false, false) == PL_BLE_ADV_OFF);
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
    pl_ble_hello_encode(h, 247, st, 300, 0, 0);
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
    // l838.22.4: op 31 (SET_PHONE_CONTROL) is allowed over BLE, unguarded, and stays in the BLE op_mask.
    assert(pl_cfg_xport_allows(PL_CFG_XPORT_BLE, PL_CFG_REQ_HOST_OP, PL_CFG_HOST_OP_SET_PHONE_CONTROL));
    assert((pl_cfg_xport_op_mask(PL_CFG_XPORT_BLE, 1u << PL_CFG_HOST_OP_SET_PHONE_CONTROL) >> PL_CFG_HOST_OP_SET_PHONE_CONTROL) & 1u);
    // Off: no advertising whatever the window or bonds say.
    assert(pl_ble_adv_decide(false, true, false, false) == PL_BLE_ADV_OFF);
    assert(pl_ble_adv_decide(true, false, false, false) == PL_BLE_ADV_SLOW);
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

    assert(pl_ble_mtu_applies(true) && !pl_ble_mtu_applies(false));
}

static void test_link_watchdog(void) {
    const pl_ble_link_class_t UB = PL_BLE_CLASS_UNBONDED, UA = PL_BLE_CLASS_UNAPPROVED, AP = PL_BLE_CLASS_APPROVED;
    assert(pl_ble_link_class(false, false) == UB && pl_ble_link_class(false, true) == UB);
    assert(pl_ble_link_class(true, false) == UA && pl_ble_link_class(true, true) == AP);
    // Unbonded: kept for the limit, dropped past it.
    assert(pl_ble_link_verdict(UB, false, false, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(UB, false, false, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US + 1) == PL_BLE_LINK_DROP_UNAUTH);
    // A pairing in progress gets the longer allowance, then is dropped too.
    assert(pl_ble_link_verdict(UB, true, false, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US + 1) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(UB, true, false, T0, T0, T0 + PL_BLE_PAIRING_LIMIT_US + 1) == PL_BLE_LINK_DROP_UNAUTH);
    // Activity does not rescue an unbonded link.
    assert(pl_ble_link_verdict(UB, false, false, T0, T0 + 9000000ull, T0 + PL_BLE_UNAUTH_LIMIT_US + 1) == PL_BLE_LINK_DROP_UNAUTH);
    // Bonded but unapproved (l838.22.17): 60 s after the bond / last request ended, none while pending.
    assert(PL_BLE_UNAPPROVED_LIMIT_US == 60 * S);
    assert(pl_ble_link_verdict(UA, false, false, T0, T0, T0 + 60 * S) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(UA, false, false, T0, T0, T0 + 60 * S + 1) == PL_BLE_LINK_DROP_UNAPPROVED);
    assert(pl_ble_link_verdict(UA, false, true, T0, T0, T0 + 600 * S) == PL_BLE_LINK_KEEP); // pending: kept
    assert(pl_ble_link_verdict(UA, false, false, T0 + 30 * S, T0, T0 + 60 * S + 1) == PL_BLE_LINK_KEEP); // clock restarted at a request's end
    assert(pl_ble_link_verdict(UA, false, false, T0 + 5, T0, T0) == PL_BLE_LINK_KEEP);
    // Approved: the idle clock decides, the other clocks are irrelevant.
    assert(pl_ble_link_verdict(AP, false, false, T0, T0, T0 + PL_BLE_UNAUTH_LIMIT_US * 5) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(AP, false, false, T0, T0, T0 + PL_BLE_IDLE_LIMIT_US) == PL_BLE_LINK_KEEP);
    assert(pl_ble_link_verdict(AP, false, false, T0, T0, T0 + PL_BLE_IDLE_LIMIT_US + 1) == PL_BLE_LINK_DROP_IDLE);
    assert(pl_ble_link_verdict(AP, false, false, T0, T0 + 80000000ull, T0 + PL_BLE_IDLE_LIMIT_US + 1) == PL_BLE_LINK_KEEP);
    // A clock that reads earlier than the stamp never drops.
    assert(pl_ble_link_verdict(UB, false, false, T0 + 5, T0, T0) == PL_BLE_LINK_KEEP);
    // Second connection.
    assert(pl_ble_accept_connection(false) && !pl_ble_accept_connection(true));
}

static void test_request_pairing(void) {
    // (enabled, window, cooldown). Four approved phones no longer stop it (l838.22.18).
    assert(pl_ble_should_request_pairing(true, true, false));
    assert(pl_ble_should_request_pairing(true, false, false));   // confirm possible, no window
    assert(!pl_ble_should_request_pairing(true, false, true));   // cooldown
    assert(pl_ble_should_request_pairing(true, true, true));     // a window still asks
    assert(!pl_ble_should_request_pairing(false, true, false));  // Phone control off
}

// Design 3 "Slot rule" + l838.22.18: pl_ble_pair_start_decide(live, enabled, window, other_unapproved, cooldown, known).
// There is no approved-count input: a full set of approved phones never refuses a new one.
static void test_pair_decision_table(void) {
    assert(pl_ble_pair_start_decide(false, true, true, false, false, false) == PL_BLE_START_DECLINE_OTHER_LINK);
    assert(pl_ble_pair_start_decide(false, false, false, true, true, false) == PL_BLE_START_DECLINE_OTHER_LINK); // first row wins
    assert(pl_ble_pair_start_decide(true, false, true, false, false, false) == PL_BLE_START_DECLINE_OFF);
    assert(pl_ble_pair_start_decide(true, false, true, false, false, true) == PL_BLE_START_DECLINE_OFF); // off beats known
    assert(pl_ble_pair_start_decide(true, true, false, false, false, false) == PL_BLE_START_ACCEPT);
    assert(pl_ble_pair_start_decide(true, true, false, true, false, false) == PL_BLE_START_REPLACE_UNAPPROVED);
    assert(pl_ble_pair_start_decide(true, true, false, false, true, false) == PL_BLE_START_DECLINE_COOLDOWN);
    assert(pl_ble_pair_start_decide(true, true, false, true, true, false) == PL_BLE_START_DECLINE_COOLDOWN);
    assert(pl_ble_pair_start_decide(true, true, true, false, true, false) == PL_BLE_START_ACCEPT); // window beats cooldown
    // A known identity re-pairs in place: never in cooldown. Another unapproved bond (a different
    // phone) is still replaced, so at most one unapproved bond survives.
    assert(pl_ble_pair_start_decide(true, true, false, false, false, true) == PL_BLE_START_ACCEPT);
    assert(pl_ble_pair_start_decide(true, true, false, false, true, true) == PL_BLE_START_ACCEPT);
    assert(pl_ble_pair_start_decide(true, true, false, true, true, true) == PL_BLE_START_REPLACE_UNAPPROVED);
    // hello CONFIRM_OK and the Security Request agree on "a pairing is possible" (approved only).
    assert(pl_ble_confirm_ok(true, false));
    assert(!pl_ble_confirm_ok(false, false));
    assert(!pl_ble_confirm_ok(true, true));
    assert(PL_BLE_HELLO_CONFIRM_OK == 0x10 && PL_BLE_HELLO_CONFIRM_PENDING == 0x20 && PL_BLE_HELLO_HEADLESS == 0x40);
    assert(PL_BLE_HELLO_PHONE_INITIATED == 0x80);
    uint8_t h[PL_BLE_HELLO_LEN];
    pl_ble_hello_encode(h, 23, PL_BLE_HELLO_CONFIRM_OK | PL_BLE_HELLO_HEADLESS | PL_BLE_HELLO_PHONE_INITIATED, 0, 0, 0);
    assert(h[3] == 0xD0);
}

// The load-bearing invariant: BTstack's le_device_db_add evicts the least-recently-used entry
// when the table is full, so at every pairing start that is allowed to proceed there must be an
// empty entry AFTER the replace rule ran. Swept over every state the rules can reach (approved
// 0..PHONE_MAX, unapproved 0..1, known or not, window or not), driving the real decision function.
static void test_bond_table_never_evicts_approved(void) {
    assert(PL_BLE_BOND_TABLE == 6 && PL_BLE_PHONE_MAX == 4);
    unsigned checked = 0;
    for (uint8_t approved = 0; approved <= PL_BLE_PHONE_MAX; approved++) {
        for (uint8_t unapproved = 0; unapproved <= 1; unapproved++) {
            for (int known = 0; known < 3; known++) { // 0 unknown, 1 known approved, 2 known unapproved
                if ((known == 1 && approved == 0) || (known == 2 && unapproved == 0)) continue;
                for (int window = 0; window < 2; window++) {
                    for (int cd = 0; cd < 2; cd++) {
                        // an unapproved bond other than the known phone's own
                        bool other_unapproved = unapproved > 0 && known != 2;
                        pl_ble_pair_start_t d = pl_ble_pair_start_decide(true, true, window, other_unapproved, cd, known != 0);
                        if (d != PL_BLE_START_ACCEPT && d != PL_BLE_START_REPLACE_UNAPPROVED) continue;
                        bool replacing = d == PL_BLE_START_REPLACE_UNAPPROVED;
                        // A new identity adds one entry; a known one rewrites its own.
                        if (known == 0) {
                            assert(pl_ble_table_has_free_entry(approved, unapproved, replacing));
                        }
                        // At most one unapproved bond remains afterwards (+ the pairing's own).
                        unsigned unapp_after = (replacing ? 0u : unapproved) + (known == 0 ? 1u : 0u) + (known == 1 ? 1u : 0u);
                        assert(unapp_after <= 1u);
                        checked++;
                    }
                }
            }
        }
    }
    assert(checked > 40);
    // The helper itself: a full table has no free entry; 4 approved + 1 unapproved + 1 spare is fine.
    assert(pl_ble_table_has_free_entry(4, 1, false));
    assert(!pl_ble_table_has_free_entry(5, 1, false));
    assert(!pl_ble_table_has_free_entry(4, 2, false));
    assert(pl_ble_table_has_free_entry(4, 2, true));
    // approved + unapproved never exceeds NVM - 1 with the cap and the one-unapproved rule.
    assert(PL_BLE_PHONE_MAX + 1 == PL_BLE_BOND_TABLE - 1);
    // Four approved phones: a stranger is still asked and still pairs (4 approved + 1 unapproved).
    assert(pl_ble_should_request_pairing(true, true, false) && pl_ble_confirm_ok(true, false));
    assert(pl_ble_table_has_free_entry(PL_BLE_PHONE_MAX, 1, false));
}

static void test_cooldown_timeline(void) {
    pl_ble_cooldown_t c;
    pl_ble_cooldown_reset(&c);
    uint64_t t = 1000ull * S;
    assert(!pl_ble_cooldown_active(&c, t));
    assert(PL_BLE_COOLDOWN_FREE == 3);
    pl_ble_cooldown_fail(&c, t);       // 1st: free
    assert(!pl_ble_cooldown_active(&c, t) && c.fails == 1);
    pl_ble_cooldown_fail(&c, t);       // 2nd: free
    assert(!pl_ble_cooldown_active(&c, t) && c.fails == 2);
    pl_ble_cooldown_fail(&c, t);       // 3rd: free
    assert(!pl_ble_cooldown_active(&c, t) && c.fails == 3);
    pl_ble_cooldown_fail(&c, t);       // 4th: 60 s
    assert(pl_ble_cooldown_active(&c, t) && c.until_us == t + 60 * S);
    assert(pl_ble_cooldown_active(&c, t + 60 * S - 1) && !pl_ble_cooldown_active(&c, t + 60 * S));
    // Each further failure doubles: 120, 240, 480, then the 600 s cap, and stays there.
    const uint64_t want[] = {120, 240, 480, 600, 600, 600};
    for (unsigned i = 0; i < sizeof(want) / sizeof(want[0]); i++) {
        t = c.until_us;
        pl_ble_cooldown_fail(&c, t);
        assert(c.until_us == t + want[i] * S);
    }
    // The count saturates rather than wrapping into "free" failures.
    for (int i = 0; i < 400; i++) pl_ble_cooldown_fail(&c, t);
    assert(c.fails == 255 && c.until_us == t + PL_BLE_COOLDOWN_MAX_US);
    // An accept (or an op 28 window) resets everything.
    pl_ble_cooldown_reset(&c);
    assert(!pl_ble_cooldown_active(&c, t) && c.fails == 0);
    pl_ble_cooldown_fail(&c, t);
    pl_ble_cooldown_fail(&c, t);
    pl_ble_cooldown_fail(&c, t);
    assert(!pl_ble_cooldown_active(&c, t));  // free again after the reset

    // Quiet reset: 10 min with no request clears the count; a running cooldown is not cut short.
    pl_ble_cooldown_reset(&c);
    t = 5000ull * S;
    pl_ble_cooldown_fail(&c, t);
    pl_ble_cooldown_fail(&c, t);
    pl_ble_cooldown_tick(&c, t + 599 * S);
    assert(c.fails == 2);
    pl_ble_cooldown_tick(&c, t + 600 * S);
    assert(c.fails == 0);
    pl_ble_cooldown_fail(&c, t);
    pl_ble_cooldown_fail(&c, t);
    pl_ble_cooldown_fail(&c, t);
    pl_ble_cooldown_fail(&c, t);  // cooldown until t+60
    pl_ble_cooldown_tick(&c, t + 30 * S);
    assert(c.fails == 4 && pl_ble_cooldown_active(&c, t + 30 * S));
    assert(pl_ble_cooldown_left_s(&c, t + 30 * S) == 30 && pl_ble_cooldown_left_s(&c, t + 30 * S + 1) == 30);
    assert(pl_ble_cooldown_left_s(&c, t + 60 * S) == 0);
    // Two slow failures that were each followed by a request keep their count.
    pl_ble_cooldown_reset(&c);
    pl_ble_cooldown_fail(&c, t);
    c.last_us = t + 590 * S; // a new request started at +590 s
    pl_ble_cooldown_tick(&c, t + 700 * S);
    assert(c.fails == 1);
}

static void test_confirm_generation_and_staleness(void) {
    pl_ble_confirm_t c;
    memset(&c, 0, sizeof(c));
    assert(pl_ble_confirm_gen(&c) == 0);
    assert(pl_ble_confirm_answer(&c, 1, true) == PL_BLE_ANSWER_STALE);   // nothing pending
    assert(pl_ble_confirm_answer(&c, 0, true) == PL_BLE_ANSWER_STALE);
    uint8_t g = pl_ble_confirm_begin(&c, T0);
    assert(g == 1 && pl_ble_confirm_gen(&c) == 1 && c.deadline_us == T0 + PL_BLE_CONFIRM_US);
    assert(pl_ble_confirm_answer(&c, 1, true) == PL_BLE_ANSWER_ACCEPT);
    assert(pl_ble_confirm_answer(&c, 1, false) == PL_BLE_ANSWER_DECLINE);
    assert(pl_ble_confirm_answer(&c, 2, true) == PL_BLE_ANSWER_STALE);   // a future gen
    assert(pl_ble_confirm_answer(&c, 0, true) == PL_BLE_ANSWER_STALE);
    pl_ble_confirm_end(&c);
    assert(pl_ble_confirm_gen(&c) == 0);
    assert(pl_ble_confirm_answer(&c, 1, true) == PL_BLE_ANSWER_STALE);   // the late press for the request that ended
    // A late press for request N never accepts request N+1.
    g = pl_ble_confirm_begin(&c, T0 + 100);
    assert(g == 2);
    assert(pl_ble_confirm_answer(&c, 1, true) == PL_BLE_ANSWER_STALE);
    assert(pl_ble_confirm_answer(&c, 2, true) == PL_BLE_ANSWER_ACCEPT);
    // Generations run 1..255 and wrap to 1, never 0.
    c.gen = 254;
    assert(pl_ble_confirm_begin(&c, T0) == 255);
    assert(pl_ble_confirm_begin(&c, T0) == 1);
    for (int i = 0; i < 1000; i++) assert(pl_ble_confirm_begin(&c, T0) != 0);
    // The packed word the superloop leaves for BTstack.
    uint32_t w = pl_ble_confirm_req_pack(7, true);
    assert((w & PL_BLE_CONFIRM_REQ_VALID) && (w & 0x100) && (w & 0xFF) == 7);
    w = pl_ble_confirm_req_pack(255, false);
    assert((w & PL_BLE_CONFIRM_REQ_VALID) && !(w & 0x100) && (w & 0xFF) == 255);
    assert(pl_ble_confirm_req_pack(0, false) != 0); // a "decline gen 0" is still a request, and stale
}

static void test_confirm_timeout(void) {
    pl_ble_confirm_t c;
    memset(&c, 0, sizeof(c));
    assert(!pl_ble_confirm_expired(&c, T0 + 10 * PL_BLE_CONFIRM_US)); // nothing pending never expires
    pl_ble_confirm_begin(&c, T0);
    assert(PL_BLE_CONFIRM_US == 30 * S);
    assert(!pl_ble_confirm_expired(&c, T0));
    assert(!pl_ble_confirm_expired(&c, T0 + 29 * S + 999999));
    assert(pl_ble_confirm_expired(&c, T0 + 30 * S));
    pl_ble_confirm_end(&c);
    assert(!pl_ble_confirm_expired(&c, T0 + 20 * S));
    // The hold is no longer bounded by SMP: a pending request keeps an unapproved link
    // for the whole hold (the verdict ignores the clock while pending), and the 60 s
    // unapproved clock only starts when it ends.
    assert(PL_BLE_UNAPPROVED_LIMIT_US > 0 && PL_BLE_UNAPPROVED_LIMIT_US > PL_BLE_CONFIRM_US);
}

// The sequence the firmware runs: two free failures, the third earns 60 s, an accept resets.
// The sequence the firmware runs: three free failures, the fourth earns 60 s, an accept resets.
static void test_request_sequence(void) {
    pl_ble_cooldown_t cd;
    pl_ble_cooldown_reset(&cd);
    pl_ble_confirm_t c;
    memset(&c, 0, sizeof(c));
    uint64_t t = 100 * S;
    for (int i = 0; i < 4; i++) {
        assert(pl_ble_approval_request_decide(true, false, false, false, pl_ble_cooldown_active(&cd, t)) == PL_BLE_REQ_ST_START);
        pl_ble_confirm_begin(&c, t);
        // a second request while pending is a no-op: never extends the hold
        assert(pl_ble_approval_request_decide(true, false, true, false, false) == PL_BLE_REQ_ST_PENDING);
        assert(c.deadline_us == t + PL_BLE_CONFIRM_US);
        assert(pl_ble_confirm_expired(&c, t + PL_BLE_CONFIRM_US));
        t += PL_BLE_CONFIRM_US;
        pl_ble_confirm_end(&c);
        pl_ble_cooldown_fail(&cd, t);
        // re-request after any non-accept is allowed while the free failures last
        if (i < 3) assert(!pl_ble_cooldown_active(&cd, t));
    }
    // The fourth failure starts the cooldown: the request answers COOLDOWN, hello says so.
    assert(pl_ble_approval_request_decide(true, false, false, false, pl_ble_cooldown_active(&cd, t + 1)) == PL_BLE_REQ_ST_COOLDOWN);
    assert(!pl_ble_confirm_ok(true, pl_ble_cooldown_active(&cd, t + 1)));
    // The floor is 60 s from the failure; the request is allowed again after it.
    assert(pl_ble_cooldown_active(&cd, t + 60 * S - 1));
    assert(pl_ble_approval_request_decide(true, false, false, false, pl_ble_cooldown_active(&cd, t + 60 * S)) == PL_BLE_REQ_ST_START);
    // An accept resets the count.
    pl_ble_cooldown_reset(&cd);
    assert(cd.fails == 0 && !pl_ble_cooldown_active(&cd, t));
}

static void test_confirm_stats(void) {
    pl_ble_confirm_stats_t s;
    pl_ble_confirm_stats_init(&s);
    assert(s.abandoned_min_ms == 0xFFFFFFFFu);
    assert(pl_ble_elapsed_ms(T0, T0 + 14200000ull) == 14200);
    assert(pl_ble_elapsed_ms(T0 + 5, T0) == 0);
    s.started = 4;
    pl_ble_confirm_stats_accept(&s, 3000);
    pl_ble_confirm_stats_accept(&s, 14000);
    pl_ble_confirm_stats_accept(&s, 9000);
    assert(s.accepted == 3 && s.accepted_last_ms == 9000 && s.accepted_max_ms == 14000);
    pl_ble_confirm_stats_end(&s, PL_BLE_END_ABANDONED, 9500);
    pl_ble_confirm_stats_end(&s, PL_BLE_END_ABANDONED, 4200);
    pl_ble_confirm_stats_end(&s, PL_BLE_END_ABANDONED, 12000);
    assert(s.abandoned == 3 && s.abandoned_last_ms == 12000 && s.abandoned_min_ms == 4200);
    pl_ble_confirm_stats_end(&s, PL_BLE_END_TIMEOUT, 15000);
    pl_ble_confirm_stats_end(&s, PL_BLE_END_IGNORED, 2000);
    pl_ble_confirm_stats_end(&s, PL_BLE_END_OFF, 100);
    pl_ble_confirm_stats_end(&s, PL_BLE_END_CANCELLED, 100);
    assert(s.timeouts == 1 && s.ignored == 1 && s.off == 1 && s.abandoned == 3 && s.cancelled == 1);
}

// Bead l838.22.11: a held (unapproved) pairing is never authorised; cleanup table.
// l838.22.17: the frame allow-list, the request/status state machine, the bond verdicts.
static void test_unapproved_gate_and_bond_cleanup(void) {
    // Approved or not, only the APPROVAL frame is link housekeeping; everything else needs approval.
    assert(PL_BLE_REQ_APPROVAL == 0x40 && PL_BLE_ST_NOT_APPROVED == 6);
    assert(pl_ble_frame_classify(false, PL_BLE_REQ_APPROVAL) == PL_BLE_FRAME_APPROVAL);
    assert(pl_ble_frame_classify(true, PL_BLE_REQ_APPROVAL) == PL_BLE_FRAME_APPROVAL);
    for (unsigned r = 0; r < 256; r++) {
        if (r == PL_BLE_REQ_APPROVAL) continue;
        assert(pl_ble_frame_classify(false, (uint8_t)r) == PL_BLE_FRAME_NOT_APPROVED); // GET_INFO included
        assert(pl_ble_frame_classify(true, (uint8_t)r) == PL_BLE_FRAME_ROUTE);
    }
    assert(pl_ble_frame_classify(false, PL_CFG_REQ_GET_INFO) == PL_BLE_FRAME_NOT_APPROVED);
    assert(pl_ble_frame_classify(false, PL_CFG_REQ_HOST_OP) == PL_BLE_FRAME_NOT_APPROVED);

    // The request decision, first match wins: (enabled, approved, pending, window, cooldown); no FULL row (l838.22.18)
    assert(pl_ble_approval_request_decide(false, false, false, true, false) == PL_BLE_REQ_ST_OFF);
    assert(pl_ble_approval_request_decide(false, true, false, false, false) == PL_BLE_REQ_ST_OFF);
    assert(pl_ble_approval_request_decide(true, true, true, true, true) == PL_BLE_REQ_ST_APPROVED);
    assert(pl_ble_approval_request_decide(true, false, true, true, true) == PL_BLE_REQ_ST_PENDING);
    assert(pl_ble_approval_request_decide(true, false, false, true, false) == PL_BLE_REQ_ST_PRE_APPROVE); // four phones: still pre-approved
    assert(pl_ble_approval_request_decide(true, false, false, false, false) == PL_BLE_REQ_ST_START);  // four phones: the press starts the hold
    assert(pl_ble_approval_request_decide(true, false, false, true, true) == PL_BLE_REQ_ST_PRE_APPROVE); // window beats cooldown
    assert(pl_ble_approval_request_decide(true, false, false, false, true) == PL_BLE_REQ_ST_COOLDOWN);
    assert(pl_ble_approval_request_decide(true, false, false, false, false) == PL_BLE_REQ_ST_START);

    // The status a reply reports: (enabled, approved, pending, cooldown, outcome)
    assert(pl_ble_approval_state(false, true, true, true, PL_BLE_OUT_DECLINED) == PL_BLE_APR_OFF);
    assert(pl_ble_approval_state(true, true, true, true, PL_BLE_OUT_NONE) == PL_BLE_APR_APPROVED);
    assert(pl_ble_approval_state(true, false, true, true, PL_BLE_OUT_NONE) == PL_BLE_APR_PENDING);
    assert(pl_ble_approval_state(true, false, false, true, PL_BLE_OUT_TIMED_OUT) == PL_BLE_APR_COOLDOWN);
    assert(pl_ble_approval_state(true, false, false, false, PL_BLE_OUT_DECLINED) == PL_BLE_APR_DECLINED);
    assert(pl_ble_approval_state(true, false, false, false, PL_BLE_OUT_TIMED_OUT) == PL_BLE_APR_TIMED_OUT);
    assert(pl_ble_approval_state(true, false, false, false, PL_BLE_OUT_NONE) == PL_BLE_APR_IDLE);
    assert(PL_BLE_APR_APPROVED == 0 && PL_BLE_APR_IDLE == 1 && PL_BLE_APR_PENDING == 2 && PL_BLE_APR_DECLINED == 3 &&
           PL_BLE_APR_TIMED_OUT == 4 && PL_BLE_APR_COOLDOWN == 5 && PL_BLE_APR_OFF == 6 && PL_BLE_APR_FULL == 7);

    // The 8-byte reply: state, flags, remaining ms u16, gen, cooldown s u16, reserved.
    uint8_t r[PL_BLE_APPROVAL_REPLY_LEN];
    pl_ble_approval_reply_encode(r, PL_BLE_APR_PENDING, true, 29500, 9, 0);
    assert(r[0] == 2 && r[1] == 1 && (r[2] | (r[3] << 8)) == 29500 && r[4] == 9 && r[5] == 0 && r[6] == 0 && r[7] == 0);
    pl_ble_approval_reply_encode(r, PL_BLE_APR_COOLDOWN, false, 0, 0, 600);
    assert(r[0] == 5 && r[1] == 0 && r[2] == 0 && r[4] == 0 && (r[5] | (r[6] << 8)) == 600);
    pl_ble_approval_reply_encode(r, PL_BLE_APR_IDLE, false, 0x7FFFFFFF, 1, 0x7FFFFFFF); // saturates, never wraps
    assert(r[2] == 0xFF && r[3] == 0xFF && r[5] == 0xFF && r[6] == 0xFF);

    // A complete lifecycle against the real helpers: request, timeout, ask again, accept.
    pl_ble_cooldown_t cd; pl_ble_cooldown_reset(&cd);
    pl_ble_confirm_t c; memset(&c, 0, sizeof(c));
    uint64_t t = 10 * S;
    pl_ble_confirm_begin(&c, t);                                          // request: PENDING
    assert(pl_ble_approval_state(true, false, c.active, false, PL_BLE_OUT_NONE) == PL_BLE_APR_PENDING);
    assert(pl_ble_confirm_expired(&c, t + 30 * S));                       // 30 s hold
    pl_ble_confirm_end(&c); pl_ble_cooldown_fail(&cd, t + 30 * S);        // TIMED_OUT, one free failure
    assert(pl_ble_approval_state(true, false, false, false, PL_BLE_OUT_TIMED_OUT) == PL_BLE_APR_TIMED_OUT);
    assert(pl_ble_approval_request_decide(true, false, false, false, pl_ble_cooldown_active(&cd, t + 31 * S)) == PL_BLE_REQ_ST_START);
    uint8_t g2 = pl_ble_confirm_begin(&c, t + 31 * S);                    // ask again: a new generation
    assert(g2 == 2 && pl_ble_confirm_answer(&c, 1, true) == PL_BLE_ANSWER_STALE && pl_ble_confirm_answer(&c, 2, true) == PL_BLE_ANSWER_ACCEPT);
    pl_ble_confirm_end(&c); pl_ble_cooldown_reset(&cd);                   // accepted
    assert(pl_ble_approval_state(true, true, false, false, PL_BLE_OUT_NONE) == PL_BLE_APR_APPROVED && cd.fails == 0);

    // PAIRING_COMPLETE: the bond stays unless the pairing was refused at its start.
    assert(pl_ble_pairing_complete_verdict(false, false, false) == PL_BLE_BOND_NONE);
    assert(pl_ble_pairing_complete_verdict(false, true, false) == PL_BLE_BOND_NONE);
    assert(pl_ble_pairing_complete_verdict(true, false, false) == PL_BLE_BOND_KEEP);
    assert(pl_ble_pairing_complete_verdict(true, true, false) == PL_BLE_BOND_REMOVE);
    // Declined re-pair of an approved phone (Phone control Off): the approved slot is never removed.
    assert(pl_ble_pairing_complete_verdict(true, true, true) == PL_BLE_BOND_KEEP);
    assert(pl_ble_pairing_complete_verdict(true, false, true) == PL_BLE_BOND_KEEP);
    assert(pl_ble_pairing_complete_verdict(false, true, true) == PL_BLE_BOND_NONE);

    // A link that ends: a stranger that paired and left without asking is one failure;
    // a request (counted by itself), an approval, or a link with no new bond is not.
    assert(pl_ble_link_end_is_failure(true, false, false));
    assert(!pl_ble_link_end_is_failure(true, true, false));
    assert(!pl_ble_link_end_is_failure(true, false, true));
    assert(!pl_ble_link_end_is_failure(false, false, false));
}

// --- l838.22.18: a fifth phone replaces the least recently used one --------------------------
//
// A tiny model of the bond table + approve_link() (ble_control.c) built from the real logic
// helpers: `approved` is the mask of approved slots, `unapproved` the one stranger slot (-1 none).
typedef struct { uint8_t approved; int unapproved; pl_ble_lru_t lru; int removed; } lru_model_t;

static unsigned popcount8(uint8_t m) { unsigned n = 0; for (; m; m >>= 1) n += m & 1u; return n; }

// The owner approves the live link's slot `idx` (button, Allow, or op 28 window): the exact order
// of approve_link().
static void model_approve(lru_model_t *m, int idx) {
    m->removed = -1;
    bool already = (m->approved & (1u << idx)) != 0;
    if (pl_ble_approve_needs_eviction((uint8_t)popcount8(m->approved), already)) {
        int v = pl_ble_lru_victim(&m->lru, m->approved, idx);
        assert(v >= 0);
        m->approved &= (uint8_t)~(1u << v);
        (void)pl_ble_lru_forget(&m->lru, (uint8_t)v);
        m->removed = v;
    }
    m->approved |= (uint8_t)(1u << idx);
    if (m->unapproved == idx) m->unapproved = -1;
    (void)pl_ble_lru_touch(&m->lru, (uint8_t)idx);
    assert(popcount8(m->approved) <= PL_BLE_PHONE_MAX);
}

// A stranger pairs: the real decision, then the table gains one unapproved bond in a free slot.
static int model_stranger_pairs(lru_model_t *m, bool window, bool enabled) {
    pl_ble_pair_start_t d = pl_ble_pair_start_decide(true, enabled, window, m->unapproved >= 0, false, false);
    if (d != PL_BLE_START_ACCEPT && d != PL_BLE_START_REPLACE_UNAPPROVED) return -1;
    if (d == PL_BLE_START_REPLACE_UNAPPROVED) m->unapproved = -1;
    for (int i = 0; i < PL_BLE_BOND_TABLE; i++) {
        if (!(m->approved & (1u << i)) && m->unapproved != i) { m->unapproved = i; return i; }
    }
    return -2; // no free entry: BTstack would evict. Must never happen.
}

static void model_use(lru_model_t *m, int slot) { (void)pl_ble_lru_touch(&m->lru, (uint8_t)slot); }

static void fill_four(lru_model_t *m) {
    memset(m, 0, sizeof(*m));
    m->unapproved = -1;
    for (int i = 0; i < 4; i++) { int s = model_stranger_pairs(m, false, true); assert(s == i); model_approve(m, s); assert(m->removed == -1); }
}

static void test_lru_order_and_victim(void) {
    pl_ble_lru_t l; pl_ble_lru_init(&l);
    assert(pl_ble_lru_victim(&l, 0, -1) == -1);                      // nothing approved: nothing to evict
    assert(pl_ble_lru_victim(&l, 0x0F, -1) == 3);                    // unknown order: slot order, highest = oldest
    assert(pl_ble_lru_touch(&l, 2) && l.n == 1 && l.order[0] == 2);
    assert(!pl_ble_lru_touch(&l, 2));                                // same phone again: no change, so no flash write
    assert(pl_ble_lru_touch(&l, 0) && l.order[0] == 0 && l.order[1] == 2);
    assert(pl_ble_lru_touch(&l, 2) && l.order[0] == 2 && l.order[1] == 0 && l.n == 2);
    // Unlisted approved slots (1, 3) are older than any listed one; the highest unlisted is the victim.
    assert(pl_ble_lru_victim(&l, 0x0F, -1) == 3);
    assert(pl_ble_lru_victim(&l, 0x0F, 3) == 1);                     // never the slot being approved
    assert(pl_ble_lru_victim(&l, 0x05, -1) == 0);                    // only listed ones approved: 0 is older than 2
    assert(pl_ble_lru_forget(&l, 0) && !pl_ble_lru_forget(&l, 0) && l.n == 1);
    // A touch beyond the table is ignored, a list can never overflow.
    assert(!pl_ble_lru_touch(&l, PL_BLE_BOND_TABLE));
    for (uint8_t i = 0; i < 20; i++) (void)pl_ble_lru_touch(&l, (uint8_t)(i % PL_BLE_BOND_TABLE));
    assert(l.n <= PL_BLE_BOND_TABLE);
}

static void test_lru_sanitize_and_boot_seed(void) {
    pl_ble_lru_t l; pl_ble_lru_init(&l);
    // No persisted order: seeded from slot order (slot 0 newest, slot 3 oldest).
    assert(pl_ble_lru_sanitize(&l, 0x0F) && l.n == 4 && l.order[0] == 0 && l.order[3] == 3);
    assert(!pl_ble_lru_sanitize(&l, 0x0F));                          // idempotent: nothing to rewrite
    // A persisted order with a stale slot (5, no longer approved), a duplicate, an out-of-range byte.
    l.n = 6; l.order[0] = 3; l.order[1] = 5; l.order[2] = 3; l.order[3] = 1; l.order[4] = 200; l.order[5] = 0;
    assert(pl_ble_lru_sanitize(&l, 0x0F));
    assert(l.n == 4 && l.order[0] == 3 && l.order[1] == 1 && l.order[2] == 0 && l.order[3] == 2);
    // Round trip through the persisted byte list.
    pl_ble_lru_t r; pl_ble_lru_init(&r); memcpy(r.order, l.order, l.n); r.n = l.n;
    assert(!pl_ble_lru_sanitize(&r, 0x0F) && memcmp(&r, &l, sizeof(r)) == 0);
}

static void test_lru_fifth_phone_replaces_oldest(void) {
    lru_model_t m; fill_four(&m);
    assert(m.approved == 0x0F && m.lru.order[0] == 3 && m.lru.order[3] == 0);
    // Use order: 1 then 2 then 0 -> slot 3 is now the oldest (approved last, never used since).
    model_use(&m, 1); model_use(&m, 2); model_use(&m, 0);
    // A fifth phone pairs: NOT refused, table = 4 approved + 1 unapproved (<= 6, a free entry remains).
    int s = model_stranger_pairs(&m, false, true);
    assert(s == 4 && popcount8(m.approved) == 4 && m.approved == 0x0F);   // nothing evicted at pairing
    assert(pl_ble_table_has_free_entry(4, 1, false));
    // The owner approves: the least recently used (3) goes, the newcomer takes a slot.
    model_approve(&m, s);
    assert(m.removed == 3 && m.approved == 0x17 && m.lru.order[0] == 4);
    // Next fifth phone: the oldest is now 1 (used before 2 and 0).
    s = model_stranger_pairs(&m, false, true);
    assert(s == 3);                                                  // the freed slot is reused
    model_approve(&m, s);
    assert(m.removed == 1 && m.approved == 0x1D);
    // Reconnect of an already-approved phone: no eviction, only a use stamp.
    model_use(&m, 2);
    assert(m.lru.order[0] == 2 && popcount8(m.approved) == 4);
}

static void test_lru_stranger_cannot_evict(void) {
    lru_model_t m; fill_four(&m);
    uint8_t before = m.approved; pl_ble_lru_t order = m.lru;
    // Any number of strangers pairing, one after another (each replaces the previous unapproved
    // bond), with and without a cooldown: the approved set and its order never change.
    for (int i = 0; i < 10; i++) {
        int s = model_stranger_pairs(&m, false, true);
        assert(s >= 4);                                               // never an approved slot, never "no free entry"
        assert(m.approved == before && memcmp(&m.lru, &order, sizeof(order)) == 0);
        assert(pl_ble_table_has_free_entry(4, 1, false));
    }
    // A stranger that never gets approved (left, timed out, was ignored): still four, all intact.
    assert(popcount8(m.approved) == 4 && m.unapproved >= 4);
    // Cooldown refuses the stranger outright (no table change at all).
    assert(pl_ble_pair_start_decide(true, true, false, false, true, false) == PL_BLE_START_DECLINE_COOLDOWN);
}

static void test_lru_op28_window_and_off(void) {
    lru_model_t m; fill_four(&m);
    model_use(&m, 3); model_use(&m, 2); model_use(&m, 1);             // 0 is the oldest
    // op 28 with four phones: the window opens (no refusal) and the pairing is pre-approved...
    int s = model_stranger_pairs(&m, true, true);
    assert(s == 4);
    assert(pl_ble_approval_request_decide(true, false, false, true, false) == PL_BLE_REQ_ST_PRE_APPROVE);
    // ...so PAIRING_COMPLETE approves it with no press, replacing the oldest.
    model_approve(&m, s);
    assert(m.removed == 0 && m.approved == 0x1E);
    // The window never reaches through Phone control Off: nothing pairs, nothing is approved, nothing evicted.
    lru_model_t o; fill_four(&o);
    uint8_t before = o.approved;
    assert(model_stranger_pairs(&o, true, false) == -1);
    assert(pl_ble_approval_request_decide(false, false, false, true, false) == PL_BLE_REQ_ST_OFF);
    assert(!pl_ble_should_request_pairing(false, true, false) && !pl_ble_confirm_ok(false, false));
    assert(o.approved == before);
    // The button press path (no window): the request starts the hold with four phones, no FULL state.
    assert(pl_ble_approval_request_decide(true, false, false, false, false) == PL_BLE_REQ_ST_START);
    // A known (already approved) slot needs no eviction even when four are approved.
    assert(!pl_ble_approve_needs_eviction(4, true) && pl_ble_approve_needs_eviction(4, false) && !pl_ble_approve_needs_eviction(3, false));
}

int main(void) {
    test_unapproved_gate_and_bond_cleanup();
    test_bond_table_never_evicts_approved();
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
    test_pair_decision_table();
    test_cooldown_timeline();
    test_confirm_generation_and_staleness();
    test_confirm_timeout();
    test_request_sequence();
    test_lru_order_and_victim();
    test_lru_sanitize_and_boot_seed();
    test_lru_fifth_phone_replaces_oldest();
    test_lru_stranger_cannot_evict();
    test_lru_op28_window_and_off();
    test_confirm_stats();
    printf("test_ble_control_logic: all passed\n");
    return 0;
}
