// Host test for src/esp_updater_logic.h (bead pico-link-zj1c.14).
// Build + run:
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_esp_updater_logic.c \
//      -o /tmp/test_esp_updater_logic && /tmp/test_esp_updater_logic
#include <stdio.h>
#include <stdlib.h>

#include "esp_updater_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

int main(void) {
    // The flag is consumed by the first read and only that one.
    uint32_t w[2] = {0, 0};
    CHECK(!pl_esp_upd_flag_take(w));
    pl_esp_upd_flag_set(w);
    CHECK(pl_esp_upd_flag_take(w));
    CHECK(!pl_esp_upd_flag_take(w));
    CHECK(w[0] == 0 && w[1] == 0);

    // Power-up RAM garbage must not enter updater mode: a lone magic, a lone
    // complement, a repeated magic, all-ones, and the swapped pair are rejected.
    const uint32_t m = PL_ESP_UPD_FLAG_MAGIC;
    uint32_t bad[][2] = {{m, 0}, {0, ~m}, {m, m}, {~m, m}, {0xFFFFFFFFu, 0xFFFFFFFFu}, {m, ~m ^ 1u}, {m ^ 1u, ~m}};
    for (unsigned i = 0; i < sizeof bad / sizeof bad[0]; i++) {
        CHECK(!pl_esp_upd_flag_take(bad[i]));
        CHECK(bad[i][0] == 0 && bad[i][1] == 0); // garbage is cleared too
    }

    // SET_UI bounds.
    CHECK(pl_esp_upd_set_ui_valid(PL_ESP_UPD_PHASE_READY, 0));
    CHECK(pl_esp_upd_set_ui_valid(PL_ESP_UPD_PHASE_FAILED, 100));
    CHECK(!pl_esp_upd_set_ui_valid(PL_ESP_UPD_PHASE_COUNT, 0));
    CHECK(!pl_esp_upd_set_ui_valid(255, 0));
    CHECK(!pl_esp_upd_set_ui_valid(PL_ESP_UPD_PHASE_WRITING, 101));

    // Timeout: fires at the limit, never mid-write, every other phase times out.
    const uint32_t t = PL_ESP_UPD_TIMEOUT_MS;
    CHECK(!pl_esp_upd_timed_out(PL_ESP_UPD_PHASE_READY, t - 1, t));
    CHECK(pl_esp_upd_timed_out(PL_ESP_UPD_PHASE_READY, t, t));
    CHECK(!pl_esp_upd_timed_out(PL_ESP_UPD_PHASE_WRITING, t * 100, t));
    for (int p = 0; p < PL_ESP_UPD_PHASE_COUNT; p++) {
        if (p != PL_ESP_UPD_PHASE_WRITING) {
            CHECK(pl_esp_upd_timed_out((uint8_t)p, t, t));
        }
    }

    // Wire contract and the request numbers the web side will hard-code.
    CHECK(sizeof(pl_esp_upd_status_wire_t) == 28);
    CHECK(PL_ESP_UPD_REQ_STATUS == 1 && PL_ESP_UPD_REQ_SET_UI == 2 && PL_ESP_UPD_REQ_EXIT == 3);
    CHECK(PL_ESP_UPD_ENTER_WVALUE == 0x4553);

    printf("OK (%d checks)\n", g_checks);
    return 0;
}
