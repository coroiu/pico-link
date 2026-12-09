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

    // ---- ESP-7: WRITING is bounded (the loop runs exactly this function) ----
    // A model of the updater loop: phase + time since the last host request.
    // Host dies mid-write: no traffic ever again, 1 s per step.
    {
        uint8_t phase = PL_ESP_UPD_PHASE_WRITING;
        uint32_t idle = 0, t = 0;
        bool demoted = false, rebooted = false;
        while (t < 600000u && !rebooted) {
            t += 1000;
            idle += 1000;
            switch (pl_esp_upd_tick(phase, idle, false, false, false)) {
            case PL_ESP_UPD_TICK_DEMOTE_WRITING:
                CHECK(phase == PL_ESP_UPD_PHASE_WRITING && !demoted);
                demoted = true;
                phase = PL_ESP_UPD_PHASE_FAILED;
                idle = 0; // the loop restarts the idle clock
                CHECK(t == PL_ESP_UPD_WRITING_STALE_MS);
                break;
            case PL_ESP_UPD_TICK_REBOOT:
                CHECK(demoted && phase == PL_ESP_UPD_PHASE_FAILED);
                CHECK(t == PL_ESP_UPD_WRITING_STALE_MS + PL_ESP_UPD_TIMEOUT_MS);
                rebooted = true;
                break;
            default:
                break;
            }
        }
        CHECK(demoted && rebooted);
        CHECK(phase != PL_ESP_UPD_PHASE_WRITING); // the device left WRITING after the host died
    }
    // The stale bound must exceed the worst single proxy job (60 s cap) with margin,
    // and a pending/running job is never judged however long it takes.
    CHECK(PL_ESP_UPD_WRITING_STALE_MS >= 3u * 60000u);
    CHECK(pl_esp_upd_tick(PL_ESP_UPD_PHASE_WRITING, 10u * PL_ESP_UPD_WRITING_STALE_MS, true, true, false) == PL_ESP_UPD_TICK_NONE);
    CHECK(pl_esp_upd_tick(PL_ESP_UPD_PHASE_WRITING, PL_ESP_UPD_WRITING_STALE_MS - 1, false, false, false) == PL_ESP_UPD_TICK_NONE);
    // A busy browser (polling every 10 ms) never trips it.
    CHECK(pl_esp_upd_tick(PL_ESP_UPD_PHASE_WRITING, 10, false, false, false) == PL_ESP_UPD_TICK_NONE);
    // USB unmount / suspend / reset while WRITING demotes at once.
    CHECK(pl_esp_upd_tick(PL_ESP_UPD_PHASE_WRITING, 0, false, true, false) == PL_ESP_UPD_TICK_DEMOTE_WRITING);
    CHECK(pl_esp_upd_tick(PL_ESP_UPD_PHASE_WRITING, 0, false, true, true) == PL_ESP_UPD_TICK_DEMOTE_WRITING);
    // Outside WRITING the bus event is irrelevant and the ordinary timeout applies.
    for (int p = 0; p < PL_ESP_UPD_PHASE_COUNT; p++) {
        if (p == PL_ESP_UPD_PHASE_WRITING) {
            continue;
        }
        CHECK(pl_esp_upd_tick((uint8_t)p, 0, false, true, false) == PL_ESP_UPD_TICK_NONE);
        CHECK(pl_esp_upd_tick((uint8_t)p, t - 1, false, false, false) == PL_ESP_UPD_TICK_NONE);
        CHECK(pl_esp_upd_tick((uint8_t)p, t, false, false, false) == PL_ESP_UPD_TICK_REBOOT);
        // Recovery boot: no idle reboot (it would land straight back here).
        CHECK(pl_esp_upd_tick((uint8_t)p, 100u * t, false, false, true) == PL_ESP_UPD_TICK_NONE);
        CHECK(pl_esp_upd_tick((uint8_t)p, 100u * t, true, false, false) == PL_ESP_UPD_TICK_NONE);
    }

    // ---- the in-progress record ----
    {
        uint8_t blank[PL_ESP_REC_LEN];
        for (unsigned i = 0; i < sizeof blank; i++) {
            blank[i] = 0xFF;
        }
        CHECK(pl_esp_rec_classify(blank) == PL_ESP_REC_BLANK);

        uint8_t page[256];
        for (unsigned i = 0; i < sizeof page; i++) {
            page[i] = 0xFF; // erased flash
        }
        pl_esp_rec_encode(page);
        CHECK(pl_esp_rec_classify(page) == PL_ESP_REC_IN_PROGRESS);
        CHECK(page[16] == 0xFF && page[255] == 0xFF); // programmed only the header
        // Any single flipped bit in the header: not in progress (torn write / rot).
        for (unsigned byte = 0; byte < PL_ESP_REC_LEN; byte++) {
            for (int bit = 0; bit < 8; bit++) {
                uint8_t q[PL_ESP_REC_LEN];
                for (unsigned i = 0; i < sizeof q; i++) {
                    q[i] = page[i];
                }
                q[byte] ^= (uint8_t)(1u << bit);
                CHECK(pl_esp_rec_classify(q) != PL_ESP_REC_IN_PROGRESS);
            }
        }
        // Torn program: a prefix written, the rest still erased (0xFF) or zeroed.
        for (unsigned n = 0; n < PL_ESP_REC_LEN; n++) {
            uint8_t q[PL_ESP_REC_LEN];
            for (unsigned i = 0; i < sizeof q; i++) {
                q[i] = i < n ? page[i] : 0xFF;
            }
            CHECK(pl_esp_rec_classify(q) != PL_ESP_REC_IN_PROGRESS);
            for (unsigned i = n; i < sizeof q; i++) {
                q[i] = 0;
            }
            CHECK(pl_esp_rec_classify(q) != PL_ESP_REC_IN_PROGRESS);
        }
        // All zeros (a half-erased sector can read like this) is invalid, not set.
        uint8_t zeros[PL_ESP_REC_LEN] = {0};
        CHECK(pl_esp_rec_classify(zeros) == PL_ESP_REC_INVALID);
        // Known-answer so the C and any future reader agree on the format.
        CHECK(page[0] == 'E' && page[1] == 'S' && page[2] == 'P' && page[3] == 'R');
        CHECK(page[4] == 1 && page[5] == 1);
        CHECK(pl_esp_rec_crc32((const uint8_t *)"123456789", 9) == 0xCBF43926u);
    }

    // ---- boot decision ----
    {
        const pl_esp_rec_class_t recs[] = {PL_ESP_REC_BLANK, PL_ESP_REC_IN_PROGRESS, PL_ESP_REC_INVALID};
        for (unsigned r = 0; r < 3; r++) {
            for (int esc = 0; esc < 2; esc++) {
                // A web ENTER is always plain updater mode, record or not.
                CHECK(pl_esp_boot_decide(true, recs[r], esc) == PL_ESP_BOOT_UPDATER_REQUESTED);
            }
            // No record (or an invalid one): normal firmware, B irrelevant.
            if (recs[r] != PL_ESP_REC_IN_PROGRESS) {
                CHECK(pl_esp_boot_decide(false, recs[r], false) == PL_ESP_BOOT_NORMAL);
                CHECK(pl_esp_boot_decide(false, recs[r], true) == PL_ESP_BOOT_NORMAL);
            }
        }
        // The half-written chip case: updater recovery, unless B is held.
        CHECK(pl_esp_boot_decide(false, PL_ESP_REC_IN_PROGRESS, false) == PL_ESP_BOOT_UPDATER_RECOVERY);
        CHECK(pl_esp_boot_decide(false, PL_ESP_REC_IN_PROGRESS, true) == PL_ESP_BOOT_NORMAL);
    }
    CHECK(PL_ESP_UPD_EXIT_NORMAL == 0 && PL_ESP_UPD_EXIT_VERIFIED == 1);

    printf("OK (%d checks)\n", g_checks);
    return 0;
}
