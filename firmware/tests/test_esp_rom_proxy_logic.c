// Host test for src/esp_rom_proxy_logic.h (bead pico-link-zj1c.15).
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_esp_rom_proxy_logic.c \
//      -o /tmp/test_esp_rom_proxy_logic && /tmp/test_esp_rom_proxy_logic
#include <stdio.h>
#include <stdlib.h>

#include "esp_rom_proxy_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

static void w32(uint8_t *p, uint32_t v) { p[0] = v; p[1] = v >> 8; p[2] = v >> 16; p[3] = v >> 24; }

static size_t mk(uint8_t *pkt, uint8_t op, const uint8_t *d, size_t dl, uint32_t csum) {
    pkt[0] = 0; pkt[1] = op; pkt[2] = dl; pkt[3] = dl >> 8; w32(pkt + 4, csum);
    if (dl) memcpy(pkt + 8, d, dl);
    return 8 + dl;
}
static pl_px_err_t chk(pl_px_guard_t *g, uint8_t op, const uint8_t *d, size_t dl, uint32_t cs) {
    uint8_t pkt[PL_ROM_CMD_MAX];
    return pl_px_check_command(g, pkt, mk(pkt, op, d, dl, cs));
}

static void make_app(uint8_t *b, const char *proj, const char *ver) {
    memset(b, 0, PL_PRECHECK_LEN);
    b[0] = 0xE9;
    w32(b + 32, PL_APPDESC_MAGIC);
    strcpy((char *)b + 32 + 16, ver);
    strcpy((char *)b + 32 + 48, proj);
}

static pl_px_err_t begin(pl_px_guard_t *g, uint32_t erase, uint32_t blocks, uint32_t bsize, uint32_t off) {
    uint8_t d[16]; w32(d, erase); w32(d + 4, blocks); w32(d + 8, bsize); w32(d + 12, off);
    return chk(g, PL_ROM_OP_FLASH_BEGIN, d, 16, 0);
}
static pl_px_err_t data(pl_px_guard_t *g, uint32_t seq, const uint8_t *payload, int badsum) {
    uint8_t d[16 + 1024]; w32(d, 1024); w32(d + 4, seq); w32(d + 8, 0); w32(d + 12, 0);
    memcpy(d + 16, payload, 1024);
    return chk(g, PL_ROM_OP_FLASH_DATA, d, sizeof d, pl_rom_checksum(payload, 1024) ^ (badsum ? 1 : 0));
}

