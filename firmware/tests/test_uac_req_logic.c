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
    CHECK(pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz48000));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 3, hz44100));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x02, 3, hz48000));
    CHECK(!pl_uac1_ep_freq_set_ok(0x81, 0x01, 3, hz48000));
    CHECK(!pl_uac1_ep_freq_set_ok(0x01, 0x01, 4, hz48000));

    printf("OK %d checks\n", g_checks);
    return 0;
}
