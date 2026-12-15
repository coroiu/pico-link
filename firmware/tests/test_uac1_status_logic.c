// Host test for src/uac1_status_logic.h (bead pico-link-53wk.9).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_uac1_status_logic.c \
//      -o /tmp/test_uac1_status_logic && /tmp/test_uac1_status_logic
#include <stdio.h>
#include <stdlib.h>

#include "uac1_status_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    CHECK(PL_UAC1_STATUS_LEN == 2);
    CHECK(PL_UAC1_STATUS_ORIG_AC_INTERFACE == 0 && PL_UAC1_STATUS_ORIG_AS_INTERFACE == 1
          && PL_UAC1_STATUS_ORIG_AS_ENDPOINT == 2);
    CHECK(PL_UAC1_STATUS_INTERRUPT_PENDING == 0x80 && PL_UAC1_STATUS_MEMORY_CHANGED == 0x40);

    // The feature unit (entity 2): AC interface originator, no flags.
    uint8_t w[PL_UAC1_STATUS_LEN] = {0xAA, 0xAA};
    pl_uac1_status_word_entity(2, w);
    CHECK(w[0] == 0x00 && w[1] == 0x02);

    // Every entity id passes through untouched; the type byte never sets the
    // pending/memory flags (Linux reads the low nibble only, others may read all).
    for (int id = 0; id < 256; id++) {
        pl_uac1_status_word_entity((uint8_t)id, w);
        CHECK(w[1] == id);
        CHECK((w[0] & (PL_UAC1_STATUS_INTERRUPT_PENDING | PL_UAC1_STATUS_MEMORY_CHANGED)) == 0);
        CHECK((w[0] & 0x0F) == PL_UAC1_STATUS_ORIG_AC_INTERFACE);
    }

    printf("ok: %d checks\n", g_checks);
    return 0;
}
