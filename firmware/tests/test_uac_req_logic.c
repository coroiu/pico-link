// Host test for src/uac_req_logic.h (bead pico-link-tn0q).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_uac_req_logic.c \
//      -o /tmp/test_uac_req_logic && /tmp/test_uac_req_logic
#include <stdio.h>
#include <stdlib.h>

#include "uac_req_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    // UAC2 is pinned over every bRequest: CUR (0x01) both ways, RANGE (0x02)
    // in, nothing else -- what usb_audio.c accepted before UAC1 existed.
    for (int r = 0; r < 256; r++) {
        pl_uac_op_t in = r == 0x01 ? PL_UAC_OP_GET_CUR : r == 0x02 ? PL_UAC_OP_GET_RANGE : PL_UAC_OP_UNSUPPORTED;
        CHECK(pl_uac_classify(false, true, (uint8_t)r) == in);
        CHECK(pl_uac_classify(false, false, (uint8_t)r) == (r == 0x01 ? PL_UAC_OP_SET_CUR : PL_UAC_OP_UNSUPPORTED));
    }

    for (int r = 0; r < 256; r++) {
        pl_uac_op_t in = r == 0x81 ? PL_UAC_OP_GET_CUR
            : r == 0x82 ? PL_UAC_OP_GET_MIN
            : r == 0x83 ? PL_UAC_OP_GET_MAX
            : r == 0x84 ? PL_UAC_OP_GET_RES
            : PL_UAC_OP_UNSUPPORTED;
        CHECK(pl_uac_classify(true, true, (uint8_t)r) == in);
        CHECK(pl_uac_classify(true, false, (uint8_t)r) == (r == 0x01 ? PL_UAC_OP_SET_CUR : PL_UAC_OP_UNSUPPORTED));
    }

    // UAC2 stereo: master + 2. UAC1: master only.
    CHECK(pl_uac_fu_channel_ok(false, 0, 2));
    CHECK(pl_uac_fu_channel_ok(false, 2, 2));
    CHECK(!pl_uac_fu_channel_ok(false, 3, 2));
    CHECK(pl_uac_fu_channel_ok(true, 0, 2));
    CHECK(!pl_uac_fu_channel_ok(true, 1, 2));

    CHECK(PL_UAC_VOLUME_MIN == -12700 && PL_UAC_VOLUME_MAX == 0 && PL_UAC_VOLUME_RES == 100);
    CHECK((PL_UAC_VOLUME_MAX - PL_UAC_VOLUME_MIN) / PL_UAC_VOLUME_RES == 127);

    uint8_t const hz48000[3] = {0x80, 0xBB, 0x00};
    uint8_t const hz44100[3] = {0x44, 0xAC, 0x00};
    CHECK(pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz48000, PL_UAC_SAMPLE_RATE));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz44100, PL_UAC_SAMPLE_RATE));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x02, 3, hz48000, PL_UAC_SAMPLE_RATE));
    CHECK(!pl_uac1_ep_freq_set_ok(0x81, 0x01, 3, hz48000, PL_UAC_SAMPLE_RATE));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 4, hz48000, PL_UAC_SAMPLE_RATE));

    // The rate follows the endpoint: 0x01 speaker 48 kHz, 0x86 mic 16 kHz,
    // every other address stalls.
    for (int ep = 0; ep < 256; ep++) {
        uint32_t want = ep == 0x01 ? 48000u : ep == 0x86 ? 16000u : 0u;
        CHECK(pl_uac1_ep_rate((uint8_t)ep) == want);
    }
    uint8_t const hz16000[3] = {0x80, 0x3E, 0x00};
    CHECK(pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz16000, pl_uac1_ep_rate(0x86)));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz48000, pl_uac1_ep_rate(0x86)));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz16000, pl_uac1_ep_rate(0x01)));
    uint8_t const hz0[3] = {0, 0, 0};
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz0, pl_uac1_ep_rate(0x85)));

    // Volume reads: CUR/MIN/MAX/RES answer one value, nothing else does.
    for (int op = PL_UAC_OP_UNSUPPORTED; op <= PL_UAC_OP_SET_CUR; op++) {
        int16_t out = 77;
        bool ok = pl_uac_fu_volume_value((pl_uac_op_t)op, -256, -7680, 0, 256, &out);
        int16_t want = op == PL_UAC_OP_GET_CUR ? -256 : op == PL_UAC_OP_GET_MIN ? -7680
            : op == PL_UAC_OP_GET_MAX ? 0 : op == PL_UAC_OP_GET_RES ? 256 : 77;
        CHECK(ok == (want != 77));
        CHECK(out == want);
    }

    // Bead pico-link-f1rf.16.3 (H2): rate answers with the 96 kHz setting.
    // Speaker GET_CUR follows the live rate; the mic never moves.
    CHECK(pl_uac1_ep_rate_cur(0x01, 48000u) == 48000u);
    CHECK(pl_uac1_ep_rate_cur(0x01, 96000u) == 96000u);
    CHECK(pl_uac1_ep_rate_cur(0x86, 96000u) == 16000u);
    CHECK(pl_uac1_ep_rate_cur(0x02, 96000u) == 0u);
    CHECK(pl_uac1_ep_rate(0x01) == 48000u);
    // SET_CUR parse: the 3-byte shape only, rate decoded little-endian.
    {
        const uint8_t r96[3] = {0x00, 0x77, 0x01};
        const uint8_t r48[3] = {0x80, 0xBB, 0x00};
        uint32_t hz = 0;
        CHECK(pl_uac1_ep_freq_parse(0x01, 0x01, 3, r96, &hz) && hz == 96000u);
        CHECK(pl_uac1_ep_freq_parse(0x01, 0x01, 3, r48, &hz) && hz == 48000u);
        CHECK(!pl_uac1_ep_freq_parse(0x01, 0x02, 3, r96, &hz));
        CHECK(!pl_uac1_ep_freq_parse(0x81, 0x01, 3, r96, &hz));
        CHECK(!pl_uac1_ep_freq_parse(0x01, 0x01, 2, r96, &hz));
        CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, r96, 48000u)); // 96 not accepted at the 48 kHz-only endpoint
    }
    // pl_uac_speaker_rate_set: (offered, uac1, hz)
    for (int uac1 = 0; uac1 <= 1; uac1++) {
        CHECK(pl_uac_speaker_rate_set(true, uac1, 48000u) == PL_UAC_RATE_ACCEPT_LATCH);
        CHECK(pl_uac_speaker_rate_set(true, uac1, 96000u) == PL_UAC_RATE_ACCEPT_LATCH);
        CHECK(pl_uac_speaker_rate_set(true, uac1, 44100u) == PL_UAC_RATE_STALL);
        CHECK(pl_uac_speaker_rate_set(true, uac1, 192000u) == PL_UAC_RATE_STALL);
        CHECK(pl_uac_speaker_rate_set(true, uac1, 0u) == PL_UAC_RATE_STALL);
        // Not offered: 96 kHz must never reach the ring switch.
        CHECK(pl_uac_speaker_rate_set(false, uac1, 96000u) != PL_UAC_RATE_ACCEPT_LATCH);
        CHECK(pl_uac_speaker_rate_set(false, uac1, 48000u) != PL_UAC_RATE_ACCEPT_LATCH);
    }
    CHECK(pl_uac_speaker_rate_set(false, true, 48000u) == PL_UAC_RATE_ACCEPT);
    CHECK(pl_uac_speaker_rate_set(false, true, 96000u) == PL_UAC_RATE_STALL);  // UAC1 today: one rate
    CHECK(pl_uac_speaker_rate_set(false, true, 44100u) == PL_UAC_RATE_STALL);
    CHECK(pl_uac_speaker_rate_set(false, false, 44100u) == PL_UAC_RATE_ACCEPT); // UAC2 today: accepts as is
    CHECK(pl_uac_speaker_rate_set(false, false, 96000u) == PL_UAC_RATE_ACCEPT);
    // rate_mismatch: sizes say 48 vs 96 kHz.
    CHECK(!pl_uac_packet_rate_mismatch(192, 48000u) && !pl_uac_packet_rate_mismatch(196, 48000u));
    CHECK(!pl_uac_packet_rate_mismatch(176, 48000u) && !pl_uac_packet_rate_mismatch(180, 48000u)); // 44.1 kHz stays below
    CHECK(pl_uac_packet_rate_mismatch(384, 48000u) && pl_uac_packet_rate_mismatch(388, 48000u));
    CHECK(!pl_uac_packet_rate_mismatch(384, 96000u) && !pl_uac_packet_rate_mismatch(388, 96000u));
    CHECK(pl_uac_packet_rate_mismatch(192, 96000u) && pl_uac_packet_rate_mismatch(196, 96000u));
    CHECK(!pl_uac_packet_rate_mismatch(0, 48000u) && !pl_uac_packet_rate_mismatch(0, 96000u));
    printf("OK %d checks\n", g_checks);
    return 0;
}
