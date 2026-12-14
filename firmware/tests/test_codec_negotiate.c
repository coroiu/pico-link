// Bead pico-link-2tc2.6: host test for the real codec_negotiate.h, fed the
// WH-1000XM3's vendor SEP list as probed on bead pico-link-2tc2.2.
// Build: cc -Wall -Wextra -I src tests/test_codec_negotiate.c -o /tmp/t && /tmp/t
#include <assert.h>
#include <stdio.h>

#include "codec_negotiate.h"

#define SBC_TYPE 0x00
#define VENDOR_TYPE 0xFF

static pl_codec_t ldac = {.avdtp_codec_type = VENDOR_TYPE, .vendor_id = 0x012D, .vendor_codec_id = 0x00AA};
static pl_codec_t aptx_hd = {.avdtp_codec_type = VENDOR_TYPE, .vendor_id = 0x00D7, .vendor_codec_id = 0x0024};
static pl_codec_t aptx = {.avdtp_codec_type = VENDOR_TYPE, .vendor_id = 0x004F, .vendor_codec_id = 0x0001};
static pl_codec_t sbc = {.avdtp_codec_type = SBC_TYPE};
static pl_codec_t *const table[] = {&ldac, &aptx_hd, &aptx, &sbc};

static const uint8_t xm3_ldac[] = {0x2d, 0x01, 0x00, 0x00, 0xaa, 0x00, 0x3c, 0x07};
static const uint8_t xm3_aptx_hd[] = {0xd7, 0x00, 0x00, 0x00, 0x24, 0x00, 0x32, 0x00, 0x00, 0x00, 0x00};
static const uint8_t xm3_aptx[] = {0x4f, 0x00, 0x00, 0x00, 0x01, 0x00, 0x32};

static uint8_t accept(const uint8_t *info, uint8_t len, const uint8_t **cfg) {
    *cfg = info;
    return len;
}

static uint8_t refuse(const uint8_t *info, uint8_t len, const uint8_t **cfg) {
    (void)info;
    (void)len;
    (void)cfg;
    return 0;
}

int main(void) {
    // Every vendor SEP lands in its own row's slot, whatever the order.
    pl_codec_remote_sep_t seps[4] = {0};
    assert(pl_codec_record_vendor_sep(table, 4, seps, 5, xm3_ldac, sizeof(xm3_ldac)) == 0);
    assert(pl_codec_record_vendor_sep(table, 4, seps, 6, xm3_aptx_hd, sizeof(xm3_aptx_hd)) == 1);
    assert(pl_codec_record_vendor_sep(table, 4, seps, 3, xm3_aptx, sizeof(xm3_aptx)) == 2);
    assert(seps[0].remote_seid == 5 && seps[0].info_len == 8 && seps[0].info[6] == 0x3c);
    assert(seps[1].remote_seid == 6 && seps[1].info_len == 11);
    assert(seps[2].remote_seid == 3 && seps[2].info_len == 7 && seps[2].info[6] == 0x32);
    assert(!seps[3].offered);
    assert(pl_codec_first_offered_row(table, 4, seps, SBC_TYPE, true) == 0);

    // First SEP per row wins.
    assert(pl_codec_record_vendor_sep(table, 4, seps, 9, xm3_ldac, sizeof(xm3_ldac)) == -1);
    assert(seps[0].remote_seid == 5);

    // Unknown vendor, too short, NULL, all-zero identity: nothing recorded.
    pl_codec_remote_sep_t none[4] = {0};
    static const uint8_t other[] = {0x75, 0x00, 0x00, 0x00, 0x03, 0x01, 0x00};
    static const uint8_t zero[8] = {0};
    assert(pl_codec_record_vendor_sep(table, 4, none, 1, other, sizeof(other)) == -1);
    assert(pl_codec_record_vendor_sep(table, 4, none, 1, xm3_aptx, 5) == -1);
    assert(pl_codec_record_vendor_sep(table, 4, none, 1, NULL, 8) == -1);
    assert(pl_codec_record_vendor_sep(table, 4, none, 1, zero, sizeof(zero)) == -1);

    // Over-long info is truncated to the slot.
    uint8_t longer[32] = {0x4f, 0x00, 0x00, 0x00, 0x01, 0x00};
    assert(pl_codec_record_vendor_sep(table, 4, none, 2, longer, sizeof(longer)) == 2);
    assert(none[2].info_len == PL_CODEC_REMOTE_INFO_MAX);

    // First offered row: aptX-only remote, SBC-only remote, nothing at all.
    assert(pl_codec_first_offered_row(table, 4, none, SBC_TYPE, true) == 2);
    pl_codec_remote_sep_t empty[4] = {0};
    assert(pl_codec_first_offered_row(table, 4, empty, SBC_TYPE, true) == 3);
    assert(pl_codec_first_offered_row(table, 4, empty, SBC_TYPE, false) == 0);
    // Offered mask: by codec_id, only rows that accept what was offered.
    ldac.codec_id = 2;
    aptx_hd.codec_id = 4;
    aptx.codec_id = 3;
    sbc.codec_id = 1;
    ldac.select_config = accept;
    aptx_hd.select_config = refuse;
    aptx.select_config = accept;
    assert(pl_codec_offered_mask(table, 4, seps, SBC_TYPE, true) == ((1u << 1) | (1u << 2) | (1u << 3)));
    assert(pl_codec_offered_mask(table, 4, empty, SBC_TYPE, false) == 0);
    puts("ok");
    return 0;
}