int main(void) {
    // SLIP round trip incl. escapes, empty frames, noise before END, overflow, bad escape.
    uint8_t raw[6] = {1, 0xC0, 2, 0xDB, 3, 0xC0}, enc[32], dec[16];
    size_t n = pl_slip_encode(raw, 6, enc, sizeof enc);
    CHECK(n == 1 + 6 + 3 + 1 && enc[0] == 0xC0 && enc[n - 1] == 0xC0);
    CHECK(pl_slip_encode(raw, 6, enc, 8) == 0);
    pl_slip_dec_t d; pl_slip_dec_init(&d, dec, sizeof dec);
    pl_slip_dec_result_t r = PL_SLIP_DEC_MORE;
    uint8_t noise[] = {'x', 'y', 0xC0, 0xC0};
    for (size_t i = 0; i < sizeof noise; i++) r = pl_slip_dec_feed(&d, noise[i]);
    CHECK(r == PL_SLIP_DEC_MORE);
    for (size_t i = 1; i < n; i++) r = pl_slip_dec_feed(&d, enc[i]); // enc[0] END already seen
    CHECK(r == PL_SLIP_DEC_FRAME && d.len == 6 && memcmp(dec, raw, 6) == 0);
    pl_slip_dec_init(&d, dec, 4);
    pl_slip_dec_feed(&d, 0xC0);
    for (int i = 0; i < 5; i++) r = pl_slip_dec_feed(&d, 7);
    CHECK(pl_slip_dec_feed(&d, 0xC0) == PL_SLIP_DEC_ERROR);
    pl_slip_dec_feed(&d, 9);
    CHECK(pl_slip_dec_feed(&d, 0xC0) == PL_SLIP_DEC_FRAME && d.len == 1 && dec[0] == 9); // resynced
    pl_slip_dec_feed(&d, 0xDB); pl_slip_dec_feed(&d, 0x01);
    CHECK(pl_slip_dec_feed(&d, 0xC0) == PL_SLIP_DEC_ERROR);

    // Consecutive frames (ROM sends ~8 SYNC replies back to back): each feed
    // after a FRAME starts fresh; nothing duplicates or concatenates.
    {
        uint8_t b2[16];
        pl_slip_dec_t e; pl_slip_dec_init(&e, b2, sizeof b2);
        const uint8_t seq[] = {0xC0, 1, 2, 0xC0, 0xC0, 3, 4, 0xC0, 0xC0, 9, 0xC0};
        const uint8_t want[3][2] = {{1, 2}, {3, 4}, {9, 0}};
        const size_t wl[3] = {2, 2, 1};
        int frames = 0;
        for (size_t i = 0; i < sizeof seq; i++) {
            if (pl_slip_dec_feed(&e, seq[i]) == PL_SLIP_DEC_FRAME) {
                CHECK(frames < 3 && e.len == wl[frames] && memcmp(b2, want[frames], wl[frames]) == 0);
                frames++;
            }
        }
        CHECK(frames == 3);
        // Stale reply of another op, then the real one, single END between frames.
        pl_slip_dec_init(&e, b2, sizeof b2);
        const uint8_t seq2[] = {0xC0, 1, 2, 0xC0, 5, 6, 7, 0xC0};
        frames = 0;
        for (size_t i = 0; i < sizeof seq2; i++) {
            if (pl_slip_dec_feed(&e, seq2[i]) == PL_SLIP_DEC_FRAME) {
                if (frames == 0) CHECK(e.len == 2 && b2[0] == 1);
                else CHECK(e.len == 3 && b2[0] == 5 && b2[2] == 7);
                frames++;
            }
        }
        CHECK(frames == 2);
    }

    // Version baud token.
    CHECK(pl_version_baud_token("pl-ctrl 1.1.0 b3000000 sco1", 27) == 3000000);
    CHECK(pl_version_baud_token("b921600", 7) == 921600);
    CHECK(pl_version_baud_token("beta b", 6) == 0);
    CHECK(pl_version_baud_token("x b12z", 6) == 0);
    CHECK(pl_version_baud_token("b99999999999", 12) == 0);

    // PRECHECK.
    uint8_t app[1024];
    make_app(app, PL_APP_PROJECT_NAME, "pl-ctrl 1.1.0 b3000000 sco1");
    CHECK(pl_precheck_app(app, 1024, 3000000) == PL_PX_OK);
    CHECK(pl_precheck_app(app, 1023, 3000000) == PL_PX_PC_LENGTH);
    CHECK(pl_precheck_app(app, 1024, 921600) == PL_PX_PC_BAUD);
    uint8_t t[1024];
    memcpy(t, app, 1024); t[0] = 0xE8; CHECK(pl_precheck_app(t, 1024, 3000000) == PL_PX_PC_MAGIC);
    memcpy(t, app, 1024); t[12] = 5; CHECK(pl_precheck_app(t, 1024, 3000000) == PL_PX_PC_CHIP);
    memcpy(t, app, 1024); t[32] ^= 1; CHECK(pl_precheck_app(t, 1024, 3000000) == PL_PX_PC_APPDESC);
    make_app(t, "other_project", "b3000000"); CHECK(pl_precheck_app(t, 1024, 3000000) == PL_PX_PC_PROJECT);
    make_app(t, PL_APP_PROJECT_NAME, "no token"); CHECK(pl_precheck_app(t, 1024, 3000000) == PL_PX_PC_BAUD);
    make_app(t, PL_APP_PROJECT_NAME, "b3000000"); memset(t + 48, 'a', 32); // version not NUL terminated
    CHECK(pl_precheck_app(t, 1024, 3000000) == PL_PX_PC_BAUD);

    pl_px_guard_t g; pl_px_guard_init(&g);

    // Refused ops: the irreversible ones and anything unknown.
    uint8_t z[64] = {0};
    CHECK(chk(&g, PL_ROM_OP_WRITE_REG, z, 16, 0) == PL_PX_OP_NOT_ALLOWED);
    CHECK(chk(&g, PL_ROM_OP_MEM_BEGIN, z, 16, 0) == PL_PX_OP_NOT_ALLOWED);
    CHECK(chk(&g, PL_ROM_OP_MEM_DATA, z, 20, 0) == PL_PX_OP_NOT_ALLOWED);
    CHECK(chk(&g, PL_ROM_OP_MEM_END, z, 8, 0) == PL_PX_OP_NOT_ALLOWED);
    CHECK(chk(&g, PL_ROM_OP_CHANGE_BAUDRATE, z, 8, 0) == PL_PX_OP_NOT_ALLOWED);
    for (int op = 0; op < 256; op++) { // sweep: exactly the allow-list passes the op filter
        int allowed = op == 2 || op == 3 || op == 4 || op == 8 || op == 0x0A || op == 0x0B || op == 0x0D ||
                      op == 0x0E || op == 0x13;
        pl_px_guard_t gg; pl_px_guard_init(&gg);
        uint8_t pkt[16]; size_t l = mk(pkt, op, NULL, 0, 0);
        pl_px_err_t e = pl_px_check_command(&gg, pkt, l);
        if (!allowed) CHECK(e == PL_PX_OP_NOT_ALLOWED);
        else CHECK(e != PL_PX_OP_NOT_ALLOWED);
    }

    // Packet framing.
    uint8_t pkt[PL_ROM_CMD_MAX];
    CHECK(pl_px_check_command(&g, pkt, 4) == PL_PX_BAD_LENGTH);
    n = mk(pkt, PL_ROM_OP_READ_REG, z, 4, 0);
    pkt[2] = 5; CHECK(pl_px_check_command(&g, pkt, n) == PL_PX_BAD_LENGTH);
    pkt[2] = 4; pkt[0] = 1; CHECK(pl_px_check_command(&g, pkt, n) == PL_PX_BAD_ARG);
    pkt[0] = 0; w32(pkt + 4, 7); CHECK(pl_px_check_command(&g, pkt, n) == PL_PX_BAD_CHECKSUM);

    // Read-only and setup ops.
    uint8_t sync[36] = {7, 7, 0x12, 0x20}; memset(sync + 4, 0x55, 32);
    CHECK(chk(&g, PL_ROM_OP_SYNC, sync, 36, 0) == PL_PX_OK);
    sync[10] = 0; CHECK(chk(&g, PL_ROM_OP_SYNC, sync, 36, 0) == PL_PX_BAD_ARG);
    w32(z, PL_ROM_CHIP_MAGIC_REG);
    CHECK(chk(&g, PL_ROM_OP_READ_REG, z, 4, 0) == PL_PX_OK);
    CHECK(chk(&g, PL_ROM_OP_READ_REG, z, 8, 0) == PL_PX_BAD_LENGTH);
    uint8_t att[8] = {0}; CHECK(chk(&g, PL_ROM_OP_SPI_ATTACH, att, 8, 0) == PL_PX_OK);
    att[0] = 1; CHECK(chk(&g, PL_ROM_OP_SPI_ATTACH, att, 8, 0) == PL_PX_BAD_ARG);
    uint8_t sp[24] = {0}; w32(sp + 4, 0x400000); w32(sp + 8, 0x10000); w32(sp + 12, 0x1000);
    w32(sp + 16, 0x100); w32(sp + 20, 0xFFFF);
    CHECK(chk(&g, PL_ROM_OP_SPI_SET_PARAMS, sp, 24, 0) == PL_PX_OK);
    w32(sp + 4, 0x1000000); CHECK(chk(&g, PL_ROM_OP_SPI_SET_PARAMS, sp, 24, 0) == PL_PX_OK);
    w32(sp + 4, 0x2000000); CHECK(chk(&g, PL_ROM_OP_SPI_SET_PARAMS, sp, 24, 0) == PL_PX_BAD_ARG);
    w32(sp + 4, 0x400000);
    for (int f = 0; f < 6; f += 1) { // every field other than total_size is pinned
        if (f == 1) continue;
        uint8_t keep[4]; memcpy(keep, sp + 4 * f, 4);
        sp[4 * f] ^= 1;
        CHECK(chk(&g, PL_ROM_OP_SPI_SET_PARAMS, sp, 24, 0) == PL_PX_BAD_ARG);
        memcpy(sp + 4 * f, keep, 4);
    }
    CHECK(chk(&g, PL_ROM_OP_SPI_SET_PARAMS, sp, 24, 0) == PL_PX_OK);
    uint8_t md[16] = {0}; w32(md, 0x10000); w32(md + 4, 0x60000);
    CHECK(chk(&g, PL_ROM_OP_SPI_FLASH_MD5, md, 16, 0) == PL_PX_OK);
    w32(md + 4, 0xFFFFFFFF); CHECK(chk(&g, PL_ROM_OP_SPI_FLASH_MD5, md, 16, 0) == PL_PX_BAD_ARG);
    w32(md + 4, 0); CHECK(chk(&g, PL_ROM_OP_SPI_FLASH_MD5, md, 16, 0) == PL_PX_BAD_ARG);
    uint8_t rf[8]; w32(rf, 0x10020); w32(rf + 4, 64);
    CHECK(chk(&g, PL_ROM_OP_READ_FLASH_SLOW, rf, 8, 0) == PL_PX_OK);
    w32(rf + 4, 65); CHECK(chk(&g, PL_ROM_OP_READ_FLASH_SLOW, rf, 8, 0) == PL_PX_BAD_ARG);

    // FLASH_BEGIN region guard.
    CHECK(begin(&g, 0x6000, 24, 1024, 0x1000) == PL_PX_OK);                 // bootloader
    CHECK(begin(&g, 0x7001, 29, 1024, 0x1000) == PL_PX_REGION);             // past 28 KiB
    CHECK(begin(&g, 3072, 3, 1024, 0x8000) == PL_PX_OK);                    // partition table
    CHECK(begin(&g, 0x1001, 5, 1024, 0x8000) == PL_PX_REGION);
    CHECK(begin(&g, 0x1000, 4, 1024, 0x0) == PL_PX_REGION);                 // bootrom-adjacent / zero
    CHECK(begin(&g, 0x1000, 4, 1024, 0x9000) == PL_PX_REGION);              // gap between pt and app
    CHECK(begin(&g, 0x1000, 4, 1024, 0x300000) == PL_PX_REGION);            // beyond the app
    CHECK(begin(&g, 0x1000, 4, 1024, 0x10001) == PL_PX_REGION);             // unaligned
    CHECK(begin(&g, 0x6000, 24, 4096, 0x1000) == PL_PX_BAD_ARG);            // block size
    CHECK(begin(&g, 0x6000, 99, 1024, 0x1000) == PL_PX_REGION);             // blocks overrun erase
    CHECK(begin(&g, 0, 0, 1024, 0x1000) == PL_PX_REGION);
    CHECK(begin(&g, 0x60000, 384, 1024, 0x10000) == PL_PX_NO_PRECHECK);     // app needs PRECHECK
    pl_px_guard_init(&g);
    make_app(t, "x", "b1");
    CHECK(pl_px_precheck(&g, t, 1024, 1) == PL_PX_PC_PROJECT && !g.precheck_ok);
    CHECK(pl_px_precheck(&g, app, 1024, 3000000) == PL_PX_OK && g.precheck_ok);
    CHECK(begin(&g, 0x100001, 1025, 1024, 0x10000) == PL_PX_REGION);        // > 1 MiB
    CHECK(begin(&g, 0x60000, 384, 1024, 0x10000) == PL_PX_OK);
    CHECK(pl_px_precheck(&g, t, 1024, 3000000) != PL_PX_OK && !g.precheck_ok); // failed recheck revokes it
    CHECK(begin(&g, 0x60000, 384, 1024, 0x10000) == PL_PX_NO_PRECHECK);

    // FLASH_DATA: session, sequence, checksum, first-block match.
    pl_px_guard_init(&g);
    CHECK(pl_px_precheck(&g, app, 1024, 3000000) == PL_PX_OK);
    uint8_t blk[1024]; memset(blk, 0xAB, sizeof blk);
    CHECK(data(&g, 0, app, 0) == PL_PX_NO_SESSION);
    CHECK(begin(&g, 2048, 2, 1024, 0x10000) == PL_PX_OK);
    CHECK(data(&g, 0, app, 0) == PL_PX_NO_SESSION);                         // begin not yet confirmed by ROM
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_BEGIN, true);
    CHECK(data(&g, 0, blk, 0) == PL_PX_FIRST_BLOCK_MISMATCH);
    CHECK(data(&g, 0, app, 1) == PL_PX_BAD_CHECKSUM);
    CHECK(data(&g, 1, blk, 0) == PL_PX_BAD_SEQ);                            // out of order
    CHECK(data(&g, 0, app, 0) == PL_PX_OK);
    CHECK(data(&g, 0, app, 0) == PL_PX_OK);                                 // no advance until confirmed
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_DATA, true);
    CHECK(data(&g, 0, app, 0) == PL_PX_BAD_SEQ);                            // replay refused
    CHECK(data(&g, 1, blk, 0) == PL_PX_OK);
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_DATA, true);
    CHECK(data(&g, 2, blk, 0) == PL_PX_BAD_SEQ);                            // beyond num_blocks
    // Short / odd data header.
    { uint8_t dd[16 + 1024]; memset(dd, 0, sizeof dd); w32(dd, 512);
      CHECK(chk(&g, PL_ROM_OP_FLASH_DATA, dd, 16 + 512, 0) == PL_PX_BAD_LENGTH); }
    // A failed block poisons the session; a failed begin leaves none.
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_DATA, false);
    CHECK(data(&g, 2, blk, 0) == PL_PX_NO_SESSION);
    CHECK(begin(&g, 3072, 3, 1024, 0x8000) == PL_PX_OK);
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_BEGIN, false);
    CHECK(data(&g, 0, blk, 0) == PL_PX_NO_SESSION);
    // A new (rejected) begin drops the old session too.
    CHECK(begin(&g, 3072, 3, 1024, 0x8000) == PL_PX_OK);
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_BEGIN, true);
    CHECK(data(&g, 0, blk, 0) == PL_PX_OK); // pt region: no first-block rule
    CHECK(begin(&g, 1, 1, 1024, 0x2000) == PL_PX_REGION);
    CHECK(data(&g, 0, blk, 0) == PL_PX_NO_SESSION);

    // A strap change (ESP32 reset) drops session and pending begin, keeps the precheck.
    CHECK(begin(&g, 3072, 3, 1024, 0x8000) == PL_PX_OK);
    pl_px_guard_on_reset(&g);
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_BEGIN, true); // late ROM answer must not resurrect it
    CHECK(data(&g, 0, blk, 0) == PL_PX_NO_SESSION);
    CHECK(begin(&g, 3072, 3, 1024, 0x8000) == PL_PX_OK);
    pl_px_guard_on_response(&g, PL_ROM_OP_FLASH_BEGIN, true);
    pl_px_guard_on_reset(&g);
    CHECK(data(&g, 0, blk, 0) == PL_PX_NO_SESSION);
    CHECK(g.precheck_ok);

    // Region boundaries: exactly the maximum is accepted, one byte more is not.
    CHECK(begin(&g, 0x7000, 28, 1024, 0x1000) == PL_PX_OK);
    CHECK(begin(&g, 0x7001, 29, 1024, 0x1000) == PL_PX_REGION);
    CHECK(begin(&g, 0x1000, 4, 1024, 0x8000) == PL_PX_OK);
    CHECK(begin(&g, 0x1001, 5, 1024, 0x8000) == PL_PX_REGION);
    CHECK(begin(&g, 0x100000, 1024, 1024, 0x10000) == PL_PX_OK);
    CHECK(begin(&g, 0x100001, 1025, 1024, 0x10000) == PL_PX_REGION);

    // A packet longer than the largest legal one is refused before parsing.
    {
        uint8_t big[PL_ROM_CMD_MAX + 1];
        memset(big, 0, sizeof big);
        big[1] = PL_ROM_OP_READ_REG;
        const size_t dl = sizeof big - PL_ROM_HDR_LEN;
        big[2] = (uint8_t)dl; big[3] = (uint8_t)(dl >> 8);
        CHECK(pl_px_check_command(&g, big, sizeof big) == PL_PX_BAD_LENGTH);
    }

    // FLASH_END: staying in the loader only.
    uint8_t fe[4]; w32(fe, 0); CHECK(chk(&g, PL_ROM_OP_FLASH_END, fe, 4, 0) == PL_PX_END_REBOOT_REFUSED);
    w32(fe, 1); CHECK(chk(&g, PL_ROM_OP_FLASH_END, fe, 4, 0) == PL_PX_OK);
    CHECK(chk(&g, PL_ROM_OP_FLASH_END, fe, 8, 0) == PL_PX_BAD_LENGTH);

    // Response parsing.
    uint8_t rsp[10] = {1, PL_ROM_OP_READ_REG, 2, 0, 0x83, 0x1d, 0xf0, 0x00, 0, 0};
    pl_rom_resp_t pr = pl_rom_parse_response(rsp, 10);
    CHECK(pr.valid && pr.op == PL_ROM_OP_READ_REG && pr.value == PL_ROM_CHIP_MAGIC_ESP32 && pr.status_ok);
    rsp[8] = 1; pr = pl_rom_parse_response(rsp, 10); CHECK(pr.valid && !pr.status_ok);
    CHECK(!pl_rom_parse_response(rsp, 9).valid);
    rsp[0] = 0; CHECK(!pl_rom_parse_response(rsp, 10).valid);
    rsp[0] = 1; rsp[2] = 1; CHECK(!pl_rom_parse_response(rsp, 9).valid); // dlen < 2

    // ESP32 ROM 4-byte status [fail, err, junk, junk]: junk must not matter.
    {
        uint8_t r4[12] = {1, PL_ROM_OP_FLASH_BEGIN, 4, 0, 0, 0, 0, 0, 0, 0, 0x33, 0x39};
        CHECK(pl_rom_parse_response(r4, 12).status_ok);
        r4[10] = 0xff; r4[11] = 0xff; CHECK(pl_rom_parse_response(r4, 12).status_ok);
        r4[8] = 1; CHECK(!pl_rom_parse_response(r4, 12).status_ok);
        r4[8] = 1; r4[9] = 5; CHECK(!pl_rom_parse_response(r4, 12).status_ok);
        // MD5 reply: 32 ASCII + 4 status, then FLASH_BEGIN reply with stale digest junk opens a session.
        uint8_t md5[8 + 36] = {1, PL_ROM_OP_SPI_FLASH_MD5, 36, 0};
        memset(md5 + 8, 'a', 32);
        CHECK(pl_rom_parse_response(md5, sizeof md5).status_ok);
        uint8_t beg[12] = {1, PL_ROM_OP_FLASH_BEGIN, 4, 0, 0, 0, 0, 0, 0, 0, 0x38, 0x61};
        pl_rom_resp_t br = pl_rom_parse_response(beg, 12);
        CHECK(br.valid && br.status_ok);
        pl_px_guard_t gg;
        pl_px_guard_init(&gg);
        gg.pending_begin = true;
        pl_px_guard_on_response(&gg, PL_ROM_OP_FLASH_BEGIN, br.status_ok);
        CHECK(gg.session);
    }

    // Timeouts.
    CHECK(pl_rom_timeout_ms(PL_ROM_OP_SYNC, NULL, 0) == 200);
    CHECK(pl_rom_timeout_ms(PL_ROM_OP_READ_REG, NULL, 0) == 3000);
    uint8_t fb[16]; w32(fb, 0x100000);
    CHECK(pl_rom_timeout_ms(PL_ROM_OP_FLASH_BEGIN, fb, 16) == 33000);
    w32(fb, 0xFFFFFFFF); CHECK(pl_rom_timeout_ms(PL_ROM_OP_FLASH_BEGIN, fb, 16) == 60000);

    printf("ok: %d checks\n", g_checks);
    return 0;
}
