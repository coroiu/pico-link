// ESP32 controller version from its UART0 boot log: the pure parts (bead
// pico-link-l9py.2). Host-tested (tests/test_esp_version_logic.c); no SDK
// includes.
//
// The controller image prints, ~280 ms after EN release and at 115200 baud on
// its UART0:
//     I (264) app_init: App version:      pl-ctrl 1.1.0 b3000000 sco1
// preceded by ~1.5 KB of ROM banner, bootloader and partition lines and followed
// by ~1.8 KB more. The stream is assembled into lines in a small rolling buffer
// (bytes are fed straight from the RX IRQ; the banner is never stored whole).
// The first line containing "App version:" yields the version: the text after
// the colon, leading spaces skipped, up to the end of the line, trailing spaces
// trimmed, at most PL_ESPV_VER_MAX - 1 characters.
//
// Robustness: a leading 0x00 (framing error on the first byte) and any other
// non-printable byte is dropped; CR, LF and CRLF all end a line; a line longer
// than PL_ESPV_LINE_MAX is discarded whole (it cannot be ours); chunking is
// irrelevant (the assembler is byte-driven). A partial last line is only parsed
// by an explicit pl_espv_finish().
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#define PL_ESPV_LINE_MAX 256u // longest line kept; the IDF boot lines are < 130
#define PL_ESPV_VER_MAX 32u   // output buffer incl. NUL

typedef struct {
    char line[PL_ESPV_LINE_MAX];
    uint16_t len;
    bool overlong;      // current line exceeded the buffer: discard it at EOL
    bool found;         // ver is valid; further input is ignored
    char ver[PL_ESPV_VER_MAX];
    uint32_t bytes;     // bytes fed (diagnostic: 0 = the wire was silent)
} pl_espv_t;

static inline void pl_espv_init(pl_espv_t *s) {
    memset(s, 0, sizeof *s);
}

// Parse one complete line (len bytes, not NUL-terminated).
static inline void pl_espv_parse_line(pl_espv_t *s, const char *l, size_t len) {
    static const char key[] = "App version:";
    const size_t klen = sizeof key - 1u;
    if (len < klen) {
        return;
    }
    for (size_t i = 0; i + klen <= len; i++) {
        if (memcmp(l + i, key, klen) != 0) {
            continue;
        }
        size_t p = i + klen;
        while (p < len && l[p] == ' ') {
            p++;
        }
        size_t e = len;
        while (e > p && l[e - 1u] == ' ') {
            e--;
        }
        if (e == p) {
            return; // key with no value: not a version line
        }
        size_t n = e - p;
        if (n > PL_ESPV_VER_MAX - 1u) {
            n = PL_ESPV_VER_MAX - 1u;
        }
        memcpy(s->ver, l + p, n);
        s->ver[n] = '\0';
        s->found = true;
        return;
    }
}

static inline void pl_espv_end_line(pl_espv_t *s) {
    if (!s->overlong && s->len > 0u) {
        pl_espv_parse_line(s, s->line, s->len);
    }
    s->len = 0;
    s->overlong = false;
}

// Feed one byte. Returns true once the version has been found.
static inline bool pl_espv_feed_byte(pl_espv_t *s, uint8_t c) {
    if (s->found) {
        return true;
    }
    s->bytes++;
    if (c == '\r' || c == '\n') {
        pl_espv_end_line(s);
    } else if (c >= 0x20u && c < 0x7Fu) {
        if (s->len < PL_ESPV_LINE_MAX) {
            s->line[s->len++] = (char)c;
        } else {
            s->overlong = true;
        }
    } // else: non-printable (0x00 glitch, ANSI ESC, ...) dropped
    return s->found;
}

static inline bool pl_espv_feed(pl_espv_t *s, const uint8_t *p, size_t n) {
    for (size_t i = 0; i < n && !s->found; i++) {
        (void)pl_espv_feed_byte(s, p[i]);
    }
    return s->found;
}

// End of stream: parse a final unterminated line.
static inline bool pl_espv_finish(pl_espv_t *s) {
    if (!s->found) {
        pl_espv_end_line(s);
    }
    return s->found;
}
