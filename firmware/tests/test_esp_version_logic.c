// Host test for src/esp_version_logic.h (bead pico-link-l9py.2).
//   cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_esp_version_logic.c \
//      -o /tmp/test_esp_version_logic && /tmp/test_esp_version_logic
#include <stdio.h>
#include <stdlib.h>

#include "esp_version_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

// The line as captured on the custom board (l9py.1), with ROM banner before and
// the next line after, a leading 0x00 and CRLF endings.
static const char CAP[] =
    "\x00" "ets Jul 29 2019 12:21:46\r\n\r\n"
    "rst:0x1 (POWERON_RESET),boot:0x13 (SPI_FAST_FLASH_BOOT)\r\n"
    "I (30) boot: ESP-IDF v5.1 2nd stage bootloader\r\n"
    "I (264) app_init: Project name:     pl-ctrl\r\n"
    "I (264) app_init: App version:      pl-ctrl 1.1.0 b3000000 sco1\r\n"
    "I (269) app_init: ELF file SHA256:  533c63edb...\r\n";

static int run(const char *in, size_t n, size_t chunk, const char *want) {
    pl_espv_t s;
    pl_espv_init(&s);
    for (size_t i = 0; i < n; i += chunk) {
        size_t m = n - i < chunk ? n - i : chunk;
        pl_espv_feed(&s, (const uint8_t *)in + i, m);
    }
    pl_espv_finish(&s);
    if (!want) return !s.found;
    return s.found && strcmp(s.ver, want) == 0 && s.ver[PL_ESPV_VER_MAX - 1] == '\0';
}
#define T(str, want) run(str, sizeof(str) - 1, 1u << 20, want)

int main(void) {
    // Real capture, whole and in every chunk size 1..64 (splits inside the key).
    CHECK(run(CAP, sizeof CAP - 1, 1u << 20, "pl-ctrl 1.1.0 b3000000 sco1"));
    for (size_t c = 1; c <= 64; c++) CHECK(run(CAP, sizeof CAP - 1, c, "pl-ctrl 1.1.0 b3000000 sco1"));

    // Line endings.
    CHECK(T("App version: v1\n", "v1"));
    CHECK(T("App version: v1\r", "v1"));
    CHECK(T("App version: v1\r\n", "v1"));
    // The terminator itself must complete the line (finish() would mask a miss).
    {
        const char *e[] = {"App version: v1\r", "App version: v1\n", "App version: v1\r\n"};
        for (int i = 0; i < 3; i++) {
            pl_espv_t s; pl_espv_init(&s);
            CHECK(pl_espv_feed(&s, (const uint8_t *)e[i], strlen(e[i])) && !strcmp(s.ver, "v1"));
        }
    }
    // No prefix, with prefix, any amount of spaces.
    CHECK(T("App version:v1\n", "v1"));
    CHECK(T("I (1) x: App version:          v1\n", "v1"));
    // Trailing spaces trimmed; interior kept.
    CHECK(T("App version: a  b   \n", "a  b"));
    // Wrong case / spacing of the key does not match.
    CHECK(T("app version: v1\n", NULL));
    CHECK(T("App  version: v1\n", NULL));
    CHECK(T("App version v1\n", NULL));
    // Key with empty value is not a version.
    CHECK(T("App version:\n", NULL));
    CHECK(T("App version:    \n", NULL));
    // First match wins.
    CHECK(T("App version: one\nApp version: two\n", "one"));
    // Empty value line followed by a real one.
    CHECK(T("App version:\nApp version: two\n", "two"));

    // Truncation at 31 chars + NUL, exactly 31 untouched, 32 cut.
    CHECK(T("App version: 0123456789012345678901234567890\n", "0123456789012345678901234567890"));
    CHECK(T("App version: 01234567890123456789012345678901\n", "0123456789012345678901234567890"));
    CHECK(T("App version: 0123456789012345678901234567890123456789\n", "0123456789012345678901234567890"));

    // Non-printables dropped, including a leading 0x00 and ESC.
    CHECK(run("\0App version: v\0" "1\n", 17, 3, "v1"));
    CHECK(T("\x1b[0;32mApp version: v1\x1b[0m\n", "v1[0m"));
    CHECK(T("App\x01 version: v1\n", "v1")); // dropped byte rejoins the key

    // Partial last line: only finish() parses it.
    {
        pl_espv_t s; pl_espv_init(&s);
        const char *p = "I (1) x: App version: v9";
        CHECK(!pl_espv_feed(&s, (const uint8_t *)p, strlen(p)));
        CHECK(!s.found);
        CHECK(pl_espv_finish(&s));
        CHECK(strcmp(s.ver, "v9") == 0);
    }

    // Overlong line discarded whole, even when the key is inside its first 256
    // bytes; the next line is still parsed; the buffer never overruns.
    {
        char big[1200];
        memset(big, 'x', sizeof big);
        memcpy(big + 10, "App version: bad", 16);
        big[sizeof big - 1] = '\n';
        CHECK(run(big, sizeof big, 7, NULL));
        char two[1300];
        memcpy(two, big, sizeof big);
        memcpy(two + sizeof big, "App version: ok\n", 16);
        CHECK(run(two, sizeof big + 16, 5, "ok"));
        // Exactly at the limit (256 bytes) is kept; 257 is dropped.
        char l256[PL_ESPV_LINE_MAX + 2];
        memset(l256, ' ', sizeof l256);
        memcpy(l256, "App version: ", 13);
        l256[13] = 'v';
        l256[PL_ESPV_LINE_MAX] = '\n';
        CHECK(run(l256, PL_ESPV_LINE_MAX + 1, 1u << 20, "v"));
        l256[PL_ESPV_LINE_MAX] = ' ';
        l256[PL_ESPV_LINE_MAX + 1] = '\n';
        CHECK(run(l256, PL_ESPV_LINE_MAX + 2, 1u << 20, NULL));
    }

    // No banner at all / silent wire.
    CHECK(T("", NULL));
    CHECK(T("ets Jul 29 2019\r\nI (1) boot: nothing\r\n", NULL));
    {
        pl_espv_t s; pl_espv_init(&s);
        CHECK(!pl_espv_finish(&s) && s.bytes == 0);
        const uint8_t b[3] = {1, 2, 3};
        pl_espv_feed(&s, b, 3);
        CHECK(s.bytes == 3);
    }

    // After found, later input is ignored (version stays).
    {
        pl_espv_t s; pl_espv_init(&s);
        const char *p = "App version: a\nApp version: b\n";
        pl_espv_feed(&s, (const uint8_t *)p, strlen(p));
        CHECK(strcmp(s.ver, "a") == 0 && s.bytes == 15);
    }

    printf("test_esp_version_logic: %d checks passed\n", g_checks);
    return 0;
}
